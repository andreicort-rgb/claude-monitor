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
pub fn deep_merge(base: &mut Value, over: Value) {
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

/// Configuração padrão (igual ao DEFAULT_CONFIG de lib/shared.js).
pub fn defaults() -> Value {
    serde_json::json!({
        "autoApprove": true,
        "sessionAutoApprove": {},
        "autoContinue": false,
        "sessionAutoContinue": {},
        "autoContinueDelaySec": 60,
        "soundOnDone": "chime",
        "autoUpdate": true,
        "soundVolume": 60,
        "dismissedSessions": {},
        "autoApproveExclude": [
            "rm\\s+-[a-z]*r[a-z]*f",
            "Remove-Item[^\"]*-Recurse",
            "git\\s+push\\b[^\"]*(--force|-f\\b)",
            "git\\s+reset\\s+--hard",
            "git\\s+clean\\s+-[a-z]*f",
            // escrita (set/kill/merge em global, UPDATE/DELETE, %Save…) numa base RDB; leitura passa
            "^(?=[\\s\\S]*RDB\\d)(?=[\\s\\S]*(\\b(set|s|kill|k|zkill|merge|m)\\s+\\^|\\b(insert\\s+into|delete\\s+from|truncate\\s+table)\\b|\\bupdate\\s+\\S+\\s+set\\b|%(Save|Delete|DeleteId|KillExtent)\\(|\"mode\"\\s*:\\s*\"(set|put|kill|delete)\"))",
            "DROP\\s+(TABLE|DATABASE)",
            "global_kill"
        ],
        "questionsInMonitor": true,
        "permissionsInMonitor": true,
        "questionTimeoutSec": 600,
        "permissionTimeoutSec": 300,
        "usageApi": true,
        // proxy para baixar atualizações: manual (padrão, o da empresa) | windows (o do sistema) | none
        "proxyMode": "manual",
        "proxyHost": "192.168.15.250",
        "proxyPort": 3128,
        "usageApiIntervalSec": 60,
        "mainAccount": { "name": "Principal", "scheme": "vscode" },
        "accounts": [],
        "alwaysOnTop": true,
        "side": "right",
        "collapsed": false,
        "autoHide": false,
        "miniStyle": "mini",
        "snapEdges": true,
        "pos": null,
        "miniPos": null,
        "displayId": null,
        "edgeAlong": 0.5,
        "theme": "black",
        "cards": { "activity": false, "context": true, "stats": false, "spark": false, "buttons": false, "footer": true },
        "activeWindowMin": 240,
        "contextWindow": 400000,
        "alerts": { "notify": true, "contextWarnPct": 60, "contextCritPct": 80, "burnTokensPerMin": 60000, "limitWarnPct": 80 }
    })
}

pub fn load_config() -> Value {
    let mut c = defaults();
    if let Some(v @ Value::Object(_)) = read_json(&state_dir().join("config.json")) {
        deep_merge(&mut c, v);
    }
    c
}

/// Grava só o que mudou (mescla com o arquivo) e devolve a configuração completa.
pub fn save_config(patch: Value) -> Value {
    ensure_dirs();
    let file = state_dir().join("config.json");
    let mut cur = match read_json(&file) { Some(v @ Value::Object(_)) => v, _ => Value::Object(Map::new()) };
    deep_merge(&mut cur, patch);
    write_json(&file, &cur);
    let mut c = defaults();
    deep_merge(&mut c, cur);
    c
}

pub fn home_dir() -> PathBuf { home() }

#[derive(Clone, Debug, serde::Serialize)]
pub struct Account {
    pub id: String,
    pub key: String,
    pub main: bool,
    pub name: String,
    pub dir: PathBuf,
    pub scheme: String,
    /// pasta projects/ normalizada, com "/" no fim (para casar caminhos de transcript)
    pub prefix: String,
}

/// Principal + extras, sem repetir pasta (igual a accountList do JS).
pub fn account_list(cfg: &Value) -> Vec<Account> {
    let mut out: Vec<Account> = Vec::new();
    let mut add = |id: Option<String>, main: bool, name: String, dir: PathBuf, scheme: String| {
        let key = account_key(&dir);
        if out.iter().any(|a| a.key == key) { return; }
        let prefix = format!("{}/", norm_path(&dir.join("projects")));
        out.push(Account { id: id.unwrap_or_else(|| key.clone()), key, main, name, dir, scheme, prefix });
    };
    let m = cfg.get("mainAccount");
    let ms = |k: &str, d: &str| m.and_then(|m| m.get(k)).and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or(d).to_string();
    add(Some("main".into()), true, ms("name", "Principal"), claude_dir(), ms("scheme", "vscode"));
    for a in cfg.get("accounts").and_then(|v| v.as_array()).into_iter().flatten() {
        let Some(dir) = a.get("dir").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else { continue };
        let dir = PathBuf::from(dir);
        let name = a.get("name").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(String::from)
            .unwrap_or_else(|| dir.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default());
        let scheme = a.get("scheme").and_then(|v| v.as_str()).unwrap_or("vscode").to_string();
        add(None, false, name, dir, scheme);
    }
    out
}

pub fn account_of_path<'a>(accounts: &'a [Account], tp: Option<&str>) -> &'a Account {
    match tp {
        Some(tp) if !tp.is_empty() => {
            let n = norm_path(Path::new(tp));
            accounts.iter().find(|a| n.starts_with(&a.prefix)).unwrap_or(&accounts[0])
        }
        _ => &accounts[0],
    }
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
