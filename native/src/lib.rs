//! Núcleo do Claude Monitor em Rust: caminhos, configuração, contas, hooks e statusline,
//! e o coletor do painel (transcripts, sessões, limites de uso e assuntos).
//! Usado pelo executável dos hooks (claude-monitor-hook) e pelo app (Tauri).
pub mod collector;
pub mod describe;
pub mod hook;
pub mod hooks_installer;
pub mod js;
pub mod shared;
pub mod statusline;
pub mod topics;
pub mod transcript;
