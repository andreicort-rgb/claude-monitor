//! Imprime o JSON do collect() (para comparar com o lib/collector.js).
//! Use com CLAUDE_MONITOR_DIR apontando para uma cópia da pasta de estado.
//!   cargo run --release --example collect_dump
fn main() {
    let mut c = monitor_core::collector::Collector::new();
    let first = c.collect();
    // segunda coleta: já com os transcripts lidos (leitura incremental)
    let second = c.collect();
    if std::env::args().any(|a| a == "--first") {
        println!("{}", first);
    } else {
        println!("{}", second);
    }
}
