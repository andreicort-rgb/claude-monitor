//! Ícone e menu da bandeja (port do buildTrayMenu e do clique na bandeja do main.js).
use crate::state::{self as st, b, lock, now};
use crate::win::{self, auto_hide_on, edge_on, eff_collapsed};
use serde_json::{json, Map, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Wry};
use tauri_plugin_autostart::ManagerExt;

const TRAY_ID: &str = "main";

fn item(app: &AppHandle, id: &str, label: &str, enabled: bool) -> MenuItem<Wry> {
    MenuItem::with_id(app, id, label, enabled, None::<&str>).unwrap()
}
fn check(app: &AppHandle, id: &str, label: &str, checked: bool, enabled: bool) -> CheckMenuItem<Wry> {
    CheckMenuItem::with_id(app, id, label, enabled, checked, None::<&str>).unwrap()
}

pub fn build_menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let s = lock();
    let c = s.cfg.clone();
    let upd = s.update.clone();
    let collapsed_cfg = b(&c, "collapsed");
    let ah = auto_hide_on(&c);
    let disp_name = win::disp(&c).name;
    drop(s);
    let sep = || PredefinedMenuItem::separator(app).unwrap();
    let side = st::st(&c, "side", "right").to_string();
    let pos = Submenu::with_items(app, "Posição", true, &[
        &check(app, "side:right", "Direita", side == "right", true),
        &check(app, "side:left", "Esquerda", side == "left", true),
        &check(app, "side:top", "Topo (centro)", side == "top", true),
        &check(app, "side:bottom", "Inferior (centro)", side == "bottom", true),
    ])?;
    let mini = st::st(&c, "miniStyle", "mini").to_string();
    let snap = b(&c, "snapEdges");
    let mini_menu = Submenu::with_items(app, "Modo mini", true, &[
        &check(app, "mini:mini", "Mini (medidores)", mini == "mini", true),
        &check(app, "mini:edge", "Escondido na borda (abre com o mouse)", mini == "edge", snap),
    ])?;
    let displays = win::all_displays();
    let mon_items: Vec<CheckMenuItem<Wry>> = displays.iter().enumerate().map(|(i, d)| {
        let label = format!("Monitor {} · {}×{}", i + 1, (d.bounds.w / d.sf).round(), (d.bounds.h / d.sf).round());
        check(app, &format!("disp:{}", d.name), &label, d.name == disp_name, true)
    }).collect();
    let mon_refs: Vec<&dyn tauri::menu::IsMenuItem<Wry>> = mon_items.iter().map(|m| m as &dyn tauri::menu::IsMenuItem<Wry>).collect();
    let mon = Submenu::with_items(app, "Monitor", true, &mon_refs)?;
    let ctxw = c.get("contextWindow").and_then(|v| v.as_u64()).unwrap_or(0);
    let ctx_menu = Submenu::with_items(app, "Janela de contexto", true, &[
        &check(app, "ctx:200000", "200k", ctxw == 200000, true),
        &check(app, "ctx:400000", "400k", ctxw == 400000, true),
        &check(app, "ctx:1000000", "1M", ctxw == 1000000, true),
        &check(app, "ctx:0", "Automático (200k → 1M)", ctxw == 0, true),
    ])?;
    let startup = app.autolaunch().is_enabled().unwrap_or(false);
    let update_item = match upd.get("status").and_then(|v| v.as_str()).unwrap_or("") {
        "ready" => item(app, "update:install", &format!("Atualizar para {} e reiniciar", upd.get("version").and_then(|v| v.as_str()).unwrap_or("")), true),
        "downloading" => item(app, "noop", &format!("Baixando {}… {}%", upd.get("version").and_then(|v| v.as_str()).unwrap_or("atualização"), upd.get("percent").and_then(|v| v.as_u64()).unwrap_or(0)), false),
        "dev" => item(app, "noop", "Atualizações: só no app instalado", false),
        _ => item(app, "update:check", "Procurar atualizações", true),
    };
    let hooks = crate::hooks::menu_items(app);
    let hook_refs: Vec<&dyn tauri::menu::IsMenuItem<Wry>> = hooks.iter().map(|h| h.as_ref()).collect();
    let mut items: Vec<&dyn tauri::menu::IsMenuItem<Wry>> = Vec::new();
    let open_full = item(app, "open", "Abrir o painel", true);
    let toggle = item(app, "toggle", "Mostrar / esconder", true);
    let settings = item(app, "settings", "Configurações…", true);
    let (s1, s2, s3) = (sep(), sep(), sep());
    let top = check(app, "alwaysOnTop", "Sempre visível", b(&c, "alwaysOnTop"), true);
    let col = check(app, "collapsed", "Recolhido", collapsed_cfg, !ah);
    let autoh = check(app, "autoHide", "Ocultar automaticamente (abre com o mouse)", b(&c, "autoHide") && snap, snap);
    let snapi = check(app, "snapEdges", "Grudar nas bordas", snap, true);
    let st_item = check(app, "startup", "Iniciar com o Windows", startup, true);
    let data = item(app, "data", "Abrir pasta de dados", true);
    let quit = item(app, "quit", "Sair", true);
    items.extend([&open_full as &dyn tauri::menu::IsMenuItem<Wry>, &toggle, &settings, &update_item, &s1, &top, &pos, &col, &autoh, &mini_menu, &snapi, &mon, &st_item, &ctx_menu, &s2]);
    items.extend(hook_refs);
    items.extend([&s3 as &dyn tauri::menu::IsMenuItem<Wry>, &data, &quit]);
    Menu::with_items(app, &items)
}

pub fn refresh() {
    let app = st::ctx().app.clone();
    let a2 = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let (Some(t), Ok(m)) = (a2.tray_by_id(TRAY_ID), build_menu(&a2)) { let _ = t.set_menu(Some(m)); }
    });
}

pub fn set_tooltip(txt: &str) {
    if let Some(t) = st::ctx().app.tray_by_id(TRAY_ID) { let _ = t.set_tooltip(Some(txt)); }
}

fn on_menu(app: &AppHandle, id: &str) {
    let pref = |k: &str, v: Value| { let mut m = Map::new(); m.insert(k.into(), v); crate::cmds::set_pref(m); };
    match id {
        "open" => open_full(),
        "toggle" => { if let Some(w) = win::main_win() { if w.is_visible().unwrap_or(false) { let _ = w.hide(); } else { raise(); } } }
        "settings" => crate::cmds::open_settings(),
        "update:install" => crate::updater::install(),
        "update:check" => crate::updater::check(),
        "alwaysOnTop" | "collapsed" | "autoHide" | "snapEdges" => { let cur = b(&lock().cfg, id); pref(id, json!(!cur)); }
        "startup" => { crate::cmds::set_startup(!app.autolaunch().is_enabled().unwrap_or(false)); }
        "data" => { let _ = tauri_plugin_opener::open_path(monitor_core::shared::state_dir(), None::<&str>); }
        "quit" => app.exit(0),
        _ => {
            if let Some(v) = id.strip_prefix("side:") { pref("side", json!(v)); }
            else if let Some(v) = id.strip_prefix("mini:") { pref("miniStyle", json!(v)); }
            else if let Some(v) = id.strip_prefix("disp:") { pref("displayId", json!(v)); }
            else if let Some(v) = id.strip_prefix("ctx:") { st::save(json!({ "contextWindow": v.parse::<u64>().unwrap_or(0) })); refresh(); crate::tick::schedule(); crate::cmds::notify_settings(); }
            else if let Some(acc) = id.strip_prefix("hooks:install:") { crate::hooks::install_dialog(acc.to_string(), false); }
            else if let Some(acc) = id.strip_prefix("hooks:ask:") { crate::hooks::install_dialog(acc.to_string(), true); }
            else if let Some(acc) = id.strip_prefix("hooks:remove:") { crate::hooks::uninstall_dialog(acc.to_string()); }
        }
    }
}

// ---------- mostrar / trazer para a frente ----------
pub fn raise() {
    if let Some(w) = win::main_win() { let _ = w.show(); let _ = w.set_focus(); }
}
pub fn show_inactive() {
    if let Some(w) = win::main_win() { let _ = w.show(); }
}
/// Abre o painel completo (bandeja, duplo clique, menu)
pub fn open_full() {
    let Some(w) = win::main_win() else { return };
    if !w.is_visible().unwrap_or(false) { let _ = w.show(); }
    let (ah, collapsed) = { let s = lock(); (auto_hide_on(&s.cfg), b(&s.cfg, "collapsed")) };
    if ah { lock().peek_hold_until = now() + 8000; win::peek(true); }
    else if collapsed { let mut m = Map::new(); m.insert("collapsed".into(), json!(false)); crate::cmds::set_pref(m); }
    raise();
}
/// Clique simples: oculto → mini (no modo borda, abre o painel); coberto → só traz para a frente;
/// mini → expande; expandido → oculta. Duplo clique: sempre abre o painel.
fn tray_click() {
    let Some(w) = win::main_win() else { return };
    let last_blur = crate::state::LAST_BLUR.load(Ordering::Relaxed);
    let (edge, top, collapsed, ah) = { let s = lock(); (edge_on(&s.cfg), b(&s.cfg, "alwaysOnTop"), eff_collapsed(&s), auto_hide_on(&s.cfg)) };
    if !w.is_visible().unwrap_or(false) {
        if edge { return open_full(); }
        if !collapsed { let mut m = Map::new(); m.insert("collapsed".into(), json!(true)); crate::cmds::set_pref(m); }
        return raise();
    }
    let front = top || w.is_focused().unwrap_or(false) || now().saturating_sub(last_blur) < 1500;
    if !front { return raise(); }
    if collapsed { return open_full(); }
    if ah { lock().peek_hold_until = 0; win::peek(false); return; }
    let _ = w.hide();
}

static CLICK_GEN: AtomicU64 = AtomicU64::new(0);
static LAST_DBL: AtomicU64 = AtomicU64::new(0);

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let menu = build_menu(app)?;
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(app.default_window_icon().unwrap().clone())
        .tooltip("Claude Monitor")
        .menu(&menu)
        .show_menu_on_left_click(false)
        // fora da thread principal: as ações pegam o estado e mexem na janela
        .on_menu_event(|app, e| { let app = app.clone(); let id = e.id().as_ref().to_string(); std::thread::spawn(move || on_menu(&app, &id)); })
        .on_tray_icon_event(|_tray, e| match e {
            // No Windows um duplo clique chega como clique + duplo clique + clique: o clique simples
            // espera um instante para ver se vem o duplo, e o clique que fecha o duplo é ignorado.
            TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => {
                if now().saturating_sub(LAST_DBL.load(Ordering::Relaxed)) < 600 { return; }
                let gen = CLICK_GEN.fetch_add(1, Ordering::SeqCst) + 1;
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(250));
                    if CLICK_GEN.load(Ordering::SeqCst) == gen { tray_click(); }
                });
            }
            TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => {
                LAST_DBL.store(now(), Ordering::Relaxed);
                CLICK_GEN.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(open_full);
            }
            _ => {}
        })
        .build(app)?;
    Ok(())
}

