// Sem console no Windows (app de bandeja)
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    claude_monitor_lib::run()
}
