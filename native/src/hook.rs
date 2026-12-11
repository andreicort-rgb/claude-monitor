//! Hook do Claude Code (igual a hooks/monitor-hook.js).
//! Registra o status de cada sessão e, no PermissionRequest, faz a autoaprovação e leva
//! perguntas e aprovações para o modal do monitor. Nunca derruba o Claude: qualquer erro
//! termina com exit 0 e sem saída (fluxo normal).
use crate::describe::{describe_tool, trunc};
use crate::shared::*;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

const WORKING: &str = "working";
const DONE: &str = "done";
const NEEDS_INPUT: &str = "needs_input";
const IDLE: &str = "idle";
const ERROR: &str = "error";
const ENDED: &str = "ended";

fn str_of<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}

fn session_file(sid: &str) -> PathBuf {
    sessions_dir().join(format!("{}.json", safe_id(sid)))
}

fn update_session(input: &Value, patch: Value) -> Map<String, Value> {
    let sid = str_of(input, "session_id");
    let file = session_file(sid);
    let mut next = read_obj(&file);
    // Processo do Claude que chamou o hook: se ele morrer (aba fechada), o monitor tira a sessão.
    // "pidStable" confirma que não é um shell intermediário.
    let ppid = parent_pid() as u64;
    let same = next.get("pid").and_then(|v| v.as_u64()) == Some(ppid);
    next.insert("pid".into(), json!(ppid));
    next.insert("pidStable".into(), json!(same));
    let ep = std::env::var("CLAUDE_CODE_ENTRYPOINT").ok().filter(|s| !s.is_empty());
    let ep = ep.map(Value::String).or_else(|| next.get("entrypoint").filter(|v| v.as_str().map_or(false, |s| !s.is_empty())).cloned()).unwrap_or(Value::Null);
    next.insert("entrypoint".into(), ep);
    next.insert("session_id".into(), json!(sid));
    for k in ["cwd", "transcript_path"] {
        let v = str_of(input, k);
        if !v.is_empty() { next.insert(k.into(), json!(v)); }
    }
    next.insert("updated".into(), json!(now_ms()));
    if let Some(ev) = input.get("hook_event_name") { next.insert("lastEvent".into(), ev.clone()); }
    if let Value::Object(p) = patch {
        for (k, v) in p { next.insert(k, v); }
    }
    if !next.get("started").map_or(false, |v| v.as_u64().map_or(false, |n| n > 0)) {
        next.insert("started".into(), json!(now_ms()));
    }
    write_json(&file, &Value::Object(next.clone()));
    next
}

fn out(v: &Value) {
    use std::io::Write;
    let mut o = std::io::stdout();
    let _ = o.write_all(serde_json::to_string(v).unwrap_or_default().as_bytes());
    let _ = o.flush();
}

fn decision(behavior: &str, extra: Value) -> Value {
    let mut d = Map::new();
    d.insert("behavior".into(), json!(behavior));
    if let Value::Object(e) = extra { for (k, v) in e { d.insert(k, v); } }
    json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": Value::Object(d) } })
}

fn new_id() -> String {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    let r = (n ^ std::process::id().wrapping_mul(2654435761)) % 2_176_782_336; // 36^6
    let mut x = r as u64;
    let mut s = String::new();
    for _ in 0..6 {
        let d = (x % 36) as u8;
        s.insert(0, if d < 10 { (b'0' + d) as char } else { (b'a' + d - 10) as char });
        x /= 36;
    }
    format!("{}-{}", now_ms(), s)
}

/// Percebe quando a pergunta/aprovação foi respondida no próprio editor: o resultado
/// da ferramenta aparece no transcript e o pedido sai do monitor (senão ficava até vencer).
struct ElsewhereWatch { path: PathBuf, from: u64, needle: Option<String> }

impl ElsewhereWatch {
    fn new(input: &Value) -> Self {
        let path = PathBuf::from(str_of(input, "transcript_path"));
        let from = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let id = match str_of(input, "tool_use_id") {
            "" => Self::last_tool_use(&path, str_of(input, "tool_name"), input.get("tool_input")),
            s => Some(s.to_string()),
        };
        ElsewhereWatch { path, from, needle: id.map(|i| format!("\"tool_use_id\":\"{i}\"")) }
    }

    /// id do último tool_use com esse nome e essa entrada
    fn last_tool_use(path: &PathBuf, tool: &str, tool_input: Option<&Value>) -> Option<String> {
        if tool.is_empty() { return None; }
        let text = fs::read_to_string(path).ok()?;
        for line in text.lines().rev().take(400) {
            if !line.contains("\"tool_use\"") { continue; }
            let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
            let Some(items) = v.pointer("/message/content").and_then(|c| c.as_array()) else { continue };
            for it in items.iter().rev() {
                if it.get("type").and_then(|t| t.as_str()) != Some("tool_use") { continue; }
                if it.get("name").and_then(|t| t.as_str()) != Some(tool) { continue; }
                if tool_input.map_or(true, |ti| it.get("input") == Some(ti)) {
                    return it.get("id").and_then(|t| t.as_str()).map(String::from);
                }
            }
        }
        None
    }

    fn answered(&self) -> bool {
        let Some(needle) = &self.needle else { return false };
        use std::io::{Read, Seek, SeekFrom};
        let Ok(mut f) = fs::File::open(&self.path) else { return false };
        if f.seek(SeekFrom::Start(self.from)).is_err() { return false; }
        let mut buf = Vec::new();
        if f.read_to_end(&mut buf).is_err() { return false; }
        String::from_utf8_lossy(&buf).contains(needle.as_str())
    }
}

/// Grava o pedido em pending/ e espera a resposta do monitor em answers/.
fn wait_for_answer(input: &Value, kind: &str, payload: Value, timeout_sec: u64) -> Option<Value> {
    let id = new_id();
    let p_file = pending_dir().join(format!("{id}.json"));
    let a_file = answers_dir().join(format!("{id}.json"));
    let mut p = Map::new();
    p.insert("id".into(), json!(id));
    p.insert("kind".into(), json!(kind));
    p.insert("session_id".into(), input.get("session_id").cloned().unwrap_or(Value::Null));
    p.insert("cwd".into(), input.get("cwd").cloned().unwrap_or(Value::Null));
    p.insert("created".into(), json!(now_ms()));
    p.insert("timeoutSec".into(), json!(timeout_sec));
    p.insert("pid".into(), json!(std::process::id()));
    if let Value::Object(e) = payload { for (k, v) in e { p.insert(k, v); } }
    let watch = ElsewhereWatch::new(input);
    write_json(&p_file, &Value::Object(p));
    let deadline = now_ms() + timeout_sec * 1000;
    let mut ans = None;
    let mut tick = 0u32;
    while now_ms() < deadline {
        std::thread::sleep(Duration::from_millis(300));
        if let Some(a) = read_json(&a_file) { ans = Some(a); break; }
        if !p_file.exists() { break; } // cancelado pelo monitor
        tick += 1;
        if tick % 3 == 0 && watch.answered() { break; } // respondido no editor
    }
    let _ = fs::remove_file(&p_file);
    let _ = fs::remove_file(&a_file);
    ans
}

fn is_excluded(cfg: &Value, tool: &str, tool_input: &Value) -> Option<String> {
    let hay = format!("{} {}", tool, serde_json::to_string(tool_input).unwrap_or_default());
    for pat in cfg.get("autoApproveExclude").and_then(|v| v.as_array()).into_iter().flatten() {
        let Some(pat) = pat.as_str() else { continue };
        if let Ok(re) = fancy_regex::Regex::new(&format!("(?i){pat}")) {
            if re.is_match(&hay).unwrap_or(false) { return Some(pat.to_string()); }
        }
    }
    None
}

fn cfg_bool(cfg: &Value, k: &str) -> bool { cfg.get(k).and_then(|v| v.as_bool()).unwrap_or(false) }
fn cfg_u64(cfg: &Value, k: &str, d: u64) -> u64 { cfg.get(k).and_then(|v| v.as_f64()).map(|n| n.max(0.0) as u64).unwrap_or(d) }

fn handle_permission(input: &Value) {
    let cfg = load_config();
    let tool = str_of(input, "tool_name");
    let empty = json!({});
    let tool_input = input.get("tool_input").filter(|v| !v.is_null()).unwrap_or(&empty);
    let sid = str_of(input, "session_id");

    if tool == "AskUserQuestion" {
        if !cfg_bool(&cfg, "questionsInMonitor") || !monitor_alive() { return; }
        update_session(input, json!({ "status": NEEDS_INPUT, "activity": "Pergunta esperando sua resposta" }));
        let qs = tool_input.get("questions").cloned().unwrap_or_else(|| json!([]));
        let ans = wait_for_answer(input, "question", json!({ "questions": qs }), cfg_u64(&cfg, "questionTimeoutSec", 600));
        if let Some(a) = ans {
            if str_of(&a, "action") == "answer" && a.get("answers").map_or(false, |x| !x.is_null()) {
                update_session(input, json!({ "status": WORKING, "activity": "Resposta enviada pelo monitor" }));
                let mut upd = tool_input.as_object().cloned().unwrap_or_default();
                upd.insert("answers".into(), a["answers"].clone());
                out(&decision("allow", json!({ "updatedInput": Value::Object(upd) })));
            }
        }
        return; // sem resposta: o Claude mostra a pergunta normalmente
    }

    let auto = cfg.get("sessionAutoApprove").and_then(|m| m.get(sid)).and_then(|v| v.as_bool())
        .unwrap_or_else(|| cfg_bool(&cfg, "autoApprove"));
    let excluded = is_excluded(&cfg, tool, tool_input);
    let desc = describe_tool(tool, tool_input);
    if auto && excluded.is_none() {
        let cur = read_obj(&session_file(sid));
        let n = cur.get("autoApproved").and_then(|v| v.as_u64()).unwrap_or(0) + 1;
        update_session(input, json!({ "autoApproved": n, "lastAutoApproved": desc }));
        out(&decision("allow", json!({})));
        return;
    }

    update_session(input, json!({ "status": NEEDS_INPUT, "activity": format!("Aprovação: {desc}") }));
    if !cfg_bool(&cfg, "permissionsInMonitor") || !monitor_alive() { return; }
    let ans = wait_for_answer(input, "permission", json!({
        "tool_name": tool, "tool_input": tool_input, "summary": desc, "excludedBy": excluded,
    }), cfg_u64(&cfg, "permissionTimeoutSec", 300));
    let Some(a) = ans else { return };
    match str_of(&a, "action") {
        "allow" => {
            update_session(input, json!({ "status": WORKING, "activity": desc }));
            out(&decision("allow", json!({})));
        }
        "deny" => {
            update_session(input, json!({ "status": WORKING, "activity": "Ação negada pelo monitor" }));
            let msg = a.get("message").and_then(|m| m.as_str()).filter(|m| !m.is_empty()).unwrap_or("Negado pelo usuário no Claude Monitor.");
            out(&decision("deny", json!({ "message": msg })));
        }
        _ => {}
    }
}

pub fn run(raw: &str) {
    if std::env::var_os("CLAUDE_MONITOR_SKIP").map_or(false, |v| !v.is_empty()) { return; } // consulta do próprio monitor
    if raw.trim().is_empty() { return; }
    let Ok(input) = serde_json::from_str::<Value>(raw) else { return };
    ensure_dirs();
    let ev = str_of(&input, "hook_event_name").to_string();
    let empty = json!({});
    let ti = input.get("tool_input").unwrap_or(&empty);
    let tool = str_of(&input, "tool_name");
    match ev.as_str() {
        "SessionStart" => {
            update_session(&input, json!({ "status": IDLE, "activity": "Sessão aberta", "source": input.get("source"), "ended": null }));
        }
        "UserPromptSubmit" => {
            let prompt: String = str_of(&input, "prompt").chars().take(140).collect();
            update_session(&input, json!({
                "status": WORKING, "activity": "Processando seu pedido…",
                "lastPrompt": prompt, "promptAt": now_ms(), "ended": null,
            }));
        }
        "PreToolUse" => { update_session(&input, json!({ "status": WORKING, "activity": describe_tool(tool, ti) })); }
        "PostToolUse" | "PostToolUseFailure" => {
            update_session(&input, json!({ "status": WORKING, "activity": format!("Analisando: {}", describe_tool(tool, ti)) }));
        }
        "SubagentStop" => {
            // O app também dispara SubagentStop de agentes internos logo depois do Stop:
            // não muda o status, só o texto se a sessão ainda está trabalhando.
            let cur = read_obj(&session_file(str_of(&input, "session_id")));
            let working = cur.get("status").and_then(|v| v.as_str()) == Some(WORKING);
            update_session(&input, if working { json!({ "activity": "Subagente terminou, retomando" }) } else { json!({}) });
        }
        "PreCompact" => { update_session(&input, json!({ "status": WORKING, "activity": "Compactando o contexto…" })); }
        "Notification" => {
            let ty = str_of(&input, "notification_type");
            let msg = str_of(&input, "message");
            let or = |d: &str| trunc(if msg.is_empty() { d } else { msg }, 70);
            if ty == "permission_prompt" || msg.to_lowercase().contains("permiss") {
                update_session(&input, json!({ "status": NEEDS_INPUT, "activity": or("Esperando sua aprovação") }));
            } else if ty == "idle_prompt" {
                update_session(&input, json!({})); // continua "Pronto"
            } else if ty == "elicitation_dialog" {
                update_session(&input, json!({ "status": NEEDS_INPUT, "activity": or("Esperando sua resposta") }));
            }
        }
        "Stop" => { update_session(&input, json!({ "status": DONE, "activity": "Pronto: esperando seu próximo pedido", "doneAt": now_ms() })); }
        "StopFailure" => {
            let err = match input.get("error") { Some(Value::String(s)) if !s.is_empty() => s.clone(), Some(v) if !v.is_null() => v.to_string(), _ => "Parou com erro".into() };
            update_session(&input, json!({ "status": ERROR, "activity": trunc(&err, 70) }));
        }
        "SessionEnd" => { update_session(&input, json!({ "status": ENDED, "activity": "Sessão encerrada", "ended": now_ms() })); }
        "PermissionRequest" => handle_permission(&input),
        _ => { update_session(&input, json!({})); }
    }
}

/// A regra de proteção é um regex válido? (mesma sintaxe usada no is_excluded)
pub fn regex_ok(p: &str) -> bool {
    fancy_regex::Regex::new(&format!("(?i){p}")).is_ok()
}
