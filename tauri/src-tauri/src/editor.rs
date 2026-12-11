//! Editor de cada sessão (VS Code, VSCodium, Insiders) e ações nela: abrir pelo link da extensão,
//! /compact e /clear (digitados pelo script send-to-vscode.ps1 ou copiados) e retomar depois do limite.
use crate::cmds::SCHEMES;
use crate::state::{self as st, lock, now};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use tauri::Manager;
use tauri_plugin_clipboard_manager::ClipboardExt;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn scheme_by_exe(name: &str) -> Option<&'static str> {
    match name.to_lowercase().as_str() {
        "code.exe" => Some("vscode"),
        "vscodium.exe" => Some("vscodium"),
        "code - insiders.exe" => Some("vscode-insiders"),
        _ => None,
    }
}
fn label(scheme: &str) -> &'static str {
    SCHEMES.iter().find(|(id, _)| *id == scheme).map(|(_, l)| *l).unwrap_or("VS Code")
}
fn proc_name(scheme: &str) -> &'static str {
    match scheme { "vscodium" => "VSCodium", "vscode-insiders" => "Code - Insiders", _ => "Code" }
}

/// pid -> (pai, nome do executável)
fn process_table() -> HashMap<u32, (u32, String)> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    let mut out = HashMap::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE { return out; }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut e) != 0 {
            loop {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                out.insert(e.th32ProcessID, (e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..len])));
                if Process32NextW(snap, &mut e) == 0 { break; }
            }
        }
        CloseHandle(snap);
    }
    out
}

/// Sobe pelos processos a partir do Claude (pid gravado pelo hook) até achar o editor
fn detect(pids: &[u32]) {
    let todo: Vec<u32> = { let s = lock(); pids.iter().copied().filter(|p| *p > 0 && !s.app_by_pid.contains_key(p)).collect() };
    if todo.is_empty() { return; }
    let table = process_table();
    let mut found = Vec::new();
    for pid in todo {
        let mut cur = Some(pid);
        let mut hit = String::new();
        for _ in 0..8 {
            let Some(p) = cur else { break };
            let Some((parent, name)) = table.get(&p) else { break };
            if let Some(sc) = scheme_by_exe(name) { hit = sc.to_string(); break; }
            if *parent == p { break; }
            cur = Some(*parent);
        }
        found.push((pid, hit));
    }
    let mut s = lock();
    for (p, h) in found { s.app_by_pid.insert(p, h); }
}

/// Marca em cada sessão o editor detectado (s.scheme / s.appLabel)
pub fn apply_detected(state: &mut Value) {
    let pids: Vec<u32> = state.get("sessions").and_then(|v| v.as_array()).map(|a| a.iter()
        .filter(|s| s.get("entrypoint").and_then(|e| e.as_str()).map_or(false, |e| e.to_lowercase().contains("vscode")))
        .filter_map(|s| s.get("pid").and_then(|p| p.as_u64()).map(|p| p as u32)).collect()).unwrap_or_default();
    detect(&pids);
    let map = lock().app_by_pid.clone();
    if let Some(list) = state.get_mut("sessions").and_then(|v| v.as_array_mut()) {
        for s in list {
            let pid = s.get("pid").and_then(|p| p.as_u64()).unwrap_or(0) as u32;
            if let Some(sc) = map.get(&pid).filter(|x| !x.is_empty()) { s["scheme"] = json!(sc); s["appDetected"] = json!(true); }
            let sc = s.get("scheme").and_then(|v| v.as_str()).unwrap_or("vscode").to_string();
            s["appLabel"] = json!(label(&sc));
        }
    }
}

fn session_scheme(session_id: &str) -> String {
    let s = lock();
    let sess = s.last_state.as_ref().and_then(|v| v.get("sessions")).and_then(|v| v.as_array())
        .and_then(|a| a.iter().find(|x| x.get("id").and_then(|i| i.as_str()) == Some(session_id)).cloned());
    let pid = sess.as_ref().and_then(|x| x.get("pid")).and_then(|p| p.as_u64()).unwrap_or(0) as u32;
    let det = s.app_by_pid.get(&pid).filter(|x| !x.is_empty()).cloned();
    let sc = det.or_else(|| sess.and_then(|x| x.get("scheme").and_then(|v| v.as_str()).map(String::from))).unwrap_or_else(|| "vscode".into());
    if SCHEMES.iter().any(|(id, _)| *id == sc) { sc } else { "vscode".into() }
}

fn valid_id(id: &str) -> bool { id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') }

fn open_link(scheme: &str, session_id: &str) -> bool {
    tauri_plugin_opener::open_url(format!("{scheme}://anthropic.claude-code/open?session={session_id}"), None::<&str>).is_ok()
}

fn scripts_dir() -> PathBuf {
    let app = &st::ctx().app;
    let res = app.path().resource_dir().map(|d| d.join("scripts")).unwrap_or_default();
    if res.join("send-to-vscode.ps1").exists() { res } else { PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts") }
}

fn type_in_editor(command: &str, text: &str, scheme: &str) -> i32 {
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(scripts_dir().join("send-to-vscode.ps1"))
        .args(["-Command", command, "-Process", proc_name(scheme)]);
    if !text.is_empty() {
        use base64_lite::encode;
        cmd.args(["-TextB64", &encode(text.as_bytes())]);
    }
    cmd.creation_flags(CREATE_NO_WINDOW);
    match cmd.status() { Ok(s) => s.code().unwrap_or(1), Err(_) => 1 }
}

fn copy(text: &str) { let _ = st::ctx().app.clipboard().write_text(text.to_string()); }

pub fn send_to_session(session_id: &str, command: &str, entrypoint: &str, topic: &str, more: Value) -> Value {
    let line = if topic.is_empty() { command.to_string() } else { format!("{command} {topic}") };
    let mut extra = json!({ "ok": true, "line": line });
    if let Value::Object(m) = more { for (k, v) in m { extra[k] = v; } }
    if entrypoint.to_lowercase().contains("vscode") {
        let sc = session_scheme(session_id);
        if open_link(&sc, session_id) && type_in_editor(command, topic, &sc) == 0 { extra["mode"] = json!("sent"); return extra; }
        copy(&line);
        extra["mode"] = json!("fallback");
        return extra;
    }
    copy(&line);
    extra["mode"] = json!("clipboard");
    extra
}

// /compact: a IA lista os assuntos tratados desde o último /compact e todos entram na instrução
fn compact_instruction(session_id: &str) -> (String, &'static str, Vec<String>) {
    let prompts = crate::tick::phase_prompts(session_id);
    if prompts.is_empty() { return (String::new(), "none", vec![]); }
    let (topics, err) = monitor_core::topics::identify_topics(session_id, &prompts, std::time::Duration::from_secs(60));
    let (topics, source) = match topics {
        Some(t) => (t, "ia"),
        None => { eprintln!("assuntos por IA: {}", err.unwrap_or_default()); (crate::tick::topic_hint_options(&prompts), "prompts") }
    };
    if topics.is_empty() { return (String::new(), "none", vec![]); }
    let text = format!("Fase concluída. Assuntos tratados: {}. No resumo, guarde de cada assunto as decisões, os arquivos alterados e o que ficou pendente.", topics.join("; "));
    (text, source, topics)
}

#[tauri::command]
pub async fn focus_session(session_id: String, entrypoint: Option<String>) -> Value {
    if !valid_id(&session_id) { return json!({ "ok": false }); }
    if !entrypoint.unwrap_or_default().to_lowercase().contains("vscode") { return json!({ "ok": false, "msg": "Essa sessão não é do VS Code: abra-a no próprio Claude" }); }
    let sc = session_scheme(&session_id);
    if open_link(&sc, &session_id) { json!({ "ok": true }) } else { json!({ "ok": false, "msg": format!("Não deu para abrir o {}", label(&sc)) }) }
}

#[tauri::command]
pub async fn session_command(session_id: String, command: String, entrypoint: Option<String>) -> Value {
    if !["/compact", "/clear"].contains(&command.as_str()) || !valid_id(&session_id) { return json!({ "ok": false }); }
    tauri::async_runtime::spawn_blocking(move || {
        let (text, source, topics) = if command == "/compact" { compact_instruction(&session_id) } else { (String::new(), "none", vec![]) };
        let topic: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(900).collect();
        send_to_session(&session_id, &command, &entrypoint.unwrap_or_default(), &topic, json!({ "source": source, "topics": topics }))
    }).await.unwrap_or_else(|_| json!({ "ok": false }))
}

/// Retomar depois do limite: passado o reset (+ folga), digita "continue" na sessão do editor.
/// Uma sessão por vez; se o editor não vier para a frente, tenta de novo a cada 3 min (até 5x).
pub fn check_auto_continue(state: &Value) {
    if lock().resuming { return; }
    let t = now();
    let delay = st::f(&lock().cfg, "autoContinueDelaySec", 60.0) as u64 * 1000;
    for s in state.get("sessions").and_then(|v| v.as_array()).into_iter().flatten() {
        let Some(lh) = s.get("limitHit").filter(|v| !v.is_null()) else { continue };
        if !s.get("autoContinue").and_then(|v| v.as_bool()).unwrap_or(false) { continue; }
        let id = s["id"].as_str().unwrap_or("").to_string();
        let title = s["title"].as_str().unwrap_or("").to_string();
        let ty = lh.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let lw = if ty == "seven_day" { &state["limits"]["sevenDay"] } else { &state["limits"]["fiveHour"] };
        let reset = lh.get("resetsAt").and_then(|v| v.as_u64()).or_else(|| lw.get("resetsAt").and_then(|v| v.as_u64()));
        let Some(reset) = reset else { continue };
        if t < reset + delay { continue; }
        let hit_ts = lh.get("ts").and_then(|v| v.as_u64()).unwrap_or(0);
        let (tries, next) = {
            let mut g = lock();
            let e = g.resume_tries.entry(id.clone()).or_insert((hit_ts, 0, 0));
            if e.0 != hit_ts { *e = (hit_ts, 0, 0); }
            if e.1 >= 5 || t < e.2 { continue; }
            e.1 += 1;
            e.2 = t + 3 * 60_000;
            (e.1, e.2)
        };
        let _ = next;
        let ep = s.get("entrypoint").and_then(|v| v.as_str()).unwrap_or("").to_string();
        if !ep.to_lowercase().contains("vscode") {
            if let Some(e) = lock().resume_tries.get_mut(&id) { e.1 = 5; }
            crate::tick::notify(&format!("resume-{id}-{hit_ts}"), "Limite do Claude renovado", &format!("{title}: digite \"continue\" para retomar (só no VS Code o monitor digita sozinho)."), 0);
            continue;
        }
        lock().resuming = true;
        std::thread::spawn(move || {
            let r = send_to_session(&id, "continue", &ep, "", json!({}));
            if r["mode"] == "sent" { crate::tick::notify(&format!("resume-{id}-{hit_ts}"), "Claude retomado", &format!("{title}: \"continue\" enviado depois do reset do limite."), 0); }
            else if tries >= 5 { crate::tick::notify(&format!("resume-fail-{id}-{hit_ts}"), "Não deu para retomar o Claude", &format!("{title}: o editor não veio para a frente. \"continue\" está copiado: cole na sessão."), 0); }
            lock().resuming = false;
        });
        return;
    }
}

mod base64_lite {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    pub fn encode(b: &[u8]) -> String {
        let mut o = String::with_capacity((b.len() + 2) / 3 * 4);
        for c in b.chunks(3) {
            let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            o.push(T[(n >> 18 & 63) as usize] as char);
            o.push(T[(n >> 12 & 63) as usize] as char);
            o.push(if c.len() > 1 { T[(n >> 6 & 63) as usize] as char } else { '=' });
            o.push(if c.len() > 2 { T[(n & 63) as usize] as char } else { '=' });
        }
        o
    }
}
