//! Hooks do Claude Code: o executável nativo (claude-monitor-hook.exe) vem nos recursos do app
//! e é copiado para ~/.claude-monitor/bin com a versão no nome (um .exe em uso fica travado no
//! Windows, e assim a atualização nunca esbarra nele). Instalar, remover e migrar por conta.
use crate::state::{self as st, lock};
use monitor_core::hooks_installer as H;
use monitor_core::shared as S;
use std::path::{Path, PathBuf};
use tauri::menu::{IsMenuItem, MenuItem, Submenu};
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

fn bin_dir() -> PathBuf { S::state_dir().join("bin") }

pub fn prepare(app: &AppHandle) -> Option<PathBuf> {
    let src = app.path().resource_dir().ok()?.join("native").join("claude-monitor-hook.exe");
    let src = if src.exists() { src } else {
        // desenvolvimento: o executável compilado em native/
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../native/target/release/claude-monitor-hook.exe")
    };
    if !src.exists() { return None; }
    let _ = std::fs::create_dir_all(bin_dir());
    let tag = if cfg!(debug_assertions) { "dev".to_string() } else { app.package_info().version.to_string() };
    let dst = bin_dir().join(format!("claude-monitor-hook-{tag}.exe"));
    let same = dst.exists() && std::fs::read(&dst).ok() == std::fs::read(&src).ok();
    if !same && std::fs::copy(&src, &dst).is_err() && !dst.exists() { return None; } // em uso: fica o que já está lá
    Some(dst)
}

pub fn status_of(dir: &Path, exe: Option<&Path>) -> &'static str {
    let st = match exe { Some(e) => H::status(dir, e), None => H::status(dir, Path::new("::sem-executavel::")) };
    match st { H::Status::Ok => "ok", H::Status::Other => "other", H::Status::None => "none" }
}

/// Ao abrir: hooks que sumiram voltam (a atualização da 3.0.0 rodava o desinstalador antigo, que
/// os apagava), a não ser que você os tenha removido pelo menu dessa conta.
pub fn ensure() {
    let (exe, cfg) = { let s = lock(); (s.native_hook.clone(), s.cfg.clone()) };
    let Some(exe) = exe else { return };
    if cfg!(debug_assertions) || !crate::state::b(&cfg, "tauriInit") { return; } // primeira vez: quem cuida é o first_run
    for acc in S::account_list(&cfg) {
        let off = cfg.get("hooksOff").and_then(|m| m.get(&acc.id)).and_then(|v| v.as_bool()).unwrap_or(false);
        if off || H::status(&acc.dir, &exe) != H::Status::None { continue; }
        match H::install(&acc.dir, &exe, false) {
            Ok(_) => eprintln!("hooks reinstalados (tinham sumido): {}", acc.dir.display()),
            Err(e) => eprintln!("reinstalar hooks {}: {e}", acc.dir.display()),
        }
    }
}

/// App atualizado (ou vindo da versão Electron): hooks deste monitor passam para o executável atual.
/// Só mexe nos que apontam para o hook do monitor (Node da versão Electron ou cópia em ~/.claude-monitor/bin).
pub fn migrate() {
    let (exe, cfg) = { let s = lock(); (s.native_hook.clone(), s.cfg.clone()) };
    let Some(exe) = exe else { return };
    if cfg!(debug_assertions) { return; } // desenvolvimento não mexe nos hooks reais
    let bin = S::norm_path(&bin_dir());
    for acc in S::account_list(&cfg) {
        if H::status(&acc.dir, &exe) != H::Status::Other { continue; }
        let txt = std::fs::read_to_string(H::settings_of(&acc.dir)).unwrap_or_default().to_lowercase().replace("\\\\", "/").replace('\\', "/");
        let ours = txt.contains(&bin) || txt.contains("/resources/app.asar.unpacked/hooks/monitor-hook.js") /* versão Electron */;
        if !ours { continue; }
        match H::install(&acc.dir, &exe, false) {
            Ok(_) => eprintln!("hooks atualizados para o executável nativo: {}", acc.dir.display()),
            Err(e) => eprintln!("migrar hooks {}: {e}", acc.dir.display()),
        }
    }
}

/// Apaga cópias de versões anteriores que nenhuma conta usa mais
pub fn cleanup() {
    let (exe, cfg) = { let s = lock(); (s.native_hook.clone(), s.cfg.clone()) };
    let Some(exe) = exe else { return };
    let mut used = String::new();
    for acc in S::account_list(&cfg) { used += &std::fs::read_to_string(H::settings_of(&acc.dir)).unwrap_or_default().to_lowercase(); }
    if let Ok(rd) = std::fs::read_dir(bin_dir()) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_lowercase();
            if !n.starts_with("claude-monitor-hook-") || !n.ends_with(".exe") || n.ends_with("-dev.exe") { continue; }
            if exe.file_name().map(|f| f.to_string_lossy().to_lowercase()) == Some(n.clone()) || used.contains(&n) { continue; }
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn account(id: &str) -> S::Account {
    let cfg = lock().cfg.clone();
    let list = S::account_list(&cfg);
    list.iter().find(|a| a.id == id).cloned().unwrap_or_else(|| list[0].clone())
}

pub fn install_quiet(id: &str) -> Result<Vec<String>, String> {
    let acc = account(id);
    crate::state::save(serde_json::json!({ "hooksOff": { acc.id.clone(): false } }));
    let exe = lock().native_hook.clone().ok_or("Executável dos hooks não encontrado no app.")?;
    H::install(&acc.dir, &exe, false)
}

/// Instala (perguntando antes, se ask) e mostra o resultado
pub fn install_dialog(id: String, ask: bool) {
    std::thread::spawn(move || {
        let app = st::ctx().app.clone();
        let acc = account(&id);
        if ask {
            let ok = app.dialog()
                .message(format!("Altera o {} (com backup) para o monitor saber o status das sessões, autoaprovar e receber as perguntas. Hooks de outros apps não são mexidos.", H::settings_of(&acc.dir).display()))
                .title(format!("Registrar os hooks do Claude Monitor no Claude Code{}?", if acc.main { String::new() } else { format!(" (conta {})", acc.name) }))
                .buttons(MessageDialogButtons::OkCancelCustom("Instalar".into(), "Agora não".into()))
                .blocking_show();
            if !ok { return; }
        }
        match install_quiet(&id) {
            Ok(log) => { app.dialog().message(log.join("\n")).title("Hooks instalados").kind(MessageDialogKind::Info).blocking_show(); }
            Err(e) => { app.dialog().message(e).title("Não deu para instalar os hooks").kind(MessageDialogKind::Error).blocking_show(); }
        }
        crate::tray::refresh();
        crate::cmds::notify_settings();
    });
}

pub fn uninstall_dialog(id: String) {
    std::thread::spawn(move || {
        let app = st::ctx().app.clone();
        let acc = account(&id);
        let ok = app.dialog()
            .message(format!("Remover os hooks do Claude Monitor do Claude Code{}?", if acc.main { String::new() } else { format!(" (conta {})", acc.name) }))
            .title("Claude Monitor")
            .buttons(MessageDialogButtons::OkCancelCustom("Remover".into(), "Cancelar".into()))
            .blocking_show();
        if !ok { return; }
        let log = H::uninstall(&acc.dir);
        // removidos por você: o app não os reinstala sozinho ao abrir
        crate::state::save(serde_json::json!({ "hooksOff": { acc.id.clone(): true } }));
        app.dialog().message(log.join("\n")).title("Hooks removidos").kind(MessageDialogKind::Info).blocking_show();
        crate::tray::refresh();
        crate::cmds::notify_settings();
    });
}

pub fn menu_items(app: &AppHandle) -> Vec<Box<dyn IsMenuItem<Wry>>> {
    let (cfg, exe) = { let s = lock(); (s.cfg.clone(), s.native_hook.clone()) };
    let list = S::account_list(&cfg);
    let single = list.len() == 1;
    list.iter().map(|acc| {
        let who = if single { String::new() } else { format!(" ({})", acc.name) };
        let it = |id: String, label: String| MenuItem::with_id(app, id, label, true, None::<&str>).unwrap();
        let b: Box<dyn IsMenuItem<Wry>> = match status_of(&acc.dir, exe.as_deref()) {
            "ok" => Box::new(Submenu::with_items(app, format!("Hooks do Claude Code{who}: instalados"), true, &[
                &it(format!("hooks:install:{}", acc.id), "Reinstalar".into()),
                &it(format!("hooks:remove:{}", acc.id), "Remover…".into()),
            ]).unwrap()),
            "other" => Box::new(it(format!("hooks:ask:{}", acc.id), format!("Hooks{who}: apontam para outra pasta, atualizar…"))),
            _ => Box::new(it(format!("hooks:ask:{}", acc.id), format!("Instalar hooks do Claude Code{who}…"))),
        };
        b
    }).collect()
}

/// Comandos dos hooks chamados pela interface
#[tauri::command]
pub async fn hooks_install(account_id: Option<String>) -> &'static str {
    let id = account_id.unwrap_or_else(|| "main".into());
    let r = install_quiet(&id);
    let app = st::ctx().app.clone();
    match r {
        Ok(log) => { let _ = app.dialog().message(log.join("\n")).title("Hooks instalados").kind(MessageDialogKind::Info).show(|_| {}); }
        Err(e) => { let _ = app.dialog().message(e).title("Não deu para instalar os hooks").kind(MessageDialogKind::Error).show(|_| {}); }
    }
    crate::tray::refresh();
    let exe = lock().native_hook.clone();
    status_of(&account(&id).dir, exe.as_deref())
}
#[tauri::command]
pub async fn hooks_uninstall(account_id: Option<String>) -> bool {
    uninstall_dialog(account_id.unwrap_or_else(|| "main".into()));
    true
}
#[tauri::command]
pub async fn pick_account_dir(app: AppHandle) -> Option<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    app.dialog().file().set_title("Pasta de configuração do Claude Code da outra conta (CLAUDE_CONFIG_DIR)")
        .set_directory(S::home_dir())
        .pick_folder(move |p| { let _ = tx.send(p); });
    rx.recv().ok().flatten().and_then(|p| p.into_path().ok()).map(|p| p.to_string_lossy().to_string())
}
