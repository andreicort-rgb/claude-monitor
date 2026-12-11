//! claude-monitor-hook: hooks e statusline do Claude Monitor num executável nativo.
//!   claude-monitor-hook            -> hook (todos os eventos do Claude Code)
//!   claude-monitor-hook statusline -> statusline do terminal
//! Lê o JSON do Claude Code na entrada padrão. Nunca derruba o Claude: erro = sai 0 sem saída.
use monitor_core::{hook, hooks_installer, shared, statusline};

use std::io::Read;
use std::sync::mpsc;
use std::time::Duration;

/// Entrada padrão com limite de 3 s (igual ao hook em Node), para nunca travar o Claude.
fn read_stdin() -> String {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::stdin().read_to_string(&mut s);
        let _ = tx.send(s);
    });
    rx.recv_timeout(Duration::from_secs(3)).unwrap_or_default()
}

/// Diagnóstico opcional: CLAUDE_MONITOR_HOOK_LOG=<arquivo> anota cada chamada (hora, modo, evento).
fn log_call(mode: &str, raw: &str) {
    let Some(file) = std::env::var_os("CLAUDE_MONITOR_HOOK_LOG").filter(|v| !v.is_empty()) else { return };
    let ev = serde_json::from_str::<serde_json::Value>(raw).ok()
        .and_then(|v| v.get("hook_event_name").and_then(|e| e.as_str()).map(String::from))
        .unwrap_or_default();
    let line = format!("{} {} {} pai={}\n", shared::now_ms(), if mode.is_empty() { "hook" } else { mode }, ev, shared::parent_pid());
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) { let _ = f.write_all(line.as_bytes()); }
}

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_default();
    // desinstalador do app: tira os hooks de todas as contas (não lê a entrada padrão)
    if mode == "uninstall-hooks" {
        for l in hooks_installer::uninstall_all() { println!("{l}"); }
        std::process::exit(0);
    }
    let raw = read_stdin();
    log_call(&mode, &raw);
    let r = std::panic::catch_unwind(|| {
        if mode == "statusline" {
            use std::io::Write;
            let line = statusline::run(&raw);
            let _ = std::io::stdout().write_all(line.as_bytes());
        } else {
            hook::run(&raw);
        }
    });
    let _ = r;
    std::process::exit(0);
}
