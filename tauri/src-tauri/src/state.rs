//! Estado do app (o que no main.js eram variáveis globais) e utilitários de configuração.
use monitor_core::shared as S;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use tauri::AppHandle;

pub struct Drag {
    pub ox: f64,
    pub oy: f64,
    pub w: f64,
    pub h: f64,
    pub last: String,
}

pub struct Inner {
    pub cfg: Value,
    pub last_state: Option<Value>,
    // tamanhos medidos pela interface (px CSS)
    pub mini_height: f64,
    pub mini_width_top: f64,
    pub mini_height_top: f64,
    pub side_height: f64,
    pub top_height: f64,
    pub top_width: f64,
    // ocultar automático / deslize
    pub peeking: bool,
    pub sliding: bool,
    pub peek_gen: u64,
    pub slide_seq: u64,
    pub slide_wait: Option<(u64, std::sync::mpsc::Sender<()>)>,
    pub peek_hold_until: u64,
    pub inside_since: u64,
    pub outside_since: u64,
    pub pointer_held: u64,
    pub own_move_until: u64,
    pub drag: Option<Drag>,
    // alertas, som, editor, retomar
    pub seen_pending: HashSet<String>,
    pub alert_cooldown: HashMap<String, u64>,
    pub prev_status: HashMap<String, String>,
    pub status_seeded: bool,
    pub app_by_pid: HashMap<u32, String>,
    pub resume_tries: HashMap<String, (u64, u32, u64)>, // sessão -> (ts do limite, tentativas, próxima)
    pub resuming: bool,
    pub native_hook: Option<PathBuf>,
    pub update: Value,
}

pub struct Ctx {
    pub app: AppHandle,
    pub s: Mutex<Inner>,
    pub tick_tx: Mutex<Option<std::sync::mpsc::Sender<()>>>,
}

static CTX: OnceLock<Arc<Ctx>> = OnceLock::new();
/// Quando a janela perdeu o foco (evento da janela, na thread principal: sem cadeado)
pub static LAST_BLUR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn init(app: AppHandle) -> Arc<Ctx> {
    let cfg = S::load_config();
    let inner = Inner {
        cfg,
        last_state: None,
        mini_height: 300.0,
        mini_width_top: 260.0,
        mini_height_top: 72.0,
        side_height: 0.0,
        top_height: 0.0,
        top_width: 0.0,
        peeking: false,
        sliding: false,
        peek_gen: 0,
        slide_seq: 0,
        slide_wait: None,
        peek_hold_until: 0,
        inside_since: 0,
        outside_since: 0,
        pointer_held: 0,
        own_move_until: 0,
        drag: None,
        seen_pending: HashSet::new(),
        alert_cooldown: HashMap::new(),
        prev_status: HashMap::new(),
        status_seeded: false,
        app_by_pid: HashMap::new(),
        resume_tries: HashMap::new(),
        resuming: false,
        native_hook: None,
        update: serde_json::json!({ "status": "idle", "version": null, "percent": 0, "error": null }),
    };
    let c = Arc::new(Ctx { app, s: Mutex::new(inner), tick_tx: Mutex::new(None) });
    let _ = CTX.set(c.clone());
    c
}

pub fn ctx() -> Arc<Ctx> {
    CTX.get().expect("estado não iniciado").clone()
}

pub fn lock() -> MutexGuard<'static, Inner> {
    CTX.get().expect("estado não iniciado").s.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn now() -> u64 {
    S::now_ms()
}

// ---------- leitura da configuração ----------
pub fn b(cfg: &Value, k: &str) -> bool {
    cfg.get(k).and_then(|v| v.as_bool()).unwrap_or(false)
}
pub fn f(cfg: &Value, k: &str, d: f64) -> f64 {
    cfg.get(k).and_then(|v| v.as_f64()).unwrap_or(d)
}
pub fn st<'a>(cfg: &'a Value, k: &str, d: &'a str) -> &'a str {
    cfg.get(k).and_then(|v| v.as_str()).unwrap_or(d)
}

/// Grava e atualiza a cópia em memória
pub fn save(patch: Value) -> Value {
    let c = S::save_config(patch);
    lock().cfg = c.clone();
    c
}

pub fn reload_cfg() -> Value {
    let c = S::load_config();
    lock().cfg = c.clone();
    c
}
