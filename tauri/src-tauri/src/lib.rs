//! Claude Monitor em Tauri: painel lateral discreto de consumo e sessões do Claude Code.
//! A interface (renderer/) é a mesma do app Electron; este é o "main" em Rust.
mod cmds;
mod editor;
mod hooks;
mod state;
mod tick;
mod tray;
mod updater;
mod win;

use monitor_core::shared as S;
use serde_json::json;
use std::sync::atomic::Ordering;
use tauri::{Manager, WindowEvent};
use tauri_plugin_autostart::ManagerExt;

/// Primeira vez do app (ou vindo da versão Electron): inicia com o Windows e cuida dos hooks
fn first_run() {
    let cfg = state::lock().cfg.clone();
    if cfg!(debug_assertions) { return; }
    // atualização reinstala o app e apaga a chave de inicialização: volta a registrar se era para iniciar
    if state::b(&cfg, "tauriInit") {
        if cfg.get("startup").and_then(|v| v.as_bool()).unwrap_or(true) && !state::ctx().app.autolaunch().is_enabled().unwrap_or(false) {
            cmds::set_startup(true);
        }
        return;
    }
    let from_electron = state::b(&cfg, "packagedInit");
    state::save(json!({ "tauriInit": true, "packagedInit": true }));
    cmds::set_startup(true);
    let exe = state::lock().native_hook.clone();
    if from_electron {
        // quem já usava o monitor (Electron) tinha os hooks: garante em todas as contas, sem perguntar
        for acc in S::account_list(&cfg) {
            if hooks::status_of(&acc.dir, exe.as_deref()) != "ok" { let _ = hooks::install_quiet(&acc.id); }
        }
    } else if hooks::status_of(&S::claude_dir(), exe.as_deref()) != "ok" {
        hooks::install_dialog("main".into(), true);
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") { let _ = w.show(); }
        }))
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, None))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            let handle = app.handle().clone();
            state::init(handle.clone());
            S::ensure_dirs();
            cmds::migrate_rules();
            let exe = hooks::prepare(&handle);
            state::lock().native_hook = exe;
            hooks::migrate();
            hooks::ensure();
            std::thread::spawn(|| { std::thread::sleep(std::time::Duration::from_secs(60)); hooks::cleanup(); });
            tray::create(&handle)?;
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.set_always_on_top(state::b(&state::lock().cfg, "alwaysOnTop"));
                w.on_window_event(|e| match e {
                    WindowEvent::Focused(false) => state::LAST_BLUR.store(S::now_ms(), Ordering::Relaxed),
                    WindowEvent::CloseRequested { api, .. } => { api.prevent_close(); if let Some(w) = win::main_win() { let _ = w.hide(); } }
                    _ => {}
                });
            }
            std::thread::spawn(|| {
                { let mut s = state::lock(); win::apply_window_prefs(&mut s); }
                if let Some(w) = win::main_win() { let _ = w.show(); }
                win::start_hover_loop();
                tick::start();
                updater::init();
                first_run();
            });
            let _ = handle.autolaunch(); // garante o plugin registrado
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            cmds::get_state, cmds::set_pref_cmd, cmds::set_auto_approve, cmds::set_auto_continue,
            cmds::get_settings, cmds::save_settings, cmds::open_settings_cmd,
            cmds::drag_start, cmds::drag_end, cmds::pointer_held, cmds::slide_ack,
            cmds::dismiss_session, cmds::answer, cmds::release, cmds::refresh_usage,
            cmds::open_path, cmds::open_data_dir, cmds::hide,
            cmds::side_height, cmds::top_height, cmds::mini_height,
            editor::focus_session, editor::session_command,
            hooks::hooks_install, hooks::hooks_uninstall, hooks::pick_account_dir,
            updater::update_check, updater::update_install,
        ])
        .build(tauri::generate_context!())
        .expect("erro ao iniciar o Claude Monitor")
        .run(|_app, e| {
            // app de bandeja: fechar janelas não encerra
            if let tauri::RunEvent::ExitRequested { api, code: None, .. } = e { api.prevent_exit(); }
        });
}
