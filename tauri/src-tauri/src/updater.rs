//! Atualização pelas releases do GitHub (tauri-plugin-updater, pacotes assinados).
//! Procura ao abrir e a cada hora, baixa em segundo plano e deixa pronta; com "Atualizar sozinho",
//! instala quando o painel não está em uso (sem pergunta pendente, sem o mouse em cima).
use crate::state::{self as st, b, lock};
use crate::win;
use serde_json::json;
use std::sync::Mutex;
use std::time::Duration;
use tauri_plugin_updater::{Update, UpdaterExt};

static READY: Mutex<Option<(Update, Vec<u8>)>> = Mutex::new(None);

fn set(patch: serde_json::Value) {
    {
        let mut s = lock();
        if let (Some(u), serde_json::Value::Object(p)) = (s.update.as_object_mut(), patch) { for (k, v) in p { u.insert(k, v); } }
    }
    crate::tray::refresh();
    crate::cmds::notify_settings();
    crate::tick::schedule();
}

pub fn init() {
    if cfg!(debug_assertions) { set(json!({ "status": "dev" })); return; }
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(15));
        loop {
            check();
            std::thread::sleep(Duration::from_secs(3600));
        }
    });
    // instala sozinho num momento em que o painel não está em uso
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_secs(20));
        let (auto, ready) = { let s = lock(); (b(&s.cfg, "autoUpdate"), s.update["status"] == "ready") };
        if !auto || !ready || !idle() { continue; }
        let v = lock().update["version"].as_str().unwrap_or("").to_string();
        crate::tick::notify(&format!("update-auto-{v}"), "Claude Monitor atualizando", &format!("Instalando a versão {v}; o monitor volta sozinho em instantes."), 0);
        std::thread::sleep(Duration::from_millis(1500));
        install();
    });
}

fn idle() -> bool {
    let s = lock();
    if s.drag.is_some() || s.sliding { return false; }
    if s.last_state.as_ref().and_then(|v| v["pending"].as_array()).map_or(0, |a| a.len()) > 0 { return false; }
    drop(s);
    if let (Some(w), Ok(p)) = (win::main_win(), st::ctx().app.cursor_position()) {
        if w.is_visible().unwrap_or(false) {
            let r = win::win_rect(&w);
            if p.x >= r.x - 20.0 && p.x < r.x + r.w + 20.0 && p.y >= r.y - 20.0 && p.y < r.y + r.h + 20.0 { return false; }
        }
    }
    true
}

pub fn check() {
    if cfg!(debug_assertions) { return; }
    let status = lock().update["status"].as_str().unwrap_or("").to_string();
    if status == "downloading" || status == "ready" || status == "checking" { return; }
    tauri::async_runtime::spawn(async {
        set(json!({ "status": "checking", "error": null }));
        let app = st::ctx().app.clone();
        let res = match app.updater() { Ok(u) => u.check().await, Err(e) => Err(e) };
        match res {
            Ok(Some(update)) => {
                let version = update.version.clone();
                set(json!({ "status": "downloading", "version": version, "percent": 0 }));
                let mut got = 0usize;
                let bytes = update.download(|chunk, total| {
                    got += chunk;
                    if let Some(t) = total { let p = (got as f64 / t as f64 * 100.0).round() as u64; if p % 5 == 0 { set(json!({ "percent": p })); } }
                }, || {}).await;
                match bytes {
                    Ok(b) => {
                        *READY.lock().unwrap() = Some((update, b));
                        set(json!({ "status": "ready", "percent": 100, "checkedAt": monitor_core::shared::now_ms() }));
                        if !b_auto() { crate::tick::notify(&format!("update-{version}"), &format!("Claude Monitor {version} pronto"), "Clique em \"Atualizar\" no painel para reiniciar já na versão nova.", 0); }
                    }
                    Err(e) => set(json!({ "status": "error", "error": short(&e.to_string()) })),
                }
            }
            Ok(None) => set(json!({ "status": "none", "checkedAt": monitor_core::shared::now_ms() })),
            Err(e) => set(json!({ "status": "error", "error": short(&e.to_string()), "checkedAt": monitor_core::shared::now_ms() })),
        }
    });
}
fn b_auto() -> bool { b(&lock().cfg, "autoUpdate") }
fn short(s: &str) -> String { s.lines().next().unwrap_or("").chars().take(160).collect() }

/// Instala a versão baixada (o instalador fecha o monitor e abre a versão nova)
pub fn install() {
    let Some((update, bytes)) = READY.lock().unwrap().take() else { return };
    if let Err(e) = update.install(bytes) { set(json!({ "status": "error", "error": short(&e.to_string()) })); return; }
    st::ctx().app.restart();
}

#[tauri::command]
pub async fn update_check() -> serde_json::Value { check(); lock().update.clone() }
#[tauri::command]
pub async fn update_install() -> bool { std::thread::spawn(install); true }
