//! Ciclo de atualização: coleta (núcleo Rust) numa thread própria, disparada pelos arquivos
//! (hooks, transcripts) e a cada 2 s; manda o estado para a interface e cuida de alertas,
//! notificações, som de "pronto", retomar e dica da bandeja.
use crate::state::{self as st, b, lock, now};
use crate::win;
use monitor_core::collector::Collector;
use monitor_core::shared as S;
use notify::{RecursiveMode, Watcher};
use serde_json::{json, Value};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tauri::Emitter;
use tauri_plugin_notification::NotificationExt;

static COLLECTOR: OnceLock<Mutex<Collector>> = OnceLock::new();
static WATCHERS: Mutex<Vec<notify::RecommendedWatcher>> = Mutex::new(Vec::new());
const POLL_MS: u64 = 2000;
const MIN_TICK_MS: u64 = 250;

fn collector() -> std::sync::MutexGuard<'static, Collector> {
    COLLECTOR.get_or_init(|| Mutex::new(Collector::new())).lock().unwrap_or_else(|e| e.into_inner())
}

pub fn phase_prompts(session_id: &str) -> Vec<monitor_core::transcript::PhasePrompt> {
    collector().phase_prompts(session_id)
}
pub fn topic_hint_options(prompts: &[monitor_core::transcript::PhasePrompt]) -> Vec<String> {
    monitor_core::collector::topic_hints(prompts, None)["options"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

/// Pede uma coleta já (os pedidos juntam: no máximo uma a cada 250 ms)
pub fn schedule() { schedule_in(60); }
pub fn schedule_in(ms: u64) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(ms));
        if let Some(tx) = st::ctx().tick_tx.lock().unwrap().as_ref() { let _ = tx.send(()); }
    });
}

pub fn refresh_usage() {
    std::thread::spawn(|| {
        let cfg = S::load_config();
        collector().refresh_usage_api(&cfg, true);
        schedule_in(0);
    });
}

pub fn start() {
    let (tx, rx) = channel::<()>();
    *st::ctx().tick_tx.lock().unwrap() = Some(tx.clone());
    restart_watchers();
    let _ = tx.send(()); // primeira coleta já, sem esperar o ciclo
    // garantia: a cada POLL_MS mesmo sem evento
    let t2 = tx.clone();
    std::thread::spawn(move || loop { std::thread::sleep(Duration::from_millis(POLL_MS)); if t2.send(()).is_err() { break; } });
    std::thread::spawn(move || {
        let mut last_beat = 0u64;
        let mut last_tick = 0u64;
        while rx.recv().is_ok() {
            let wait = MIN_TICK_MS.saturating_sub(now().saturating_sub(last_tick));
            if wait > 0 { std::thread::sleep(Duration::from_millis(wait)); }
            while rx.try_recv().is_ok() {} // junta os pedidos acumulados
            last_tick = now();
            if last_tick - last_beat > 3000 {
                S::ensure_dirs();
                let _ = std::fs::write(S::state_dir().join("heartbeat"), last_tick.to_string());
                last_beat = last_tick;
            }
            tick();
        }
    });
}

/// Observa a pasta de estado (hooks) e os transcripts de cada conta
pub fn restart_watchers() {
    let Some(tx) = st::ctx().tick_tx.lock().unwrap().clone() else { return };
    let mut list = Vec::new();
    let mk = |tx: Sender<()>, filter: fn(&str) -> bool| {
        notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(e) = res { if e.paths.iter().any(|p| filter(&p.to_string_lossy())) { let _ = tx.send(()); } }
        })
    };
    // sessions/, pending/, answers/, ratelimits*.json; ignora o que o próprio monitor grava
    if let Ok(mut w) = mk(tx.clone(), |p| { let p = p.to_lowercase(); !(p.contains("heartbeat") || p.contains("usage-cache") || p.ends_with("config.json") || p.ends_with(".tmp") || p.contains("\\bin\\")) }) {
        let _ = std::fs::create_dir_all(S::state_dir());
        if w.watch(&S::state_dir(), RecursiveMode::Recursive).is_ok() { list.push(w); }
    }
    for acc in S::account_list(&S::load_config()) {
        let dir = acc.dir.join("projects");
        if acc.main { let _ = std::fs::create_dir_all(&dir); }
        if !dir.exists() { continue; }
        if let Ok(mut w) = mk(tx.clone(), |p| p.ends_with(".jsonl")) {
            if w.watch(&dir, RecursiveMode::Recursive).is_ok() { list.push(w); }
        }
    }
    *WATCHERS.lock().unwrap() = list;
}

pub fn notify(key: &str, title: &str, body: &str, cooldown_min: u64) {
    let cfg = lock().cfg.clone();
    if !cfg.pointer("/alerts/notify").and_then(|v| v.as_bool()).unwrap_or(true) { return; }
    {
        let mut s = lock();
        let last = s.alert_cooldown.get(key).copied().unwrap_or(0);
        if now().saturating_sub(last) < cooldown_min * 60_000 && last > 0 { return; }
        s.alert_cooldown.insert(key.to_string(), now());
    }
    let _ = st::ctx().app.notification().builder().title(title).body(body).show();
}

fn tick() {
    let cfg = st::reload_cfg();
    let mut state = collector().collect();
    {
        let s = lock();
        state["config"]["collapsed"] = json!(win::eff_collapsed(&s));
        state["config"]["edge"] = json!(win::edge_on(&s.cfg));
        state["update"] = s.update.clone();
    }
    crate::editor::apply_detected(&mut state);
    lock().last_state = Some(state.clone());
    let _ = st::ctx().app.emit_to("main", "state", &state);
    crate::editor::check_auto_continue(&state);
    check_done_sound(&state, &cfg);
    {
        let mut s = lock();
        if win::is_horiz(&s.cfg) && !win::eff_collapsed(&s) && !s.sliding && s.drag.is_none() {
            let r = win::bounds(&s);
            if let Some(w) = win::main_win() { if win::win_rect(&w) != r { win::place(&mut s, r); } }
        }
    }
    check_alerts(&state, &cfg);
    let l = &state["limits"];
    let pct = |w: &Value| w.get("pct").and_then(|v| v.as_f64()).map(|p| format!("{}%", p.round())).unwrap_or_else(|| "—".into());
    let n = state["pending"].as_array().map_or(0, |a| a.len());
    let pend = if n > 0 { format!(" · {n} pendente(s)") } else { String::new() };
    crate::tray::set_tooltip(&format!("Claude Monitor · 5h {} · semana {}{}", pct(&l["fiveHour"]), pct(&l["sevenDay"]), pend));
}

// Som quando uma sessão termina de responder (Trabalhando -> Pronto)
fn check_done_sound(state: &Value, cfg: &Value) {
    let mut play = false;
    {
        let mut s = lock();
        let seeded = s.status_seeded;
        for x in state["sessions"].as_array().into_iter().flatten() {
            let id = x["id"].as_str().unwrap_or("").to_string();
            let stt = x["status"].as_str().unwrap_or("").to_string();
            let prev = s.prev_status.get(&id).cloned().unwrap_or_default();
            if seeded && (prev == "working" || prev == "stalled") && stt == "done" { play = true; }
            s.prev_status.insert(id, stt);
        }
        s.status_seeded = true;
    }
    let snd = st::st(cfg, "soundOnDone", "none");
    if play && snd != "none" {
        let _ = st::ctx().app.emit_to("main", "play-sound", json!({ "name": snd, "volume": cfg.get("soundVolume") }));
    }
}

fn check_alerts(state: &Value, cfg: &Value) {
    let a = &cfg["alerts"];
    let warn = a.get("limitWarnPct").and_then(|v| v.as_f64()).unwrap_or(80.0);
    for (k, w, label) in [("5h", &state["limits"]["fiveHour"], "limite de 5 horas"), ("7d", &state["limits"]["sevenDay"], "limite semanal")] {
        if let Some(p) = w.get("pct").and_then(|v| v.as_f64()) {
            if p >= warn { notify(&format!("lim-{k}"), &format!("Claude: {}% do {label}", p.round()), "Vá com calma: considere sessões menores e /clear entre assuntos.", 60); }
        }
    }
    for s in state["sessions"].as_array().into_iter().flatten() {
        for adv in s["advice"].as_array().into_iter().flatten() {
            if adv["level"] == "crit" {
                notify(&format!("{}-{}", s["id"].as_str().unwrap_or(""), adv["key"].as_str().unwrap_or("")), &format!("Claude · {}", s["title"].as_str().unwrap_or("")), adv["text"].as_str().unwrap_or(""), 10);
            }
        }
    }
    // Pedidos novos: traz o painel para a frente e avisa
    let pending = state["pending"].as_array().cloned().unwrap_or_default();
    for p in &pending {
        let id = p["id"].as_str().unwrap_or("").to_string();
        if !lock().seen_pending.insert(id.clone()) { continue; }
        let (ah, collapsed, top) = { let s = lock(); (win::auto_hide_on(&s.cfg), b(&s.cfg, "collapsed"), b(&s.cfg, "alwaysOnTop")) };
        if ah { win::peek(true); } else if collapsed { let mut m = serde_json::Map::new(); m.insert("collapsed".into(), json!(false)); crate::cmds::set_pref(m); }
        crate::tray::show_inactive();
        if !top { if let Some(w) = win::main_win() { let _ = w.set_always_on_top(true); let _ = w.request_user_attention(Some(tauri::UserAttentionType::Informational)); } }
        let sess = state["sessions"].as_array().and_then(|a| a.iter().find(|x| x["id"] == p["session_id"]));
        let title = sess.and_then(|x| x["title"].as_str()).unwrap_or("Sessão");
        let q = p["kind"] == "question";
        let detail = if q { p.pointer("/questions/0/question").and_then(|v| v.as_str()).unwrap_or("").to_string() } else { p["summary"].as_str().or(p["tool_name"].as_str()).unwrap_or("").to_string() };
        notify(&format!("pend-{id}"), if q { "Claude tem uma pergunta" } else { "Claude pede aprovação" }, &format!("{title}: {detail}"), 0);
    }
    let (top, ah, peeking) = { let s = lock(); (b(&s.cfg, "alwaysOnTop"), win::auto_hide_on(&s.cfg), s.peeking) };
    if pending.is_empty() && !top && !(ah && peeking) {
        if let Some(w) = win::main_win() { if w.is_always_on_top().unwrap_or(false) { let _ = w.set_always_on_top(false); let _ = w.request_user_attention(None); } }
    }
}
