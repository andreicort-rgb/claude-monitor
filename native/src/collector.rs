//! Junta tudo o que o monitor mostra: limites (5h/semana), sessões abertas,
//! pedidos pendentes e alertas (igual a lib/collector.js).
//! Bloqueante (lê disco e consulta a API de uso): o app chama `collect()` numa thread.
use crate::js::{self, jnum, jnum_opt, truthy, truthy_opt};
use crate::shared::{self, Account};
use crate::transcript::{LimitHit, PhasePrompt, Stats, TranscriptTracker};
use indexmap::IndexMap;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const FIVE_H: f64 = 5.0 * 3600e3;
const SEVEN_D: f64 = 7.0 * 86400e3;

fn now() -> f64 {
    shared::now_ms() as f64
}

fn usage_cache_file() -> PathBuf {
    shared::state_dir().join("usage-cache.json")
}

/// Visão do tracker só com os transcripts de uma conta (o `T` do JS).
pub trait UsageView {
    fn weighted_since(&self, since: f64) -> f64;
    fn limit_hits(&self, since: f64) -> Vec<LimitHit>;
}

struct AccView<'a> {
    tracker: &'a TranscriptTracker,
    prefix: Option<&'a str>,
}

impl UsageView for AccView<'_> {
    fn weighted_since(&self, since: f64) -> f64 {
        self.tracker.weighted_since(since, self.prefix)
    }
    fn limit_hits(&self, since: f64) -> Vec<LimitHit> {
        self.tracker.limit_hits(since, self.prefix)
    }
}

// ---------- janelas de uso ----------
/// Janela de uso normalizada: { pct, resetsAt } (+ estimated quando é estimativa).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Win {
    pub pct: f64,
    pub resets_at: Option<f64>,
    pub estimated: bool,
}

impl Win {
    pub fn to_value(&self) -> Value {
        let mut o = json!({ "pct": jnum(self.pct), "resetsAt": jnum_opt(self.resets_at) });
        if self.estimated { o["estimated"] = Value::Bool(true); }
        o
    }
    /// Janela já normalizada guardada no cache ({ pct, resetsAt }).
    pub fn from_cache(v: Option<&Value>) -> Option<Win> {
        let v = v.filter(|v| truthy(v))?;
        let pct = match v.get("pct") { None => f64::NAN, Some(p) => js::number(p) };
        let resets_at = v.get("resetsAt").filter(|r| truthy(r)).map(js::number);
        Some(Win { pct, resets_at, estimated: truthy_opt(v.get("estimated")) })
    }
}

fn win_value(w: Option<Win>) -> Value {
    w.map(|w| w.to_value()).unwrap_or(Value::Null)
}

fn to_ms(v: Option<&Value>) -> Option<f64> {
    match v? {
        Value::Null => None,
        Value::Number(n) => {
            let x = n.as_f64()?;
            Some(if x < 1e12 { x * 1000.0 } else { x })
        }
        Value::String(s) => js::parse_date(s),
        _ => None,
    }
}

/// `a ?? b` do JS
fn nullish<'a>(a: Option<&'a Value>, b: Option<&'a Value>) -> Option<&'a Value> {
    match a {
        None | Some(Value::Null) => b,
        x => x,
    }
}

pub fn norm_window(w: Option<&Value>) -> Option<Win> {
    let w = w.filter(|w| truthy(w))?;
    let p = nullish(nullish(w.get("pct"), w.get("used_percentage")), w.get("utilization"));
    let pct = p.map(js::number).unwrap_or(0.0);
    let resets = to_ms(nullish(w.get("resets_at"), w.get("resetsAt")));
    Some(Win { pct: js::max(0.0, js::min(100.0, pct)), resets_at: resets, estimated: false })
}

fn opt_truthy(x: Option<f64>) -> Option<f64> {
    x.filter(|v| *v != 0.0 && !v.is_nan())
}

/// Se a janela já resetou depois da leitura, o uso voltou a zero.
pub fn age_window(w: Option<Win>, now: f64) -> Option<Win> {
    let w = w?;
    if let Some(r) = opt_truthy(w.resets_at) {
        if r < now { return Some(Win { pct: 0.0, resets_at: None, estimated: false }); }
    }
    Some(w)
}

pub fn fmt_min(ms: f64) -> String {
    format!("{} min", js::max(1.0, js::round(ms / 60000.0)))
}

/// Quanto cada token "pesado" move o %: entre duas leituras da mesma janela, ou,
/// na falta, o % atual sobre o que foi gasto desde o início da janela de 5 h.
pub fn calibrate(t: &dyn UsageView, old_rate: Option<f64>, prev_at: Option<f64>, prev_w: Option<Win>, cur_w: Option<Win>, window_ms: f64) -> Option<f64> {
    let old_rate = opt_truthy(old_rate);
    let mut r = None;
    if let (Some(pa), Some(pw), Some(cw)) = (opt_truthy(prev_at), prev_w, cur_w) {
        if (pw.resets_at.unwrap_or(0.0) - cw.resets_at.unwrap_or(0.0)).abs() < 5.0 * 60e3 {
            let d = cw.pct - pw.pct;
            let w = t.weighted_since(pa);
            if d >= 1.0 && w > 30000.0 { r = Some(d / w); }
        }
    }
    if r.is_none() && window_ms == FIVE_H {
        if let Some(cw) = cur_w {
            if let Some(ra) = opt_truthy(cw.resets_at) {
                if cw.pct >= 3.0 {
                    let w = t.weighted_since(ra - window_ms);
                    if w > 100000.0 { r = Some(cw.pct / w); }
                }
            }
        }
    }
    match (r, old_rate) {
        (None, o) => o,
        (Some(r), Some(o)) => Some(o * 0.6 + r * 0.4),
        (Some(r), None) => Some(r),
    }
}

/// Quanto a semana sobe para cada ponto da janela de 5 h (aprendido entre leituras)
pub fn ratio(old: Option<f64>, p5: Option<Win>, c5: Option<Win>, p7: Option<Win>, c7: Option<Win>) -> Option<f64> {
    let old = opt_truthy(old);
    let (Some(p5), Some(c5), Some(p7), Some(c7)) = (p5, c5, p7, c7) else { return old };
    if (p5.resets_at.unwrap_or(0.0) - c5.resets_at.unwrap_or(0.0)).abs() > 5.0 * 60e3 { return old; }
    let d5 = c5.pct - p5.pct;
    let d7 = c7.pct - p7.pct;
    if d5 < 2.0 || d7 < 0.5 { return old; }
    let k = d7 / d5;
    Some(match old { Some(o) => o * 0.6 + k * 0.4, None => k })
}

/// Sem leitura nova (API em pausa): parte da última leitura e soma o gasto dos
/// transcripts desde então. Se o Claude Code registrou "limite atingido", é 100%.
pub fn estimate_window(t: &dyn UsageView, base: Option<Win>, base_at: f64, rate: Option<f64>, kind: &str, window_ms: f64, now: f64) -> Option<Win> {
    let base = base?;
    let hit = t.limit_hits(base_at).into_iter()
        .filter(|h| h.kind.as_deref() == Some(kind) && opt_truthy(h.resets_at).map(|r| r > now).unwrap_or(true))
        .last();
    if let Some(h) = hit {
        return Some(Win { pct: 100.0, resets_at: opt_truthy(h.resets_at).or(base.resets_at), estimated: true });
    }
    let mut rate = opt_truthy(rate);
    if rate.is_none() && window_ms == FIVE_H && base.pct >= 3.0 {
        if let Some(ra) = opt_truthy(base.resets_at) {
            // sem calibração guardada: % da leitura sobre o que foi gasto na janela até ela
            let w0 = t.weighted_since(ra - window_ms) - t.weighted_since(base_at);
            if w0 > 100000.0 { rate = Some(base.pct / w0); }
        }
    }
    let Some(rate) = rate else { return age_window(Some(base), now) };
    if let Some(ra) = opt_truthy(base.resets_at) {
        if ra < now {
            // a janela virou depois da leitura: conta só o que veio depois do reset
            let pct = rate * t.weighted_since(ra);
            return Some(Win { pct: js::min(100.0, pct), resets_at: if window_ms != 0.0 { Some(ra + window_ms) } else { None }, estimated: true });
        }
    }
    let pct = base.pct + rate * t.weighted_since(base_at);
    Some(Win { pct: js::min(100.0, pct), resets_at: base.resets_at, estimated: true })
}

fn cache_num(c: &Value, k: &str) -> Option<f64> {
    js::num_opt(c.get(k))
}

/// Taxa da semana a partir da de 5 h: proporção aprendida ou, na falta, 1 ponto da
/// semana a cada ~9 da janela de 5 h (ordem de grandeza dos planos Max).
fn weekly_from_five(t: &dyn UsageView, c: &Value, at: f64) -> Option<f64> {
    let mut r5 = opt_truthy(cache_num(c, "rate5"));
    if r5.is_none() {
        if let Some(f) = Win::from_cache(c.get("five_hour")) {
            if let Some(ra) = opt_truthy(f.resets_at) {
                if f.pct >= 3.0 {
                    let w0 = t.weighted_since(ra - FIVE_H) - t.weighted_since(at);
                    if w0 > 100000.0 { r5 = Some(f.pct / w0); }
                }
            }
        }
    }
    r5.map(|r| r * opt_truthy(cache_num(c, "k7")).unwrap_or(0.11))
}

/// Espera depois de um 429: Retry-After (segundos) ou 2, 4, 8... até 30 min.
pub fn backoff_wait_ms(failures: f64, retry_after: Option<&str>) -> f64 {
    let ra = retry_after.map(|s| js::number(&Value::from(s))).unwrap_or(0.0);
    if ra > 0.0 { ra * 1000.0 } else { js::min(30.0, 2.0 * 2f64.powf(failures - 1.0)) * 60000.0 }
}

/// Cache depois de um 429 (mantém o resto do cache anterior).
pub fn apply_429(prev: Option<&Value>, retry_after: Option<&str>, now: f64) -> Value {
    let mut c = spread(prev);
    let failures = js::num_or(prev.and_then(|p| p.get("failures")), 0.0) + 1.0;
    let wait = backoff_wait_ms(failures, retry_after);
    c.insert("failures".into(), jnum(failures));
    c.insert("backoffUntil".into(), jnum(now + wait));
    c.insert("error".into(), Value::from(format!("API de uso pediu pausa (429): tento de novo em {}", fmt_min(wait))));
    Value::Object(c)
}

/// Cache depois de uma resposta boa da API de uso.
pub fn apply_usage(t: &dyn UsageView, prev: Option<&Value>, j: &Value, now: f64) -> Value {
    let five = norm_window(j.get("five_hour"));
    let seven = norm_window(j.get("seven_day"));
    let empty = Value::Object(Map::new());
    let prev = prev.filter(|p| truthy(p)).unwrap_or(&empty);
    let p5 = Win::from_cache(prev.get("five_hour"));
    let p7 = Win::from_cache(prev.get("seven_day"));
    let p_at = cache_num(prev, "updated");
    json!({
        "source": "api", "updated": jnum(now),
        "five_hour": win_value(five), "seven_day": win_value(seven),
        "seven_day_opus": win_value(norm_window(j.get("seven_day_opus"))), "error": null, "failures": 0, "backoffUntil": null,
        "rate5": jnum_opt(calibrate(t, cache_num(prev, "rate5"), p_at, p5, five, FIVE_H)),
        "rate7": jnum_opt(calibrate(t, cache_num(prev, "rate7"), p_at, p7, seven, 0.0)),
        "k7": jnum_opt(ratio(cache_num(prev, "k7"), p5, five, p7, seven)),
    })
}

fn spread(prev: Option<&Value>) -> Map<String, Value> {
    match prev {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    }
}

fn with_error(prev: Option<&Value>, err: String) -> Value {
    let mut c = spread(prev);
    c.insert("error".into(), Value::from(err));
    Value::Object(c)
}

enum Fetch {
    TooMany(Option<String>),
    Ok(Value),
    Err(String),
}

fn fetch_usage(token: &str) -> Fetch {
    let tls = match native_tls::TlsConnector::new() {
        Ok(t) => t,
        Err(e) => return Fetch::Err(e.to_string()),
    };
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).tls_connector(std::sync::Arc::new(tls)).build();
    let res = agent
        .get("https://api.anthropic.com/api/oauth/usage")
        .set("Authorization", &format!("Bearer {token}"))
        .set("anthropic-beta", "oauth-2025-04-20")
        .set("User-Agent", "claude-monitor")
        .call();
    match res {
        Ok(r) => match r.into_string() {
            Ok(body) => match serde_json::from_str::<Value>(&body) {
                Ok(v) => Fetch::Ok(v),
                Err(e) => Fetch::Err(e.to_string()),
            },
            Err(e) => Fetch::Err(e.to_string()),
        },
        Err(ureq::Error::Status(429, r)) => Fetch::TooMany(r.header("retry-after").map(String::from)),
        Err(ureq::Error::Status(code, _)) => Fetch::Err(format!("HTTP {code}")),
        Err(ureq::Error::Transport(t)) => {
            // mesmas mensagens do fetch do Node
            let timeout = t.kind() == ureq::ErrorKind::Io && t.to_string().to_lowercase().contains("timed out");
            Fetch::Err(if timeout { "This operation was aborted".into() } else { "fetch failed".into() })
        }
    }
}

// ---------- processos e arquivos ----------
#[cfg(windows)]
pub fn pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    const STILL_ACTIVE: u32 = 259;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            // sem permissão para abrir = existe (o EPERM do process.kill(pid, 0))
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        !ok || code == STILL_ACTIVE
    }
}

#[cfg(not(windows))]
pub fn pid_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

fn pid_of(v: Option<&Value>) -> Option<u32> {
    v.filter(|v| truthy(v)).map(js::number).filter(|x| x.is_finite() && *x > 0.0).map(|x| x as u32)
}

fn list_dir(dir: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(dir) else { return vec![] };
    rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| f.ends_with(".json")).collect()
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Pedidos pendentes (perguntas/aprovações); apaga os vencidos e os de processo morto.
pub fn get_pending() -> Vec<Value> {
    let dir = shared::pending_dir();
    let mut out: Vec<Value> = Vec::new();
    for f in list_dir(&dir) {
        let file = dir.join(&f);
        let Some(p) = shared::read_json(&file).filter(|p| truthy(p)) else { continue };
        let created = p.get("created").map(js::number).unwrap_or(f64::NAN);
        let expired = now() - created > js::num_or(p.get("timeoutSec"), 600.0) * 1000.0 + 5000.0;
        let dead = pid_of(p.get("pid")).map(|pid| !pid_alive(pid)).unwrap_or(false);
        if expired || dead {
            let _ = fs::remove_file(&file);
            continue;
        }
        out.push(p);
    }
    let created = |p: &Value| p.get("created").map(js::number).unwrap_or(f64::NAN);
    out.sort_by(|a, b| (created(a) - created(b)).partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal));
    out
}

fn mtime_ms(p: &Path) -> Option<f64> {
    fs::metadata(p).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_nanos() as f64 / 1e6)
}

/// Transcripts tocados recentemente (cobre sessões sem hook instalado)
fn recent_transcripts(max_age_ms: f64, accounts: &[Account]) -> IndexMap<String, String> {
    let mut found = IndexMap::new();
    for acc in accounts {
        scan_projects(&acc.dir.join("projects"), max_age_ms, &mut found);
    }
    found
}

fn scan_projects(root: &Path, max_age_ms: f64, found: &mut IndexMap<String, String>) {
    let Ok(dirs) = fs::read_dir(root) else { return };
    let now = now();
    for d in dirs.filter_map(|e| e.ok()) {
        let full = root.join(d.file_name());
        let Ok(files) = fs::read_dir(&full) else { continue };
        for f in files.filter_map(|e| e.ok()) {
            let name = f.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_suffix(".jsonl") else { continue };
            let fp = full.join(&name);
            if let Some(m) = mtime_ms(&fp) {
                if now - m < max_age_ms { found.insert(id.to_string(), path_str(&fp)); }
            }
        }
    }
}

// ---------- status das sessões ----------
const WEEKDAYS: [&str; 7] = ["dom.", "seg.", "ter.", "qua.", "qui.", "sex.", "sáb."];

/// "21:10" se for hoje, senão "qua., 21:10" (toLocale*String('pt-BR') do JS).
fn fmt_reset(when: f64, now: f64) -> String {
    let (y, m, d, wd, h, mi) = js::local_parts(when);
    let (ny, nm, nd, ..) = js::local_parts(now);
    if (y, m, d) == (ny, nm, nd) {
        format!("{h:02}:{mi:02}")
    } else {
        format!("{}, {h:02}:{mi:02}", WEEKDAYS[wd as usize % 7])
    }
}

/// Status e atividade: vale o sinal mais recente entre o hook e o transcript.
/// O transcript é gravado em tempo real pelo Claude (ferramenta, resultado, fim da resposta),
/// então corrige hooks atrasados ou que não dispararam (ex.: app desktop).
fn derive_state(hook: Option<&Value>, tr: Option<&Stats>, pend: &[&Value], now: f64) -> (String, String) {
    if let Some(p) = pend.first() {
        let act = if p.get("kind").and_then(|k| k.as_str()) == Some("question") {
            "Pergunta esperando sua resposta".to_string()
        } else {
            format!("Aprovação: {}", js::template(p.get("summary")))
        };
        return ("needs_input".into(), act);
    }
    let hs = |k: &str| hook.and_then(|h| h.get(k)).filter(|v| truthy(v)).map(|v| js::to_str(Some(v)));
    let mut status = hs("status");
    let mut activity = hs("activity");
    let hook_at = js::num_or(hook.and_then(|h| h.get("updated")), 0.0);
    let ev = tr.and_then(|t| t.ev.as_ref());
    let hook_final = matches!(status.as_deref(), Some("ended") | Some("error"));
    // o hook marcou "precisa de você" depois do último evento do transcript: mantém
    let hook_waiting = status.as_deref() == Some("needs_input") && hook_at >= ev.map(|e| e.ts0()).unwrap_or(0.0);
    if let Some(ev) = ev {
        if ev.ts0() > hook_at + 300.0 && !hook_waiting && !(hook_final && hook_at >= ev.ts0()) {
            let open = tr.and_then(|t| t.open_tool.as_ref());
            let set = |s: &str, a: String| (Some(s.to_string()), Some(a));
            let r = match ev.kind {
                "tool" => {
                    if ev.name.as_ref().and_then(|n| n.as_str()) == Some("AskUserQuestion") {
                        Some(set("needs_input", "Pergunta esperando sua resposta".into()))
                    } else {
                        Some(set("working", ev.desc.clone().unwrap_or_default()))
                    }
                }
                "result" => Some(set("working", open.map(|o| o.desc.clone()).unwrap_or_else(|| "Pensando no próximo passo…".into()))),
                "thinking" => Some(set("working", open.map(|o| o.desc.clone()).unwrap_or_else(|| "Pensando…".into()))),
                "prompt" => Some(set("working", "Processando seu pedido…".into())),
                "end" => Some(set("done", "Pronto: esperando seu próximo pedido".into())),
                "interrupted" => Some(set("done", "Interrompido por você".into())),
                "error" => Some(set("error", "A resposta parou com erro".into())),
                _ => None,
            };
            if let Some((s, a)) = r {
                status = s;
                activity = a;
            }
        }
    }
    // Parou por falta de limite: vale até um prompt novo (o Stop do hook vem depois e não apaga)
    if let Some(lh) = tr.and_then(|t| t.limit_hit.as_ref()) {
        let kind = match lh.kind.as_deref() { Some("seven_day") => "semanal", Some("five_hour") => "de 5 horas", _ => "de uso" };
        let fmt = opt_truthy(lh.resets_at).map(|w| fmt_reset(w, now));
        let tail = fmt.map(|f| format!(" · volta às {f}")).unwrap_or_default();
        return ("limited".into(), format!("Limite {kind} atingido{tail}"));
    }
    // Resposta terminou no transcript e o hook seguinte não indica trabalho novo
    // (ex.: SubagentStop de agente interno logo depois do Stop): vale o fim da resposta.
    let last_event = hook.and_then(|h| h.get("lastEvent")).and_then(|v| v.as_str()).unwrap_or("");
    if status.as_deref() == Some("working") {
        if let Some(ev) = ev {
            if (ev.kind == "end" || ev.kind == "interrupted")
                && ["SubagentStop", "Notification", "Stop"].contains(&last_event)
                && tr.map(|t| t.open_tool.is_none()).unwrap_or(true)
            {
                status = Some("done".into());
                activity = Some(if ev.kind == "end" { "Pronto: esperando seu próximo pedido" } else { "Interrompido por você" }.into());
            }
        }
    }
    let mut status = status.unwrap_or_else(|| match tr {
        Some(t) if t.last_type == Some("assistant") => "done".into(),
        _ => "idle".into(),
    });
    let last_act = js::max(js::max(hook_at, ev.map(|e| e.ts.unwrap_or(0.0)).filter(|x| *x != 0.0).unwrap_or(0.0)), tr.map(|t| t.mtime).filter(|x| *x != 0.0).unwrap_or(0.0));
    if status == "working" && now - last_act > 15.0 * 60000.0 { status = "stalled".into(); }
    // resposta encerrada, mas com comando ou subagente rodando em segundo plano: continua trabalhando
    let bg = tr.map(|t| t.background).unwrap_or(0);
    if bg > 0 && (status == "done" || status == "stalled") {
        let n = if bg == 1 { "1 tarefa".to_string() } else { format!("{bg} tarefas") };
        return ("working".into(), format!("Em segundo plano: {n} rodando"));
    }
    let activity = activity.unwrap_or_else(|| if status == "done" { "Pronto: esperando seu próximo pedido".into() } else { "—".into() });
    (status, activity)
}

// ---------- dicas e alertas ----------
/// Assuntos pelos prompts, sem IA: reserva para quando o claude -p não responder
pub fn short_topic(text: &str, max: usize) -> String {
    let t = js::squash_ws(text);
    let mut u: Vec<u16> = t.encode_utf16().collect();
    // t.search(/[.?!;\n](\s|$)/)
    let chars: Vec<(usize, char)> = t.char_indices().collect();
    let mut cut: Option<usize> = None;
    for (k, (bi, c)) in chars.iter().enumerate() {
        if matches!(c, '.' | '?' | '!' | ';' | '\n') {
            let next = chars.get(k + 1).map(|x| x.1);
            if next.map(js::is_js_space).unwrap_or(true) { cut = Some(js::idx16(&t, *bi)); break; }
        }
    }
    if let Some(c) = cut { if c > 15 { u.truncate(c); } }
    if u.len() > max {
        u.truncate(max);
        let s = String::from_utf16_lossy(&u);
        // .replace(/\s+\S*$/, '')
        let cs: Vec<(usize, char)> = s.char_indices().collect();
        let s = match cs.iter().rposition(|(_, c)| js::is_js_space(*c)) {
            Some(mut k) => {
                while k > 0 && js::is_js_space(cs[k - 1].1) { k -= 1; }
                s[..cs[k].0].to_string()
            }
            None => s,
        };
        return s + "…";
    }
    String::from_utf16_lossy(&u)
}

/// Sugestões de assunto para o /compact a partir dos prompts da fase.
pub fn topic_hints(prompts: &[PhasePrompt], title: Option<&str>) -> Value {
    let mut seen = HashSet::new();
    let mut opts: Vec<String> = Vec::new();
    let mut add = |t: &str, opts: &mut Vec<String>| {
        let s = short_topic(t, 70);
        let k = s.to_lowercase();
        if js::len16(&s) >= 3 && seen.insert(k) { opts.push(s); }
    };
    if let Some(p) = prompts.first() { add(&p.text, &mut opts); }
    let mut i = prompts.len().saturating_sub(1);
    while i > 0 && opts.len() < 5 {
        add(&prompts[i].text, &mut opts);
        i -= 1;
    }
    if let Some(t) = title.filter(|t| !t.is_empty()) {
        if opts.len() < 6 { add(t, &mut opts); }
    }
    json!({ "suggestion": opts.first().cloned().unwrap_or_default(), "options": opts, "prompts": prompts.len() })
}

/// `toFixed(1)` do JS (empate exato sobe, ao contrário do format! do Rust).
fn to_fixed1(x: f64) -> String {
    // expansão decimal exata: empate só se depois do 1º decimal vier "5000..."
    let exact = format!("{x:.120}");
    if let Some(dot) = exact.find('.') {
        let rest = &exact[dot + 2..];
        if rest.starts_with('5') && rest[1..].bytes().all(|c| c == b'0') {
            return format!("{:.1}", (x * 10.0).ceil() / 10.0);
        }
    }
    format!("{x:.1}")
}

pub fn fmt_k(n: f64) -> String {
    if n >= 1e6 { return to_fixed1(n / 1e6).replace('.', ",") + "M"; }
    if n >= 1e3 { return format!("{}k", js::round(n / 1e3)); }
    match jnum(n) { Value::Null => "NaN".into(), v => v.to_string() }
}

fn cfg_num(cfg: &Value, path: &[&str]) -> f64 {
    let mut v = cfg;
    for k in path {
        match v.get(*k) { Some(x) => v = x, None => return f64::NAN }
    }
    js::number(v)
}

fn advice_for(s: &Value, cfg: &Value) -> Value {
    let pct = s["context"]["pct"].as_f64().unwrap_or(f64::NAN);
    let burn = s["burnPerMin"].as_f64().unwrap_or(0.0);
    let mut out = Vec::new();
    if pct >= cfg_num(cfg, &["alerts", "contextCritPct"]) {
        out.push(json!({ "level": "crit", "key": "ctx", "text": format!("Contexto em {}%: cada mensagem reenvia tudo isso. Feche a fase com /compact <assunto> ou abra uma sessão nova (/clear).", js::round(pct)) }));
    } else if pct >= cfg_num(cfg, &["alerts", "contextWarnPct"]) {
        out.push(json!({ "level": "warn", "key": "ctx", "text": format!("Contexto em {}%: se mudou de assunto, um /clear economiza tokens.", js::round(pct)) }));
    }
    if burn >= cfg_num(cfg, &["alerts", "burnTokensPerMin"]) {
        out.push(json!({ "level": "crit", "key": "burn", "text": format!("Consumo alto: {} tokens/min nos últimos 5 min. Avalie um /clear ou dividir a tarefa.", fmt_k(burn)) }));
    }
    // Opus com effort alto gasta bem mais tokens por resposta
    let model = s["model"].as_str().unwrap_or("").to_lowercase();
    let status = s["status"].as_str().unwrap_or("");
    if model.contains("opus") && status != "done" && status != "idle" {
        match s["effort"].as_str() {
            Some(e @ ("xhigh" | "max")) => out.push(json!({ "level": "crit", "key": "effort", "text": format!("Opus em effort {}: cada resposta pensa muito e consome muito. Se a tarefa não é difícil, baixe o effort (medium).", e.to_uppercase()) })),
            Some("high") => out.push(json!({ "level": "warn", "key": "effort", "text": "Opus em effort HIGH: confira se a tarefa precisa disso." })),
            _ => {}
        }
    }
    let comp = s["compactions"].as_f64().unwrap_or(0.0);
    if comp >= 2.0 {
        out.push(json!({ "level": "warn", "key": "compact", "text": format!("Já compactou {}x: sessão longa demais, vale começar outra.", jnum(comp)) }));
    }
    Value::Array(out)
}

// ---------- coletor ----------
/// Estado entre coletas: leitura incremental dos transcripts e cache da API de uso por conta.
pub struct Collector {
    pub tracker: TranscriptTracker,
    /// { <chave da conta>: { updated, five_hour, seven_day, error, backoffUntil, failures, ... } }
    api_caches: Map<String, Value>,
    api_last_try: HashMap<String, f64>,
    transcript_by_id: HashMap<String, String>,
}

impl Default for Collector {
    fn default() -> Self {
        Self::new()
    }
}

impl Collector {
    /// Último resultado bom e o "espere até" ficam em disco: reabrir o monitor não perde
    /// o valor nem volta a martelar a API quando ela está limitando (HTTP 429).
    pub fn new() -> Self {
        let main_key = shared::account_key(&shared::claude_dir());
        let api_caches = match shared::read_json(&usage_cache_file()) {
            Some(raw) if raw.get("v").and_then(|v| v.as_f64()) == Some(2.0) => match raw.get("accounts") {
                Some(Value::Object(m)) => m.clone(),
                _ => Map::new(),
            },
            // formato antigo: era só a conta principal
            Some(raw) if truthy(&raw) => {
                let mut m = Map::new();
                m.insert(main_key, raw);
                m
            }
            _ => Map::new(),
        };
        Collector { tracker: TranscriptTracker::new(), api_caches, api_last_try: HashMap::new(), transcript_by_id: HashMap::new() }
    }

    fn save_api_cache(&self) {
        shared::ensure_dirs();
        shared::write_json(&usage_cache_file(), &json!({ "v": 2, "accounts": self.api_caches }));
    }

    /// Uso do plano pelo mesmo endpoint que o /usage do Claude Code consulta,
    /// com o token local de cada conta. Não renova token: se expirou, espera o Claude Code renovar.
    /// As contas são consultadas em paralelo (timeout de 10 s cada).
    pub fn refresh_usage_api(&mut self, cfg: &Value, force: bool) {
        if !truthy_opt(cfg.get("usageApi")) { return; }
        let interval = cfg_num(cfg, &["usageApiIntervalSec"]) * 1000.0;
        let mut jobs: Vec<(Account, String)> = Vec::new();
        for acc in shared::account_list(cfg) {
            let key = acc.key.clone();
            let now = now();
            let cache = self.api_caches.get(&key).cloned();
            let backoff = cache.as_ref().and_then(|c| c.get("backoffUntil")).filter(|v| truthy(v)).map(js::number);
            if let Some(b) = backoff { if now < b { continue; } } // nem o "atualizar" fura a espera
            if !force && now - self.api_last_try.get(&key).copied().unwrap_or(0.0) < interval { continue; }
            self.api_last_try.insert(key.clone(), now);
            let cred = shared::read_json(&acc.dir.join(".credentials.json")).and_then(|c| c.get("claudeAiOauth").cloned());
            let token = cred.as_ref().and_then(|c| c.get("accessToken")).filter(|v| truthy(v)).map(|v| js::to_str(Some(v)));
            let Some(token) = token else {
                let msg = if acc.main { "Sem login do Claude Code CLI neste usuário".to_string() } else { format!("Sem login do Claude Code em {}", acc.dir.display()) };
                self.api_caches.insert(key, with_error(cache.as_ref(), msg));
                continue;
            };
            let exp = cred.as_ref().and_then(|c| c.get("expiresAt")).filter(|v| truthy(v)).map(js::number);
            if exp.map(|e| e < now).unwrap_or(false) {
                self.api_caches.insert(key, with_error(cache.as_ref(), "Token expirado: abra o Claude Code para renovar".into()));
                continue;
            }
            jobs.push((acc, token));
        }
        if jobs.is_empty() { return; }
        let results: Vec<(Account, f64, Fetch)> = std::thread::scope(|s| {
            let hs: Vec<_> = jobs.into_iter().map(|(acc, token)| s.spawn(move || {
                let started = now();
                let r = fetch_usage(&token);
                (acc, started, r)
            })).collect();
            hs.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        for (acc, started, r) in results {
            let prev = self.api_caches.get(&acc.key).cloned();
            let next = match r {
                Fetch::TooMany(ra) => {
                    let c = apply_429(prev.as_ref(), ra.as_deref(), started);
                    self.api_caches.insert(acc.key.clone(), c);
                    self.save_api_cache();
                    continue;
                }
                Fetch::Ok(j) => {
                    let view = AccView { tracker: &self.tracker, prefix: Some(&acc.prefix) };
                    apply_usage(&view, prev.as_ref(), &j, now())
                }
                Fetch::Err(e) => {
                    self.api_caches.insert(acc.key.clone(), with_error(prev.as_ref(), format!("API de uso: {e}")));
                    continue;
                }
            };
            self.api_caches.insert(acc.key.clone(), next);
            self.save_api_cache();
        }
    }

    /// Usa a leitura mais recente entre statusline e API, mesmo que antiga (com aviso de idade).
    fn get_limits(&self, cfg: &Value, acc: &Account) -> Value {
        // statusline: arquivo da conta; na principal, o arquivo antigo (versões anteriores) vale de reserva
        let mut sl = shared::read_json(&shared::ratelimits_file(&acc.dir));
        let upd = |v: &Option<Value>| js::num_or(v.as_ref().and_then(|v| v.get("updated")), 0.0);
        if acc.main {
            let old = shared::read_json(&shared::state_dir().join("ratelimits.json"));
            if upd(&old) > upd(&sl) { sl = old; }
        }
        let api = self.api_caches.get(&acc.key);
        let view = AccView { tracker: &self.tracker, prefix: Some(&acc.prefix) };
        let sl_at = upd(&sl);
        let api_at = js::num_or(api.and_then(|c| c.get("updated")), 0.0);
        let error = api.and_then(|c| c.get("error")).filter(|v| truthy(v)).cloned().unwrap_or(Value::Null);
        let now = now();
        if sl_at != 0.0 && sl_at >= api_at {
            let sl = sl.unwrap_or(Value::Null);
            return json!({
                "source": "statusline", "updated": jnum(sl_at),
                "fiveHour": win_value(age_window(norm_window(sl.get("five_hour")), now)),
                "sevenDay": win_value(age_window(norm_window(sl.get("seven_day")), now)),
                "error": if now - sl_at > 10.0 * 60000.0 { error } else { Value::Null },
            });
        }
        if api_at != 0.0 {
            let c = api.cloned().unwrap_or(Value::Null);
            let iv = cfg.get("usageApiIntervalSec").filter(|v| truthy(v)).map(js::number).unwrap_or(60.0);
            let stale = now - api_at > js::max(3.0 * 60e3, 2.5 * iv * 1000.0);
            let five = Win::from_cache(c.get("five_hour"));
            let seven = Win::from_cache(c.get("seven_day"));
            if stale {
                let r7 = opt_truthy(cache_num(&c, "rate7")).or_else(|| weekly_from_five(&view, &c, api_at));
                return json!({
                    "source": "estimate", "updated": jnum(api_at), "error": error,
                    "fiveHour": win_value(estimate_window(&view, five, api_at, cache_num(&c, "rate5"), "five_hour", FIVE_H, now)),
                    "sevenDay": win_value(estimate_window(&view, seven, api_at, r7, "seven_day", SEVEN_D, now)),
                });
            }
            return json!({ "source": "api", "updated": jnum(api_at), "fiveHour": win_value(age_window(five, now)), "sevenDay": win_value(age_window(seven, now)), "error": error });
        }
        let error = if truthy(&error) { error } else { Value::from("Aguardando dados de uso") };
        json!({ "source": null, "updated": null, "fiveHour": null, "sevenDay": null, "error": error })
    }

    /// prompts desde o último /compact da sessão (para identificar os assuntos)
    pub fn phase_prompts(&mut self, id: &str) -> Vec<PhasePrompt> {
        let Some(fp) = self.transcript_by_id.get(id).cloned() else { return vec![] };
        self.tracker.read(&fp).map(|st| st.phase.clone()).unwrap_or_default()
    }

    fn get_sessions(&mut self, cfg: &Value, pending: &[Value], accounts: &[Account]) -> Vec<Value> {
        let now = now();
        let window_ms = cfg_num(cfg, &["activeWindowMin"]) * 60000.0;
        let mut by_id: IndexMap<String, (Option<Value>, Option<String>)> = IndexMap::new();
        let mut closed = HashSet::new();
        let sdir = shared::sessions_dir();
        for f in list_dir(&sdir) {
            let Some(h) = shared::read_json(&sdir.join(&f)) else { continue };
            let Some(sid) = h.get("session_id").filter(|v| truthy(v)).map(|v| js::to_str(Some(v))) else { continue };
            let last = js::max(js::num_or(h.get("updated"), 0.0), js::num_or(h.get("sl").and_then(|s| s.get("updated")), 0.0));
            if h.get("status").and_then(|v| v.as_str()) == Some("ended") || now - last > window_ms { continue; }
            // Aba/terminal fechado sem SessionEnd: o processo do Claude sumiu.
            // No app desktop o processo pode dormir com a sessão aberta, então lá não vale.
            if let Some(pid) = pid_of(h.get("pid")) {
                let desktop = js::to_str(h.get("entrypoint").filter(|v| truthy(v))).to_lowercase().contains("desktop");
                if truthy_opt(h.get("pidStable")) && !desktop && !pid_alive(pid) {
                    closed.insert(sid);
                    continue;
                }
            }
            let tp = h.get("transcript_path").filter(|v| truthy(v)).map(|v| js::to_str(Some(v)));
            by_id.insert(sid, (Some(h), tp));
        }
        for (id, fp) in recent_transcripts(js::min(window_ms, 60.0 * 60000.0), accounts) {
            if closed.contains(&id) { continue; }
            match by_id.get_mut(&id) {
                None => {
                    let ended = shared::read_json(&sdir.join(format!("{}.json", shared::safe_id(&id))));
                    if ended.and_then(|e| e.get("status").and_then(|v| v.as_str()).map(|s| s == "ended")).unwrap_or(false) { continue; }
                    by_id.insert(id, (None, Some(fp)));
                }
                Some(e) => {
                    if e.1.is_none() { e.1 = Some(fp); }
                }
            }
        }

        let mut sessions: Vec<Value> = Vec::new();
        self.transcript_by_id.clear();
        let n_acc = accounts.len();
        let empty = Value::Object(Map::new());
        let dismissed = cfg.get("dismissedSessions").unwrap_or(&empty);
        for (id, (hook, transcript)) in by_id {
            if let Some(t) = &transcript { self.transcript_by_id.insert(id.clone(), t.clone()); }
            let tr = transcript.as_deref().and_then(|t| self.tracker.stats(t, now));
            if tr.is_none() && hook.is_none() { continue; }
            let hook = hook.as_ref();
            let hk = |k: &str| hook.and_then(|h| h.get(k));
            let pend: Vec<&Value> = pending.iter().filter(|p| p.get("session_id").and_then(|v| v.as_str()) == Some(id.as_str())).collect();
            if let Some(dis) = dismissed.get(&id).filter(|v| truthy(v)).map(js::number) {
                let back = js::num_or(hk("promptAt"), 0.0) > dis
                    || tr.as_ref().and_then(|t| t.last_ts).filter(|x| *x != 0.0).unwrap_or(0.0) > dis
                    || pend.iter().any(|p| p.get("created").map(js::number).unwrap_or(f64::NAN) > dis);
                if !back { continue; }
            }
            let mut ctx = tr.as_ref().map(|t| t.context).unwrap_or(crate::transcript::Context { used: 0.0, size: 200000.0, pct: 0.0 });
            let cw = cfg_num(cfg, &["contextWindow"]);
            let sl = hk("sl");
            if cw > 0.0 {
                // tamanho fixo da janela (padrão 1M): a barra não muda de escala no meio da sessão
                ctx.size = cw;
                ctx.pct = (ctx.used / ctx.size) * 100.0;
            } else if let Some(cp) = sl.and_then(|s| s.get("contextPct")).filter(|v| !v.is_null()) {
                if now - sl.and_then(|s| s.get("updated")).map(js::number).unwrap_or(f64::NAN) < 5.0 * 60000.0 {
                    ctx.pct = js::number(cp);
                    if let Some(sz) = sl.and_then(|s| s.get("contextSize")).filter(|v| truthy(v)) { ctx.size = js::number(sz); }
                }
            }
            let cwd = hk("cwd").filter(|v| truthy(v)).map(|v| js::to_str(Some(v))).unwrap_or_default();
            let (status, activity) = derive_state(hook, tr.as_ref(), &pend, now);
            let acc = shared::account_of_path(accounts, transcript.as_deref());
            let trv = tr.as_ref();
            let first = |vals: &[Option<Value>]| vals.iter().flatten().find(|v| truthy(v)).cloned().unwrap_or(Value::Null);
            let base = js::basename(&cwd);
            let title = first(&[trv.map(|t| t.title.clone()), Some(Value::from(base.clone())), Some(Value::from(js::slice16(&id, 8)))]);
            let auto = |map: &str, def: &str| {
                let v = cfg.get(map).and_then(|m| m.get(&id)).filter(|v| !v.is_null());
                v.or_else(|| cfg.get(def)).cloned().unwrap_or(Value::Null)
            };
            let s = json!({
                "id": id,
                "account": if n_acc > 1 { Value::from(acc.name.clone()) } else { Value::Null },
                "accountId": acc.id,
                "scheme": if acc.scheme.is_empty() { "vscode".to_string() } else { acc.scheme.clone() },
                "title": title,
                "project": if cwd.is_empty() { String::new() } else { base.clone() },
                "cwd": cwd,
                "version": first(&[sl.and_then(|s| s.get("version")).cloned(), trv.map(|t| t.version.clone())]),
                "model": first(&[sl.and_then(|s| s.get("model")).cloned(), trv.map(|t| Value::from(t.model.clone()))]),
                "effort": trv.and_then(|t| t.effort.clone()).filter(|e| !e.is_empty()),
                "entrypoint": first(&[hk("entrypoint").cloned(), trv.map(|t| t.entrypoint.clone())]),
                "status": status,
                "activity": activity,
                "lastPrompt": first(&[hk("lastPrompt").cloned()]),
                "updated": jnum(js::max(js::num_or(hk("updated"), 0.0), trv.map(|t| t.mtime).filter(|x| *x != 0.0).unwrap_or(0.0))),
                "hooked": hook.is_some(),
                // processo do Claude: o pai dele diz o editor (VS Code, VSCodium)
                "pid": first(&[hk("pid").cloned()]),
                "autoApprove": auto("sessionAutoApprove", "autoApprove"),
                "autoContinue": auto("sessionAutoContinue", "autoContinue"),
                "limitHit": trv.and_then(|t| t.limit_hit.as_ref()).map(|l| l.to_value()),
                "autoApproved": hk("autoApproved").filter(|v| truthy(v)).cloned().unwrap_or(Value::from(0)),
                "tokens": trv.map(|t| t.tokens.to_value()),
                "burnPerMin": jnum(trv.map(|t| t.burn_per_min).filter(|x| *x != 0.0 && !x.is_nan()).unwrap_or(0.0)),
                "sparkline": trv.map(|t| t.sparkline.iter().map(|x| jnum(*x)).collect::<Vec<_>>()).unwrap_or_default(),
                "compactions": trv.map(|t| t.compactions).unwrap_or(0),
                "context": ctx.to_value(),
                "pending": pend.len(),
            });
            sessions.push(s);
        }
        let order = |s: &Value| match s["status"].as_str().unwrap_or("") {
            "needs_input" => 0.0, "working" => 1.0, "limited" | "error" => 2.0, "done" => 3.0, "stalled" => 4.0, "idle" => 5.0, _ => 9.0,
        };
        sessions.sort_by(|a, b| {
            let d = order(a) - order(b);
            let d = if d != 0.0 { d } else { b["updated"].as_f64().unwrap_or(f64::NAN) - a["updated"].as_f64().unwrap_or(f64::NAN) };
            d.partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal)
        });
        sessions
    }

    /// Tudo o que o painel mostra (mesmo formato do collect() do JS).
    pub fn collect(&mut self) -> Value {
        let cfg = shared::load_config();
        self.refresh_usage_api(&cfg, false);
        let pending = get_pending();
        let accounts = shared::account_list(&cfg);
        let sessions: Vec<Value> = self.get_sessions(&cfg, &pending, &accounts).into_iter().map(|mut s| {
            let adv = advice_for(&s, &cfg);
            s["advice"] = adv;
            s
        }).collect();
        let per_account: Vec<Value> = accounts.iter().map(|a| json!({ "id": a.id, "name": a.name, "limits": self.get_limits(&cfg, a) })).collect();
        let limits = per_account[0]["limits"].clone();
        let c = |k: &str| cfg.get(k).cloned().unwrap_or(Value::Null);
        let auto_hide = if truthy_opt(cfg.get("autoHide")) { c("snapEdges") } else { c("autoHide") };
        json!({
            "now": shared::now_ms(),
            "limits": limits,
            // mais de uma conta: medidores de cada uma (a primeira é a principal)
            "accounts": if per_account.len() > 1 { Value::Array(per_account) } else { Value::Null },
            "sessions": sessions,
            "pending": pending,
            "hooksInstalled": !list_dir(&shared::sessions_dir()).is_empty(),
            "config": {
                "alwaysOnTop": c("alwaysOnTop"), "side": c("side"), "collapsed": c("collapsed"),
                "autoHide": auto_hide, "miniStyle": c("miniStyle"), "snapEdges": c("snapEdges"), "theme": c("theme"), "cards": c("cards"),
                "autoApprove": c("autoApprove"), "autoContinue": c("autoContinue"), "alerts": c("alerts"), "usageApi": c("usageApi"),
            },
        })
    }
}

/// Grava a resposta do monitor para o hook que está esperando (pergunta/aprovação).
pub fn answer(id: &str, payload: &Value) {
    shared::ensure_dirs();
    let mut o = spread(Some(payload));
    o.insert("at".into(), Value::from(shared::now_ms()));
    shared::write_json(&shared::answers_dir().join(format!("{id}.json")), &Value::Object(o));
}

pub fn cancel_pending(id: &str) {
    let _ = fs::remove_file(shared::pending_dir().join(format!("{id}.json")));
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        w: Vec<(f64, f64)>, // (t, peso)
        hits: Vec<LimitHit>,
    }
    impl UsageView for Fake {
        fn weighted_since(&self, since: f64) -> f64 {
            self.w.iter().filter(|(t, _)| *t > since).map(|(_, w)| w).sum()
        }
        fn limit_hits(&self, since: f64) -> Vec<LimitHit> {
            self.hits.iter().filter(|h| h.ts > since).cloned().collect()
        }
    }

    fn win(pct: f64, r: Option<f64>) -> Option<Win> {
        Some(Win { pct, resets_at: r, estimated: false })
    }

    #[test]
    fn resposta_da_api_de_uso() {
        let t0 = 1767225600000.0 + 1000.0; // dentro da janela de 5 h
        let t = Fake { w: vec![(t0, 200000.0)], hits: vec![] };
        let j = json!({
            "five_hour": { "utilization": 42.5, "resets_at": "2026-01-01T05:00:00.000000+00:00" },
            "seven_day": { "utilization": 150, "resets_at": 1767830400 },
            "seven_day_opus": null,
        });
        let c = apply_usage(&t, None, &j, t0 + 4000.0);
        assert_eq!(c["source"], "api");
        assert_eq!(c["updated"], (t0 + 4000.0) as u64);
        assert_eq!(c["five_hour"], json!({ "pct": 42.5, "resetsAt": 1767243600000u64 }));
        assert_eq!(c["seven_day"], json!({ "pct": 100, "resetsAt": 1767830400000u64 }));
        assert_eq!(c["seven_day_opus"], Value::Null);
        assert_eq!(c["failures"], 0);
        assert_eq!(c["backoffUntil"], Value::Null);
        // sem leitura anterior: rate5 pelo % sobre o gasto da janela de 5 h
        assert_eq!(c["rate5"].as_f64().unwrap(), 42.5 / 200000.0);
        assert_eq!(c["rate7"], Value::Null);
        assert_eq!(c["k7"], Value::Null);

        // segunda leitura na mesma janela: calibra pela diferença e mistura 60/40
        let t2 = Fake { w: vec![(t0, 200000.0), (t0 + 6000.0, 100000.0)], hits: vec![] };
        let j2 = json!({
            "five_hour": { "utilization": 52.5, "resets_at": "2026-01-01T05:00:00Z" },
            "seven_day": { "utilization": 100, "resets_at": 1767830400 },
        });
        let c2 = apply_usage(&t2, Some(&c), &j2, t0 + 9000.0);
        let r = 10.0 / 100000.0;
        let expect = (42.5 / 200000.0) * 0.6 + r * 0.4;
        assert!((c2["rate5"].as_f64().unwrap() - expect).abs() < 1e-15);
        assert_eq!(norm_window(Some(&json!({ "pct": "-5" }))), win(0.0, None));
        assert_eq!(norm_window(Some(&json!({ "used_percentage": 12, "resetsAt": 1767830400123u64 }))), win(12.0, Some(1767830400123.0)));
        assert_eq!(norm_window(None), None);
    }

    #[test]
    fn pausa_429() {
        assert_eq!(backoff_wait_ms(1.0, None), 2.0 * 60000.0);
        assert_eq!(backoff_wait_ms(2.0, None), 4.0 * 60000.0);
        assert_eq!(backoff_wait_ms(4.0, None), 16.0 * 60000.0);
        assert_eq!(backoff_wait_ms(5.0, None), 30.0 * 60000.0);
        assert_eq!(backoff_wait_ms(9.0, Some("")), 30.0 * 60000.0);
        assert_eq!(backoff_wait_ms(1.0, Some("120")), 120000.0);
        assert_eq!(backoff_wait_ms(1.0, Some("Wed, 21 Oct 2026 07:28:00 GMT")), 2.0 * 60000.0);
        let prev = json!({ "updated": 1, "five_hour": { "pct": 10, "resetsAt": null }, "failures": 2 });
        let c = apply_429(Some(&prev), None, 1000.0);
        assert_eq!(c["failures"], 3);
        assert_eq!(c["backoffUntil"], 1000 + 8 * 60000);
        assert_eq!(c["error"], "API de uso pediu pausa (429): tento de novo em 8 min");
        assert_eq!(c["five_hour"]["pct"], 10);
        let c = apply_429(None, Some("30"), 0.0);
        assert_eq!(c["error"], "API de uso pediu pausa (429): tento de novo em 1 min");
        assert_eq!(fmt_min(90_000.0), "2 min");
    }

    #[test]
    fn estimativa_da_janela() {
        let now = 10_000_000.0;
        let base = win(20.0, Some(now + 3600e3));
        let t = Fake { w: vec![(now - 100.0, 50000.0)], hits: vec![] };
        // com taxa: base + taxa * gasto desde a leitura
        let e = estimate_window(&t, base, now - 1000.0, Some(0.0002), "five_hour", FIVE_H, now).unwrap();
        assert_eq!(e, Win { pct: 30.0, resets_at: Some(now + 3600e3), estimated: true });
        // teto de 100%
        let e = estimate_window(&t, base, now - 1000.0, Some(1.0), "five_hour", FIVE_H, now).unwrap();
        assert_eq!(e.pct, 100.0);
        // a janela virou depois da leitura: só o gasto depois do reset, reset seguinte
        let old = win(80.0, Some(now - 500.0));
        let e = estimate_window(&t, old, now - 1000.0, Some(0.0002), "five_hour", FIVE_H, now).unwrap();
        assert_eq!(e, Win { pct: 10.0, resets_at: Some(now - 500.0 + FIVE_H), estimated: true });
        // sem taxa e sem gasto suficiente: só envelhece a leitura
        let e = estimate_window(&t, old, now - 1000.0, None, "seven_day", SEVEN_D, now).unwrap();
        assert_eq!(e, Win { pct: 0.0, resets_at: None, estimated: false });
        // sem taxa guardada: calibra pelo gasto da janela até a leitura
        let t2 = Fake { w: vec![(now - 2000.0, 200000.0)], hits: vec![] };
        let e = estimate_window(&t2, base, now - 1000.0, None, "five_hour", FIVE_H, now).unwrap();
        assert_eq!(e, Win { pct: 20.0, resets_at: base.unwrap().resets_at, estimated: true });
        // o Claude Code registrou "limite atingido": 100%
        let t3 = Fake { w: vec![], hits: vec![LimitHit { ts: now - 10.0, resets_at: Some(now + 99.0), kind: Some("five_hour".into()) }] };
        let e = estimate_window(&t3, base, now - 1000.0, None, "five_hour", FIVE_H, now).unwrap();
        assert_eq!(e, Win { pct: 100.0, resets_at: Some(now + 99.0), estimated: true });
        let e = estimate_window(&t3, base, now - 1000.0, None, "seven_day", SEVEN_D, now).unwrap();
        assert!(!e.estimated);
        assert_eq!(estimate_window(&t3, None, 0.0, None, "five_hour", FIVE_H, now), None);
        // ratio: semana / 5 h entre duas leituras da mesma janela
        assert_eq!(ratio(None, win(10.0, Some(1.0)), win(20.0, Some(1.0)), win(5.0, None), win(6.0, None)), Some(0.1));
        assert_eq!(ratio(Some(0.2), win(10.0, Some(1.0)), win(11.0, Some(1.0)), win(5.0, None), win(6.0, None)), Some(0.2));
    }

    #[test]
    fn assuntos_e_formatos() {
        assert_eq!(short_topic("Corrija o login quebrado. Depois veja o resto", 70), "Corrija o login quebrado");
        assert_eq!(short_topic("Corrija o login. Depois veja o resto", 70), "Corrija o login. Depois veja o resto");
        assert_eq!(short_topic("Oi. tudo bem com o deploy de hoje?", 70), "Oi. tudo bem com o deploy de hoje?");
        let long = "palavra ".repeat(20);
        assert_eq!(short_topic(&long, 70), format!("{}…", "palavra ".repeat(8).trim_end()));
        let ps: Vec<PhasePrompt> = ["Primeiro assunto aqui", "sim", "Segundo assunto", "primeiro ASSUNTO aqui"].iter().map(|t| PhasePrompt { t: 0.0, text: t.to_string() }).collect();
        let h = topic_hints(&ps, Some("Título"));
        assert_eq!(h, json!({ "suggestion": "Primeiro assunto aqui", "options": ["Primeiro assunto aqui", "Segundo assunto", "sim", "Título"], "prompts": 4 }));
        assert_eq!(fmt_k(1_250_000.0), "1,3M");
        assert_eq!(fmt_k(1_150_000.0), "1,1M");
        assert_eq!(fmt_k(65_400.0), "65k");
        assert_eq!(fmt_k(999.0), "999");
    }
}
