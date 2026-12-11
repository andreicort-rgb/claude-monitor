//! Janela do painel: posição grudada (direita/esquerda/topo/inferior) ou solta, modo mini,
//! tira "escondido na borda", ocultar automático com deslize, arrastar e vários monitores.
//! Port do main.js. Tudo em pixels físicos; tamanhos da interface (px CSS) × escala do monitor.
use crate::state::{self as st, b, f, lock, now, Inner};
use serde_json::{json, Value};
use std::time::Duration;
use tauri::{Emitter, Manager, Monitor, PhysicalPosition, PhysicalSize, WebviewWindow};

pub const WIDTH: f64 = 330.0;
pub const WIDTH_COLLAPSED: f64 = 62.0;
const EDGE_T: f64 = 6.0;
const EDGE_LEN: f64 = 170.0;
const EDGE_LEN_H: f64 = 240.0;
const FREE_HEIGHT: f64 = 0.72;
const TOP_CARD: f64 = 300.0;
const TOP_SIDE: f64 = 294.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct R {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}
impl R {
    fn contains(&self, px: f64, py: f64, m: f64) -> bool {
        px >= self.x - m && px < self.x + self.w + m && py >= self.y - m && py < self.y + self.h + m
    }
}

pub fn main_win() -> Option<WebviewWindow> {
    st::ctx().app.get_webview_window("main")
}

// ---------- preferências derivadas ----------
pub fn edge_on(c: &Value) -> bool { st::st(c, "miniStyle", "mini") == "edge" && b(c, "snapEdges") }
pub fn auto_hide_on(c: &Value) -> bool { b(c, "snapEdges") && (b(c, "autoHide") || st::st(c, "miniStyle", "mini") == "edge") }
pub fn eff_collapsed(s: &Inner) -> bool { if auto_hide_on(&s.cfg) { !s.peeking } else { b(&s.cfg, "collapsed") } }
fn side(c: &Value) -> &str { st::st(c, "side", "right") }
pub fn is_horiz(c: &Value) -> bool { matches!(side(c), "top" | "bottom") }
fn is_bottom(c: &Value) -> bool { side(c) == "bottom" }
fn along(c: &Value) -> f64 { f(c, "edgeAlong", 0.5).clamp(0.0, 1.0) }

// ---------- monitores ----------
pub struct Disp {
    pub name: String,
    pub wa: R,
    pub bounds: R,
    pub sf: f64,
}
fn to_disp(m: &Monitor) -> Disp {
    let wa = m.work_area();
    Disp {
        name: m.name().cloned().unwrap_or_default(),
        wa: R { x: wa.position.x as f64, y: wa.position.y as f64, w: wa.size.width as f64, h: wa.size.height as f64 },
        bounds: R { x: m.position().x as f64, y: m.position().y as f64, w: m.size().width as f64, h: m.size().height as f64 },
        sf: m.scale_factor(),
    }
}
pub fn all_displays() -> Vec<Disp> {
    let app = &st::ctx().app;
    app.available_monitors().unwrap_or_default().iter().map(to_disp).collect()
}
fn primary() -> Option<Disp> {
    st::ctx().app.primary_monitor().ok().flatten().map(|m| to_disp(&m))
}
/// Monitor da janela grudada: o escolhido (cfg.displayId, nome do monitor) ou o principal
pub fn disp(c: &Value) -> Disp {
    let want = c.get("displayId").and_then(|v| v.as_str()).unwrap_or("");
    let all = all_displays();
    if !want.is_empty() {
        if let Some(d) = all.into_iter().find(|d| d.name == want) { return d; }
    }
    primary().unwrap_or(Disp { name: String::new(), wa: R { x: 0.0, y: 0.0, w: 1920.0, h: 1040.0 }, bounds: R { x: 0.0, y: 0.0, w: 1920.0, h: 1080.0 }, sf: 1.0 })
}
fn display_at(x: f64, y: f64) -> Disp {
    let all = all_displays();
    let mut best: Option<(f64, Disp)> = None;
    for d in all {
        let b = d.bounds;
        let dx = (b.x - x).max(0.0).max(x - (b.x + b.w));
        let dy = (b.y - y).max(0.0).max(y - (b.y + b.h));
        let dist = dx * dx + dy * dy;
        if best.as_ref().map_or(true, |(bd, _)| dist < *bd) { best = Some((dist, d)); }
    }
    best.map(|(_, d)| d).unwrap_or_else(|| primary().unwrap())
}

fn clamp_to(wa: R, mut r: R) -> R {
    r.x = r.x.max(wa.x).min(wa.x + wa.w - r.w).round();
    r.y = r.y.max(wa.y).min(wa.y + wa.h - r.h).round();
    r
}

// ---------- tamanhos ----------
fn mini_size(s: &Inner, d: &Disp) -> (f64, f64) {
    let c = &s.cfg;
    let sf = d.sf;
    if edge_on(c) {
        return if is_horiz(c) { (EDGE_LEN_H * sf, EDGE_T * sf) } else { (EDGE_T * sf, EDGE_LEN * sf) };
    }
    if is_horiz(c) {
        return ((s.mini_width_top.max(120.0) * sf).min(d.wa.w), (s.mini_height_top.clamp(40.0, 200.0)) * sf);
    }
    (WIDTH_COLLAPSED * sf, (s.mini_height * sf).min(d.wa.h).max(120.0 * sf))
}
fn full_size(s: &Inner, d: &Disp) -> (f64, f64) {
    let c = &s.cfg;
    let sf = d.sf;
    let wa = d.wa;
    if is_horiz(c) {
        let n = s.last_state.as_ref().and_then(|v| v.get("sessions")).and_then(|v| v.as_array()).map_or(1, |a| a.len().max(1)) as f64;
        let h = if s.top_height > 0.0 { (s.top_height * sf).max(140.0 * sf).min((wa.h * 0.7).round()) } else { (wa.h * 0.5).round().min(390.0 * sf) };
        let w = if s.top_width > 0.0 { s.top_width * sf } else { (TOP_SIDE + 22.0 + n * (TOP_CARD + 8.0)) * sf };
        return ((wa.w - 40.0 * sf).min(w.max(360.0 * sf)), h);
    }
    let max = if b(c, "snapEdges") { wa.h } else { (wa.h * 0.92).round() };
    let h = if s.side_height > 0.0 { (s.side_height * sf).max(200.0 * sf).min(max) } else if b(c, "snapEdges") { wa.h } else { (wa.h * FREE_HEIGHT).round() };
    (WIDTH * sf, h)
}
fn h_y(c: &Value, wa: R, h: f64) -> f64 { if is_bottom(c) { wa.y + wa.h - h } else { wa.y } }

fn snapped_mini(s: &Inner) -> R {
    let d = disp(&s.cfg);
    let wa = d.wa;
    let (w, h) = mini_size(s, &d);
    let c = &s.cfg;
    if is_horiz(c) { return clamp_to(wa, R { x: wa.x + along(c) * wa.w - w / 2.0, y: h_y(c, wa, h), w, h }); }
    let x = if side(c) == "left" { wa.x } else { wa.x + wa.w - w };
    clamp_to(wa, R { x, y: wa.y + along(c) * wa.h - h / 2.0, w, h })
}
fn pos_of(c: &Value, k: &str) -> Option<(f64, f64)> {
    let p = c.get(k)?;
    Some((p.get("x")?.as_f64()?, p.get("y")?.as_f64()?))
}
pub fn mini_bounds(s: &Inner) -> R {
    let c = &s.cfg;
    match pos_of(c, "miniPos") {
        Some((x, y)) if !b(c, "snapEdges") => {
            let d = display_at(x, y);
            let (w, h) = mini_size(s, &d);
            clamp_to(d.wa, R { x, y, w, h })
        }
        _ => snapped_mini(s),
    }
}
pub fn full_bounds(s: &Inner) -> R {
    let c = &s.cfg;
    if b(c, "snapEdges") {
        let d = disp(c);
        let wa = d.wa;
        let (w, h) = full_size(s, &d);
        if is_horiz(c) { return clamp_to(wa, R { x: wa.x + along(c) * wa.w - w / 2.0, y: h_y(c, wa, h), w, h }); }
        // centralizado na altura do mini (ajustado se encostar no topo ou no rodapé da tela):
        // o painel abre "a partir" do mini e o cobre (senão o mouse ficava fora e ele fechava e reabria)
        let m = snapped_mini(s);
        let y = m.y + m.h / 2.0 - h / 2.0;
        let x = if side(c) == "left" { wa.x } else { wa.x + wa.w - w };
        return clamp_to(wa, R { x, y, w, h });
    }
    match pos_of(c, "pos") {
        Some((x, y)) => {
            let d = display_at(x, y);
            let (w, h) = full_size(s, &d);
            clamp_to(d.wa, R { x, y, w, h })
        }
        None => {
            // abre a partir do mini, para o lado de dentro da tela
            let m = mini_bounds(s);
            let d = display_at(m.x + m.w / 2.0, m.y + m.h / 2.0);
            let wa = d.wa;
            let (w, h) = full_size(s, &d);
            if is_horiz(c) {
                let y = if is_bottom(c) { m.y + m.h - h } else { m.y };
                return clamp_to(wa, R { x: m.x + m.w / 2.0 - w / 2.0, y, w, h });
            }
            let right = m.x + m.w / 2.0 > wa.x + wa.w / 2.0;
            clamp_to(wa, R { x: if right { m.x + m.w - w } else { m.x }, y: m.y + m.h / 2.0 - h / 2.0, w, h })
        }
    }
}
pub fn bounds(s: &Inner) -> R { if eff_collapsed(s) { mini_bounds(s) } else { full_bounds(s) } }

pub fn win_rect(w: &WebviewWindow) -> R {
    let p = w.outer_position().unwrap_or_default();
    let z = w.outer_size().unwrap_or_default();
    R { x: p.x as f64, y: p.y as f64, w: z.width as f64, h: z.height as f64 }
}

/// setBounds do próprio monitor não conta como "o usuário arrastou"
pub fn place(s: &mut Inner, r: R) {
    s.own_move_until = now() + 500;
    if let Some(w) = main_win() {
        // o passo intermediário (tamanho novo na posição velha, ou o contrário) cai sempre na fase
        // em que o painel está fora da vista: crescendo, muda o tamanho antes; encolhendo, a posição
        let cur = win_rect(&w);
        let size = PhysicalSize::new(r.w.round() as u32, r.h.round() as u32);
        let pos = PhysicalPosition::new(r.x.round() as i32, r.y.round() as i32);
        if r.w * r.h >= cur.w * cur.h { let _ = w.set_size(size); let _ = w.set_position(pos); }
        else { let _ = w.set_position(pos); let _ = w.set_size(size); }
    }
}

pub fn prefs_payload(s: &Inner) -> Value {
    let c = &s.cfg;
    json!({
        "alwaysOnTop": b(c, "alwaysOnTop"), "side": side(c), "collapsed": eff_collapsed(s),
        "autoHide": b(c, "autoHide") && b(c, "snapEdges"), "snapEdges": b(c, "snapEdges"),
        "theme": c.get("theme"), "cards": c.get("cards"), "miniStyle": c.get("miniStyle"), "edge": edge_on(c),
    })
}
pub fn send_prefs(s: &Inner) {
    let app = &st::ctx().app;
    let _ = app.emit_to("main", "prefs", prefs_payload(s));
    let _ = app.emit_to("settings", "theme", s.cfg.get("theme"));
}

pub fn apply_window_prefs(s: &mut Inner) {
    let r = bounds(s);
    place(s, r);
    if let Some(w) = main_win() { let _ = w.set_always_on_top(b(&s.cfg, "alwaysOnTop")); }
    send_prefs(s);
    if !auto_hide_on(&s.cfg) { s.peeking = false; }
}

// ---------- deslize (ocultar automático) ----------
fn slide_step(phase: &str) {
    let (tx, rx) = std::sync::mpsc::channel();
    let (seq, dir) = {
        let mut s = lock();
        if let Some((_, old)) = s.slide_wait.take() { let _ = old.send(()); }
        s.slide_seq += 1;
        let seq = s.slide_seq;
        s.slide_wait = Some((seq, tx));
        (seq, side(&s.cfg).to_string())
    };
    let _ = st::ctx().app.emit_to("main", "slide", json!({ "seq": seq, "phase": phase, "dir": dir }));
    let _ = rx.recv_timeout(Duration::from_millis(700)); // interface não respondeu: segue assim mesmo
    let mut s = lock();
    if s.slide_wait.as_ref().map_or(false, |(q, _)| *q == seq) { s.slide_wait = None; }
}
pub fn slide_ack(seq: u64) {
    let mut s = lock();
    if s.slide_wait.as_ref().map_or(false, |(q, _)| *q == seq) {
        if let Some((_, tx)) = s.slide_wait.take() { let _ = tx.send(()); }
    }
}

/// Abre/esconde o painel com o deslize (roda numa thread: espera a interface)
pub fn peek(open: bool) {
    let gen = {
        let mut s = lock();
        if s.peeking == open { return; }
        s.peeking = open;
        s.peek_gen += 1;
        s.sliding = true;
        s.peek_gen
    };
    std::thread::spawn(move || {
        let still = || lock().peek_gen == gen;
        if open {
            {
                let s = lock();
                // aberto pelo mouse fica na frente mesmo sem "sempre visível" (volta ao esconder)
                if !b(&s.cfg, "alwaysOnTop") { if let Some(w) = main_win() { let _ = w.set_always_on_top(true); } }
                send_prefs(&s); // painel completo, ainda fora da vista
            }
            slide_step("prep");
            if still() { let mut s = lock(); let r = full_bounds(&s); place(&mut s, r); }
            if still() { slide_step("in"); }
        } else {
            slide_step("out");
            if still() {
                let mut s = lock();
                let r = mini_bounds(&s);
                place(&mut s, r);
                let pend = s.last_state.as_ref().and_then(|v| v.get("pending")).and_then(|v| v.as_array()).map_or(0, |a| a.len());
                if !b(&s.cfg, "alwaysOnTop") && pend == 0 { if let Some(w) = main_win() { let _ = w.set_always_on_top(false); } }
                send_prefs(&s);
            }
            if still() { slide_step("reset"); }
        }
        let mut s = lock();
        if s.peek_gen == gen { s.sliding = false; }
    });
}

// ---------- mouse em cima: abre; fora por um instante: fecha ----------
pub fn start_hover_loop() {
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_millis(40));
        hover_step();
    });
}
fn hover_step() {
    let Some(w) = main_win() else { return };
    let cursor = match st::ctx().app.cursor_position() { Ok(p) => p, Err(_) => return };
    let (px, py) = (cursor.x, cursor.y);
    let open_now;
    let close_now;
    {
        let mut s = lock();
        if !auto_hide_on(&s.cfg) || s.sliding || s.drag.is_some() || !w.is_visible().unwrap_or(false) { s.peeking = s.peeking && auto_hide_on(&s.cfg); return; }
        let r = win_rect(&w);
        let sf = disp(&s.cfg).sf;
        let m = if s.peeking { 18.0 * sf } else { 0.0 };
        let mut inside = r.contains(px, py, m) || (s.peeking && snapped_mini(&s).contains(px, py, 4.0 * sf));
        // tira na borda: vale também o espaço entre ela e a borda da tela (ex.: barra de tarefas)
        if !s.peeking && edge_on(&s.cfg) && !inside {
            let sb = disp(&s.cfg).bounds;
            let c = &s.cfg;
            inside = if is_horiz(c) {
                px >= r.x && px < r.x + r.w && if is_bottom(c) { py >= r.y && py < sb.y + sb.h } else { py < r.y + r.h && py >= sb.y }
            } else {
                py >= r.y && py < r.y + r.h && if side(c) == "left" { px < r.x + r.w && px >= sb.x } else { px >= r.x && px < sb.x + sb.w }
            };
        }
        let t = now();
        if inside { s.outside_since = 0; if s.inside_since == 0 { s.inside_since = t; } s.peek_hold_until = 0; }
        else { s.inside_since = 0; if s.outside_since == 0 { s.outside_since = t; } }
        let delay = if edge_on(&s.cfg) { 120 } else { 60 };
        open_now = !s.peeking && inside && t - s.inside_since >= delay;
        if s.pointer_held > 0 && t - s.pointer_held > 15000 { s.pointer_held = 0; }
        let pend = s.last_state.as_ref().and_then(|v| v.get("pending")).and_then(|v| v.as_array()).map_or(0, |a| a.len());
        let hold = pend > 0 || s.pointer_held > 0 || t < s.peek_hold_until;
        close_now = s.peeking && !inside && !hold && s.outside_since > 0 && t - s.outside_since >= 300;
    }
    if open_now { peek(true); }
    if close_now { peek(false); }
}

// ---------- arrastar ----------
// Grudado: o mini desliza pela borda e pode ir para outro monitor; o painel só troca de monitor.
// Solto: vai para qualquer lugar.
pub fn start_drag(ox: f64, oy: f64) {
    {
        let mut s = lock();
        if s.drag.is_some() { return; }
        let Some(w) = main_win() else { return };
        let r = win_rect(&w);
        let sf = w.scale_factor().unwrap_or(1.0);
        s.drag = Some(crate::state::Drag { ox: (ox * sf).round(), oy: (oy * sf).round(), w: r.w, h: r.h, last: String::new() });
    }
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_millis(12));
        let mut s = lock();
        if s.drag.is_none() { break; }
        if let Some((_, r)) = drag_target(&s) {
            let k = format!("{},{},{},{}", r.x, r.y, r.w, r.h);
            if s.drag.as_ref().map_or(false, |d| d.last != k) {
                if let Some(d) = s.drag.as_mut() { d.last = k; }
                place(&mut s, r);
            }
        }
    });
}
fn drag_target(s: &Inner) -> Option<(Disp, R)> {
    let d = s.drag.as_ref()?;
    let p = st::ctx().app.cursor_position().ok()?;
    let disp_ = display_at(p.x, p.y);
    let wa = disp_.wa;
    let c = &s.cfg;
    if !b(c, "snapEdges") { return Some((disp_, R { x: p.x - d.ox, y: p.y - d.oy, w: d.w, h: d.h })); }
    let collapsed = eff_collapsed(s);
    let (w, h) = if collapsed { mini_size(s, &disp_) } else { full_size(s, &disp_) };
    if is_horiz(c) { let r = clamp_to(wa, R { x: p.x - d.ox, y: h_y(c, wa, h), w, h }); return Some((disp_, r)); }
    let x = if side(c) == "left" { wa.x } else { wa.x + wa.w - w };
    let y = if collapsed { p.y - d.oy } else { wa.y };
    let r = clamp_to(wa, R { x, y, w, h });
    Some((disp_, r))
}
pub fn stop_drag() {
    let mut s = lock();
    let Some((d, r)) = drag_target(&s) else { s.drag = None; return };
    s.drag = None;
    let c = s.cfg.clone();
    if b(&c, "snapEdges") {
        let wa = d.wa;
        let a = if is_horiz(&c) { (r.x + r.w / 2.0 - wa.x) / wa.w } else { (r.y + r.h / 2.0 - wa.y) / wa.h };
        let mut patch = json!({ "displayId": d.name });
        if eff_collapsed(&s) || is_horiz(&c) { patch["edgeAlong"] = json!((a.clamp(0.0, 1.0) * 1000.0).round() / 1000.0); }
        s.cfg = monitor_core::shared::save_config(patch);
        let b2 = bounds(&s);
        place(&mut s, b2);
    } else {
        let k = if eff_collapsed(&s) { "miniPos" } else { "pos" };
        s.cfg = monitor_core::shared::save_config(json!({ k: { "x": r.x, "y": r.y } }));
    }
    drop(s);
    crate::tray::refresh();
    crate::cmds::notify_settings();
}

