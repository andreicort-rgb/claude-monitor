//! Registra/remove os hooks e a statusline do Claude Monitor no settings.json de cada conta
//! (igual a lib/hooks-installer.js). Sempre faz backup e nunca mexe em hooks de outros apps.
use crate::shared::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const MARK: &str = "monitor-hook.js"; // hook em Node (versões anteriores)
const NATIVE_MARK: &str = "claude-monitor-hook"; // hook nativo
const EVENTS_ASYNC: [&str; 11] = [
    "SessionStart", "UserPromptSubmit", "PreToolUse", "PostToolUse", "PostToolUseFailure",
    "Notification", "Stop", "StopFailure", "SubagentStop", "PreCompact", "SessionEnd",
];

fn fwd(p: &Path) -> String { p.to_string_lossy().replace('\\', "/") }
fn is_ours(h: &Value) -> bool { let t = h.to_string(); t.contains(MARK) || t.contains(NATIVE_MARK) }
fn is_our_statusline(sl: &Value) -> bool { let t = sl.to_string(); t.contains("statusline.js") || t.contains(NATIVE_MARK) }

pub fn settings_of(claude_dir: &Path) -> PathBuf { claude_dir.join("settings.json") }

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status { None, Ok, Other }

/// none | ok | other (instalado apontando para outro executável/pasta)
pub fn status(claude_dir: &Path, exe: &Path) -> Status {
    let s = read_json(&settings_of(claude_dir)).unwrap_or(json!({}));
    let list = s.pointer("/hooks/PermissionRequest").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let ours = list.iter().any(|g| g.get("hooks").and_then(|h| h.as_array()).map_or(false, |hs| hs.iter().any(is_ours)));
    if !ours { return Status::None; }
    let txt = Value::Array(list).to_string().to_lowercase();
    if txt.contains(&fwd(exe).to_lowercase()) { Status::Ok } else { Status::Other }
}

fn backup(tag: &str, settings: &Path) -> Option<PathBuf> {
    if !settings.exists() { return None; }
    let ts = now_ms();
    let bak = PathBuf::from(format!("{}.bak-monitor-{}-{}", settings.display(), tag, ts));
    std::fs::copy(settings, &bak).ok().map(|_| bak)
}

pub fn install(claude_dir: &Path, exe: &Path, force_statusline: bool) -> Result<Vec<String>, String> {
    if !claude_dir.exists() { return Err(format!("Pasta da conta não existe: {}", claude_dir.display())); }
    if !exe.exists() { return Err(format!("Hook não encontrado: {}", exe.display())); }
    let file = settings_of(claude_dir);
    let mut log = Vec::new();
    let mut settings = match read_json(&file) { Some(v @ Value::Object(_)) => v, _ => json!({}) };
    if let Some(b) = backup("install", &file) { log.push(format!("Backup: {}", b.display())); }
    let exe_s = fwd(exe);
    let obj = settings.as_object_mut().unwrap();
    let hooks = obj.entry("hooks").or_insert_with(|| json!({}));
    if !hooks.is_object() { *hooks = json!({}); }
    let hooks = hooks.as_object_mut().unwrap();
    let mut add = |event: &str, hook: Value, matcher: &str| {
        let mut list: Vec<Value> = hooks.get(event).and_then(|v| v.as_array()).cloned().unwrap_or_default();
        for g in list.iter_mut() {
            if let Some(hs) = g.get_mut("hooks").and_then(|h| h.as_array_mut()) { hs.retain(|h| !is_ours(h)); }
        }
        list.retain(|g| g.get("hooks").and_then(|h| h.as_array()).map_or(false, |h| !h.is_empty()));
        list.push(json!({ "matcher": matcher, "hooks": [hook] }));
        hooks.insert(event.to_string(), Value::Array(list));
    };
    for ev in EVENTS_ASYNC {
        add(ev, json!({ "type": "command", "command": exe_s, "args": [], "async": true, "timeout": 10 }), "");
    }
    // Síncrono: precisa devolver a decisão (autoaprovar / resposta do modal)
    add("PermissionRequest", json!({ "type": "command", "command": exe_s, "args": [], "timeout": 900 }), "*");
    let others = hooks.get("PermissionRequest").and_then(|v| v.as_array())
        .map_or(0, |l| l.iter().filter(|g| !g.get("hooks").and_then(|h| h.as_array()).map_or(false, |hs| hs.iter().any(is_ours))).count());
    let sl = obj.get("statusLine").cloned();
    if sl.as_ref().map_or(true, |v| v.is_null()) || force_statusline || sl.as_ref().map_or(false, is_our_statusline) {
        obj.insert("statusLine".into(), json!({ "type": "command", "command": format!("\"{exe_s}\" statusline"), "padding": 0 }));
        log.push("Statusline do monitor instalada (aparece no Claude Code do terminal).".into());
    } else {
        log.push("Já existe outra statusline: mantida.".into());
    }
    write_json(&file, &settings);
    ensure_dirs();
    log.push(format!("Hooks registrados em {} (executável nativo, sem Node.js)", file.display()));
    if others > 0 {
        log.push("Atenção: há outros hooks de PermissionRequest (ex.: Clawd, BurnClaw). Se algum também segurar a aprovação, vale quem decidir primeiro.".into());
    }
    log.push("Abra uma sessão nova do Claude Code para os hooks valerem.".into());
    Ok(log)
}

pub fn uninstall(claude_dir: &Path) -> Vec<String> {
    let file = settings_of(claude_dir);
    let Some(mut settings @ Value::Object(_)) = read_json(&file) else { return vec!["settings.json não encontrado.".into()] };
    backup("uninstall", &file);
    let mut removed = 0usize;
    let obj = settings.as_object_mut().unwrap();
    if let Some(Value::Object(hooks)) = obj.get_mut("hooks") {
        let keys: Vec<String> = hooks.keys().cloned().collect();
        for ev in keys {
            let mut list: Vec<Value> = hooks.get(&ev).and_then(|v| v.as_array()).cloned().unwrap_or_default();
            for g in list.iter_mut() {
                if let Some(hs) = g.get_mut("hooks").and_then(|h| h.as_array_mut()) {
                    let before = hs.len();
                    hs.retain(|h| !is_ours(h));
                    removed += before - hs.len();
                }
            }
            list.retain(|g| g.get("hooks").and_then(|h| h.as_array()).map_or(false, |h| !h.is_empty()));
            if list.is_empty() { hooks.remove(&ev); } else { hooks.insert(ev, Value::Array(list)); }
        }
    }
    let mut log = Vec::new();
    if obj.get("statusLine").map_or(false, is_our_statusline) {
        obj.remove("statusLine");
        log.push("Statusline do monitor removida.".to_string());
    }
    write_json(&file, &settings);
    log.push(format!("{removed} hook(s) do Claude Monitor removido(s)."));
    log
}

/// Remove de todas as contas configuradas (desinstalador)
pub fn uninstall_all() -> Vec<String> {
    let cfg = load_config();
    account_list(&cfg).iter().map(|a| format!("{} ({}): {}", a.name, a.dir.display(), uninstall(&a.dir).join(" "))).collect()
}

