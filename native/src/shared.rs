//! Caminhos, configuração e utilitários (igual a lib/shared.js, só o que os hooks usam).
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

pub fn state_dir() -> PathBuf {
    match std::env::var_os("CLAUDE_MONITOR_DIR") {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => home().join(".claude-monitor"),
    }
}

pub fn claude_dir() -> PathBuf {
    match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => home().join(".claude"),
    }
}

pub fn sessions_dir() -> PathBuf { state_dir().join("sessions") }
pub fn pending_dir() -> PathBuf { state_dir().join("pending") }
pub fn answers_dir() -> PathBuf { state_dir().join("answers") }

pub fn ensure_dirs() {
    for d in [sessions_dir(), pending_dir(), answers_dir()] {
        let _ = fs::create_dir_all(d);
    }
}

pub fn read_json(file: &Path) -> Option<Value> {
    let txt = fs::read_to_string(file).ok()?;
    serde_json::from_str(txt.trim_start_matches('\u{feff}')).ok()
}

pub fn read_obj(file: &Path) -> Map<String, Value> {
    match read_json(file) {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

/// Grava num .tmp e renomeia (o monitor nunca lê um arquivo pela metade).
pub fn write_json(file: &Path, v: &Value) {
    let data = serde_json::to_string_pretty(v).unwrap_or_default();
    let tmp = PathBuf::from(format!("{}.{}.{}.tmp", file.display(), std::process::id(), now_ms()));
    if fs::write(&tmp, &data).is_ok() && fs::rename(&tmp, file).is_ok() {
        return;
    }
    let _ = fs::remove_file(&tmp);
    let _ = fs::write(file, &data);
}

pub fn safe_id(s: &str) -> String {
    let s = if s.is_empty() { "desconhecida" } else { s };
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect()
}

/// Mescla como o deepMerge do JS: objetos por chave, o resto (inclusive listas) substitui.
fn deep_merge(base: &mut Value, over: Value) {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) => {
            for (k, v) in o {
                match b.get_mut(&k) {
                    Some(bv @ Value::Object(_)) if v.is_object() => deep_merge(bv, v),
                    _ => { b.insert(k, v); }
                }
            }
        }
        (b, o) => *b = o,
    }
}

/// Padrões de lib/shared.js que os hooks usam.
fn defaults() -> Value {
    serde_json::json!({
        "autoApprove": true,
        "sessionAutoApprove": {},
        "autoApproveExclude": [
            "rm\\s+-[a-z]*r[a-z]*f",
            "Remove-Item[^\"]*-Recurse",
            "git\\s+push\\b[^\"]*(--force|-f\\b)",
            "git\\s+reset\\s+--hard",
            "git\\s+clean\\s+-[a-z]*f",
            "RDB\\d",
            "DROP\\s+(TABLE|DATABASE)",
            "global_kill"
        ],
        "questionsInMonitor": true,
        "permissionsInMonitor": true,
        "questionTimeoutSec": 600,
        "permissionTimeoutSec": 300
    })
}

pub fn load_config() -> Value {
    let mut c = defaults();
    if let Some(v @ Value::Object(_)) = read_json(&state_dir().join("config.json")) {
        deep_merge(&mut c, v);
    }
    c
}

pub fn monitor_alive() -> bool {
    fs::metadata(state_dir().join("heartbeat"))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .map(|d| d.as_millis() < 15000)
        .unwrap_or(false)
}

// ---------- contas (mesma chave do lib/shared.js) ----------
fn absolute(p: &Path) -> PathBuf {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

pub fn norm_path(p: &Path) -> String {
    let s = absolute(p).to_string_lossy().replace('\\', "/");
    s.trim_end_matches('/').to_lowercase()
}

pub fn account_key(dir: &Path) -> String {
    let mut h = sha1_smol::Sha1::new();
    h.update(norm_path(dir).as_bytes());
    h.digest().to_string()[..10].to_string()
}

/// <dir>/projects/<projeto>/<sessão>.jsonl -> <dir>
pub fn config_dir_of_transcript(tp: &str) -> Option<PathBuf> {
    if tp.is_empty() { return None; }
    let p = Path::new(tp);
    let projects = p.parent()?.parent()?;
    if projects.file_name()?.to_string_lossy().to_lowercase() != "projects" { return None; }
    projects.parent().map(|d| d.to_path_buf())
}

pub fn ratelimits_file(dir: &Path) -> PathBuf {
    state_dir().join(format!("ratelimits-{}.json", account_key(dir)))
}

// ---------- processo pai (o Claude que chamou o hook) ----------
#[cfg(windows)]
pub fn parent_pid() -> u32 {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    let me = std::process::id();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE { return 0; }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found = 0;
        if Process32FirstW(snap, &mut e) != 0 {
            loop {
                if e.th32ProcessID == me { found = e.th32ParentProcessID; break; }
                if Process32NextW(snap, &mut e) == 0 { break; }
            }
        }
        CloseHandle(snap);
        found
    }
}

#[cfg(not(windows))]
pub fn parent_pid() -> u32 {
    std::os::unix::process::parent_id()
}
