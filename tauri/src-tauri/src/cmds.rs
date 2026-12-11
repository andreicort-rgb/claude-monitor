//! Comandos chamados pela interface (os ipcMain.handle do main.js) e preferências.
use crate::state::{self as st, b, lock, now};
use crate::win::{self, auto_hide_on};
use monitor_core::shared as S;
use serde_json::{json, Map, Value};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_autostart::ManagerExt;

const THEMES: [&str; 16] = ["black", "graphite", "midnight", "amethyst", "forest", "wine", "ocean", "light", "coffee", "amber", "rose", "indigo", "sky", "rust", "neon", "sand"];
const CARD_KEYS: [&str; 6] = ["activity", "context", "stats", "spark", "buttons", "footer"];
const WINDOW_KEYS: [&str; 8] = ["alwaysOnTop", "side", "collapsed", "autoHide", "snapEdges", "displayId", "theme", "miniStyle"];
const BOOL_KEYS: [&str; 10] = ["autoUpdate", "alwaysOnTop", "collapsed", "autoHide", "snapEdges", "autoApprove", "autoContinue", "usageApi", "questionsInMonitor", "permissionsInMonitor"];
const NUM_KEYS: [(&str, f64, f64); 6] = [("soundVolume", 0.0, 100.0), ("autoContinueDelaySec", 0.0, 1800.0), ("usageApiIntervalSec", 30.0, 3600.0), ("activeWindowMin", 10.0, 1440.0), ("questionTimeoutSec", 30.0, 3600.0), ("permissionTimeoutSec", 30.0, 3600.0)];
const ALERT_NUM: [(&str, f64, f64); 4] = [("contextWarnPct", 10.0, 100.0), ("contextCritPct", 10.0, 100.0), ("limitWarnPct", 10.0, 100.0), ("burnTokensPerMin", 1000.0, 10_000_000.0)];
const SOUNDS: [&str; 13] = ["none", "chime", "drop", "chord", "pop", "soft", "marimba", "ping", "harp", "bowl", "rise", "bubble", "digital"];
pub const SCHEMES: [(&str, &str); 3] = [("vscode", "VS Code"), ("vscodium", "VSCodium"), ("vscode-insiders", "VS Code Insiders")];

/// A regra antiga "RDB\\d" barrava até leitura em base RDB: troca pela que só barra escrita
/// (só em quem gravou a lista; quem usa o padrão já recebe a nova).
pub fn migrate_rules() {
    let file = S::state_dir().join("config.json");
    let mut raw = S::read_obj(&file);
    let Some(Value::Array(list)) = raw.get("autoApproveExclude").cloned() else { return };
    if !list.iter().any(|v| v.as_str() == Some("RDB\\d")) { return; }
    let new_rule = S::defaults()["autoApproveExclude"].as_array().and_then(|a| a.iter().find(|v| v.as_str().map_or(false, |s| s.starts_with("^(?=[\\s\\S]*RDB"))).cloned());
    let Some(new_rule) = new_rule else { return };
    let list: Vec<Value> = list.into_iter().map(|v| if v.as_str() == Some("RDB\\d") { new_rule.clone() } else { v }).collect();
    raw.insert("autoApproveExclude".into(), Value::Array(list));
    S::write_json(&file, &Value::Object(raw));
}

pub fn notify_settings() {
    let _ = st::ctx().app.emit_to("settings", "settings-changed", ());
}

/// Preferências de janela (bandeja, botões do painel, configurações)
pub fn set_pref(mut patch: Map<String, Value>) {
    let mut s = lock();
    let c = s.cfg.clone();
    // outro monitor: a posição solta é recalculada lá
    if patch.get("displayId").map_or(false, |v| Some(v) != c.get("displayId")) { patch.insert("pos".into(), Value::Null); patch.insert("miniPos".into(), Value::Null); }
    // solto não tem auto-ocultar: desligar a borda desliga o auto-ocultar
    if patch.get("snapEdges") == Some(&json!(false)) { patch.insert("autoHide".into(), json!(false)); }
    let snap_after = patch.get("snapEdges").and_then(|v| v.as_bool()).unwrap_or_else(|| b(&c, "snapEdges"));
    if patch.get("autoHide") == Some(&json!(true)) && !snap_after { patch.remove("autoHide"); }
    // auto-ocultar: recolher/expandir só espia, não muda a preferência guardada
    if auto_hide_on(&c) && patch.contains_key("collapsed") && !patch.contains_key("autoHide") && !patch.contains_key("snapEdges") && !patch.contains_key("miniStyle") {
        let collapsed = patch.remove("collapsed").and_then(|v| v.as_bool()).unwrap_or(false);
        if !patch.is_empty() { s.cfg = S::save_config(Value::Object(patch)); }
        drop(s);
        win::peek(!collapsed);
        crate::tray::refresh();
        return;
    }
    if patch.contains_key("autoHide") || patch.contains_key("miniStyle") { s.peeking = false; }
    s.cfg = S::save_config(Value::Object(patch));
    win::apply_window_prefs(&mut s);
    drop(s);
    crate::tray::refresh();
    notify_settings();
}

pub fn set_startup(on: bool) {
    let app = &st::ctx().app;
    let al = app.autolaunch();
    let _ = if on { al.enable() } else { al.disable() };
    // a escolha fica guardada: a atualização reinstala o app e apaga a chave do registro
    st::save(json!({ "startup": on }));
    crate::tray::refresh();
    notify_settings();
}

pub fn open_settings() {
    let app = st::ctx().app.clone();
    if let Some(w) = app.get_webview_window("settings") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let a2 = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = WebviewWindowBuilder::new(&a2, "settings", WebviewUrl::App("settings.html".into()))
            .title("Claude Monitor · Configurações")
            .inner_size(540.0, 760.0)
            .min_inner_size(440.0, 480.0)
            .background_color(tauri::window::Color(0x17, 0x18, 0x1c, 255))
            .build();
    });
}

fn display_list() -> Vec<Value> {
    win::all_displays().iter().enumerate().map(|(i, d)| json!({
        "id": d.name, "label": format!("Monitor {} · {}×{}", i + 1, (d.bounds.w / d.sf).round(), (d.bounds.h / d.sf).round()),
    })).collect()
}

// Outras pastas de configuração do Claude Code na pasta do usuário (ex.: ~/.claude-codium)
fn detect_account_dirs(known: &[monitor_core::shared::Account]) -> Vec<String> {
    let have: Vec<String> = known.iter().map(|a| S::norm_path(&a.dir)).collect();
    let mut out = Vec::new();
    let home = S::home_dir();
    if let Ok(rd) = std::fs::read_dir(&home) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let lower = name.to_lowercase();
            if !lower.starts_with(".claude") || lower == ".claude-monitor" { continue; }
            let p = e.path();
            if !p.is_dir() || have.contains(&S::norm_path(&p)) { continue; }
            if p.join(".credentials.json").exists() || p.join("projects").exists() { out.push(p.to_string_lossy().to_string()); }
        }
    }
    out
}

// ---------- comandos ----------
#[tauri::command]
pub async fn get_state() -> Option<Value> { lock().last_state.clone() }

#[tauri::command]
pub async fn set_pref_cmd(patch: Map<String, Value>) -> bool {
    let mut allowed = Map::new();
    for k in ["alwaysOnTop", "side", "collapsed", "autoHide", "snapEdges", "miniStyle"] {
        if let Some(v) = patch.get(k) { allowed.insert(k.into(), v.clone()); }
    }
    if let Some(sd) = allowed.get("side").and_then(|v| v.as_str()) { if !["left", "right", "top", "bottom"].contains(&sd) { allowed.remove("side"); } }
    if let Some(m) = allowed.get("miniStyle").cloned() { allowed.insert("miniStyle".into(), json!(if m == json!("edge") { "edge" } else { "mini" })); }
    for k in ["autoHide", "snapEdges", "alwaysOnTop", "collapsed"] {
        if let Some(v) = allowed.get(k).cloned() { allowed.insert(k.into(), json!(v.as_bool().unwrap_or(false))); }
    }
    std::thread::spawn(move || set_pref(allowed));
    true
}

#[tauri::command]
pub async fn set_auto_approve(session_id: Option<String>, value: bool) -> bool {
    match session_id { Some(id) => { st::save(json!({ "sessionAutoApprove": { id: value } })); } None => { st::save(json!({ "autoApprove": value })); } }
    crate::tick::schedule();
    true
}
#[tauri::command]
pub async fn set_auto_continue(session_id: Option<String>, value: bool) -> bool {
    match session_id { Some(id) => { st::save(json!({ "sessionAutoContinue": { id: value } })); } None => { st::save(json!({ "autoContinue": value })); } }
    crate::tick::schedule();
    true
}

#[tauri::command]
pub async fn get_settings(app: AppHandle) -> Value {
    let c = S::load_config();
    let mut rest = c.as_object().cloned().unwrap_or_default();
    for k in ["sessionAutoApprove", "sessionAutoContinue", "dismissedSessions", "pos", "miniPos", "packagedInit"] { rest.remove(k); }
    rest.insert("displayId".into(), json!(win::disp(&c).name));
    let exe = lock().native_hook.clone();
    let accs: Vec<Value> = S::account_list(&c).iter().map(|a| json!({
        "id": a.id, "main": a.main, "name": a.name, "dir": a.dir, "scheme": a.scheme,
        "hooks": crate::hooks::status_of(&a.dir, exe.as_deref()), "login": a.dir.join(".credentials.json").exists(),
    })).collect();
    let known = S::account_list(&c);
    json!({
        "cfg": Value::Object(rest), "displays": display_list(), "startup": app.autolaunch().is_enabled().unwrap_or(false),
        "hooks": crate::hooks::status_of(&S::claude_dir(), exe.as_deref()), "nativeHook": exe.is_some(),
        "dataDir": S::state_dir(), "version": app.package_info().version.to_string(), "update": lock().update.clone(),
        "accounts": accs, "detected": detect_account_dirs(&known),
        "schemes": SCHEMES.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
    })
}

#[tauri::command]
pub async fn save_settings(patch: Map<String, Value>) -> Value {
    let mut out = Map::new();
    let mut errors = Map::new();
    let num = |v: &Value, lo: f64, hi: f64| v.as_f64().map(|n| n.round().clamp(lo, hi));
    for k in BOOL_KEYS { if let Some(v) = patch.get(k) { out.insert(k.into(), json!(v.as_bool().unwrap_or(false))); } }
    if let Some(v) = patch.get("side") { let sd = v.as_str().unwrap_or(""); out.insert("side".into(), json!(if ["left", "right", "top", "bottom"].contains(&sd) { sd } else { "right" })); }
    if let Some(v) = patch.get("miniStyle") { out.insert("miniStyle".into(), json!(if v == "edge" { "edge" } else { "mini" })); }
    if let Some(v) = patch.get("displayId") { let id = v.as_str().map(String::from).unwrap_or_else(|| v.to_string()); if win::all_displays().iter().any(|d| d.name == id) { out.insert("displayId".into(), json!(id)); } }
    if let Some(v) = patch.get("theme") { let t = v.as_str().unwrap_or(""); out.insert("theme".into(), json!(if THEMES.contains(&t) { t } else { "black" })); }
    if let Some(Value::Object(cards)) = patch.get("cards") {
        let mut c = Map::new();
        for k in CARD_KEYS { if let Some(v) = cards.get(k) { c.insert(k.into(), json!(v.as_bool().unwrap_or(false))); } }
        if !c.is_empty() { out.insert("cards".into(), Value::Object(c)); }
    }
    if let Some(v) = patch.get("proxyMode") { let m = v.as_str().unwrap_or(""); out.insert("proxyMode".into(), json!(if ["manual", "windows", "none"].contains(&m) { m } else { "manual" })); }
    if let Some(v) = patch.get("proxyHost") {
        let h: String = v.as_str().unwrap_or("").trim().chars().filter(|c| c.is_ascii_alphanumeric() || ".-_".contains(*c)).take(100).collect();
        if h.is_empty() { errors.insert("proxyHost".into(), json!("Informe o endereço do proxy")); } else { out.insert("proxyHost".into(), json!(h)); }
    }
    if let Some(n) = patch.get("proxyPort").and_then(|v| num(v, 1.0, 65535.0)) { out.insert("proxyPort".into(), json!(n as i64)); }
    if let Some(v) = patch.get("soundOnDone") { let sn = v.as_str().unwrap_or(""); out.insert("soundOnDone".into(), json!(if SOUNDS.contains(&sn) { sn } else { "none" })); }
    for (k, lo, hi) in NUM_KEYS { if let Some(n) = patch.get(k).and_then(|v| num(v, lo, hi)) { out.insert(k.into(), json!(n as i64)); } }
    if let Some(n) = patch.get("contextWindow").and_then(|v| v.as_f64()) { if [0.0, 200000.0, 400000.0, 1000000.0].contains(&n) { out.insert("contextWindow".into(), json!(n as i64)); } }
    if let Some(Value::Object(al)) = patch.get("alerts") {
        let mut a = Map::new();
        if let Some(v) = al.get("notify") { a.insert("notify".into(), json!(v.as_bool().unwrap_or(false))); }
        for (k, lo, hi) in ALERT_NUM { if let Some(n) = al.get(k).and_then(|v| num(v, lo, hi)) { a.insert(k.into(), json!(n as i64)); } }
        if !a.is_empty() { out.insert("alerts".into(), Value::Object(a)); }
    }
    if let Some(Value::Array(list)) = patch.get("autoApproveExclude") {
        let list: Vec<String> = list.iter().filter_map(|x| x.as_str()).map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
        let bad: Vec<&String> = list.iter().filter(|x| fancy_ok(x).is_err()).collect();
        if !bad.is_empty() { errors.insert("autoApproveExclude".into(), json!(format!("Expressão inválida: {}", bad.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" · ")))); }
        else { out.insert("autoApproveExclude".into(), json!(list)); }
    }
    // contas: nome, pasta de configuração do Claude Code e o editor
    let scheme_ok = |v: Option<&Value>| v.and_then(|x| x.as_str()).filter(|x| SCHEMES.iter().any(|(id, _)| id == x)).unwrap_or("vscode").to_string();
    if let Some(Value::Object(m)) = patch.get("mainAccount") {
        let mut o = Map::new();
        if let Some(n) = m.get("name") { let n: String = n.as_str().unwrap_or("").trim().chars().take(40).collect(); o.insert("name".into(), json!(if n.is_empty() { "Principal".into() } else { n })); }
        if m.contains_key("scheme") { o.insert("scheme".into(), json!(scheme_ok(m.get("scheme")))); }
        if !o.is_empty() { out.insert("mainAccount".into(), Value::Object(o)); }
    }
    let mut accounts_changed = false;
    if let Some(Value::Array(list)) = patch.get("accounts") {
        let mut ok: Vec<Value> = Vec::new();
        let mut bad = Vec::new();
        for a in list {
            let dir = a.get("dir").and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
            if dir.is_empty() { continue; }
            let p = std::path::PathBuf::from(&dir);
            if !p.is_absolute() || !p.is_dir() { bad.push(dir); continue; }
            if S::norm_path(&p) == S::norm_path(&S::claude_dir()) { bad.push(format!("{dir} (é a conta principal)")); continue; }
            if ok.iter().any(|x| S::norm_path(std::path::Path::new(x["dir"].as_str().unwrap_or(""))) == S::norm_path(&p)) { continue; }
            let name: String = a.get("name").and_then(|v| v.as_str()).unwrap_or("").trim().chars().take(40).collect();
            let name = if name.is_empty() { p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default() } else { name };
            ok.push(json!({ "name": name, "dir": dir, "scheme": scheme_ok(a.get("scheme")) }));
        }
        if !bad.is_empty() { errors.insert("accounts".into(), json!(format!("Pasta inválida: {}", bad.join(" · ")))); }
        out.insert("accounts".into(), Value::Array(ok));
        accounts_changed = true;
    }
    if let Some(v) = patch.get("startup") { set_startup(v.as_bool().unwrap_or(false)); }
    let mut win_patch = Map::new();
    for k in WINDOW_KEYS { if let Some(v) = out.remove(k) { win_patch.insert(k.into(), v); } }
    if !out.is_empty() { st::save(Value::Object(out)); }
    if accounts_changed { crate::tick::restart_watchers(); }
    if !win_patch.is_empty() { std::thread::spawn(move || set_pref(win_patch)); } else { crate::tray::refresh(); }
    crate::tick::schedule();
    json!({ "ok": errors.is_empty(), "errors": Value::Object(errors) })
}
fn fancy_ok(p: &str) -> Result<(), ()> {
    // mesma validação do hook (regex do JS, sem diferenciar maiúsculas)
    monitor_core::hook::regex_ok(p).then_some(()).ok_or(())
}

#[tauri::command]
pub async fn open_settings_cmd() -> bool { open_settings(); true }

#[tauri::command]
pub async fn drag_start(x: f64, y: f64) { win::start_drag(x, y); }
#[tauri::command]
pub async fn drag_end() { std::thread::spawn(win::stop_drag); }
#[tauri::command]
pub async fn pointer_held(on: bool) { lock().pointer_held = if on { now() } else { 0 }; }
#[tauri::command]
pub async fn slide_ack(seq: u64) { win::slide_ack(seq); }

#[tauri::command]
pub async fn dismiss_session(session_id: String) -> bool {
    // grava direto para poder limpar entradas antigas (o merge da config não apaga chaves)
    let file = S::state_dir().join("config.json");
    let mut raw = S::read_obj(&file);
    let week = now().saturating_sub(7 * 86_400_000);
    let mut keep = Map::new();
    if let Some(Value::Object(d)) = raw.get("dismissedSessions") { for (k, v) in d { if v.as_u64().unwrap_or(0) > week { keep.insert(k.clone(), v.clone()); } } }
    keep.insert(session_id, json!(now()));
    raw.insert("dismissedSessions".into(), Value::Object(keep));
    S::write_json(&file, &Value::Object(raw));
    st::reload_cfg();
    crate::tick::schedule();
    true
}
#[tauri::command]
pub async fn answer(id: String, payload: Value) -> bool {
    monitor_core::collector::answer(&id, &payload);
    crate::tick::schedule_in(400);
    true
}
#[tauri::command]
pub async fn release(id: String) -> bool {
    monitor_core::collector::cancel_pending(&id);
    crate::tick::schedule_in(300);
    true
}
#[tauri::command]
pub async fn refresh_usage() -> bool { crate::tick::refresh_usage(); true }
#[tauri::command]
pub async fn open_path(path: String) -> bool {
    if std::path::Path::new(&path).exists() { let _ = tauri_plugin_opener::open_path(path, None::<&str>); }
    true
}
#[tauri::command]
pub async fn open_data_dir() -> bool { let _ = tauri_plugin_opener::open_path(S::state_dir(), None::<&str>); true }
#[tauri::command]
pub async fn hide() -> bool { if let Some(w) = win::main_win() { let _ = w.hide(); } true }

fn place_if(cond: impl Fn(&st::Inner) -> bool) {
    let mut s = lock();
    if cond(&s) && s.drag.is_none() && !s.sliding { let r = win::bounds(&s); win::place(&mut s, r); }
}
#[tauri::command]
pub async fn side_height(h: f64) -> bool {
    let h = h.round();
    let changed = { let mut s = lock(); if h > 0.0 && (h - s.side_height).abs() > 2.0 { s.side_height = h; true } else { false } };
    if changed { place_if(|s| !win::is_horiz(&s.cfg) && !win::eff_collapsed(s)); }
    true
}
#[tauri::command]
pub async fn top_height(size: Value) -> bool {
    let h = size.get("h").and_then(|v| v.as_f64()).or_else(|| size.as_f64()).unwrap_or(0.0).round();
    let w = size.get("w").and_then(|v| v.as_f64()).unwrap_or(0.0).round();
    let changed = {
        let mut s = lock();
        let mut ch = false;
        if h > 0.0 && (h - s.top_height).abs() > 2.0 { s.top_height = h; ch = true; }
        if w > 0.0 && (w - s.top_width).abs() > 2.0 { s.top_width = w; ch = true; }
        ch
    };
    if changed { place_if(|s| win::is_horiz(&s.cfg) && !win::eff_collapsed(s)); }
    true
}
#[tauri::command]
pub async fn mini_height(size: Value) -> bool {
    let w = size.get("w").and_then(|v| v.as_f64()).unwrap_or(0.0).round();
    let h = size.get("h").and_then(|v| v.as_f64()).or_else(|| size.as_f64()).unwrap_or(0.0).round();
    let top = size.get("top").and_then(|v| v.as_bool()).unwrap_or(false);
    let changed = {
        let mut s = lock();
        let mut ch = false;
        if top {
            if w > 0.0 && (w - s.mini_width_top).abs() > 1.0 { s.mini_width_top = w; ch = true; }
            if h > 0.0 && (h - s.mini_height_top).abs() > 1.0 { s.mini_height_top = h; ch = true; }
        } else if h > 0.0 && (h - s.mini_height).abs() > 1.0 { s.mini_height = h; ch = true; }
        ch
    };
    if changed { place_if(win::eff_collapsed); }
    true
}
