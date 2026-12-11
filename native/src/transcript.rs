//! Lê os transcripts (.jsonl) do Claude Code de forma incremental e calcula
//! tokens da sessão, contexto atual, ritmo de consumo, versão, modelo e título
//! (igual a lib/transcript.js).
use crate::describe::describe_tool;
use crate::js::{self, jnum, jnum_opt, truthy, truthy_opt};
use indexmap::IndexMap;
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::time::UNIX_EPOCH;

/// Chave de Map do JS: um id ausente vira "undefined" (todas as mensagens sem id caem juntas).
fn key_of(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        None | Some(Value::Null) => "\u{0}undefined".into(),
        Some(x) => x.to_string(),
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Msg {
    pub t: f64,
    pub input: f64,
    pub cr: f64,
    pub cc: f64,
    pub out: f64,
}

#[derive(Clone, Debug)]
pub struct Ev {
    pub kind: &'static str,
    pub ts: Option<f64>,
    pub name: Option<Value>,
    pub desc: Option<String>,
}

impl Ev {
    fn new(kind: &'static str, ts: f64) -> Ev {
        Ev { kind, ts: Some(ts), name: None, desc: None }
    }
    /// ev.ts numa comparação do JS (null vira 0)
    pub fn ts0(&self) -> f64 {
        self.ts.unwrap_or(0.0)
    }
    pub fn to_value(&self) -> Value {
        let mut o = json!({ "kind": self.kind, "ts": jnum_opt(self.ts) });
        if self.kind == "tool" {
            o["name"] = self.name.clone().unwrap_or(Value::Null);
            o["desc"] = Value::from(self.desc.clone().unwrap_or_default());
        }
        o
    }
}

#[derive(Clone, Debug)]
pub struct OpenTool {
    pub name: Value,
    pub desc: String,
    pub ts: Option<f64>,
}

impl OpenTool {
    pub fn to_value(&self) -> Value {
        json!({ "name": self.name, "desc": self.desc, "ts": jnum_opt(self.ts) })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PhasePrompt {
    pub t: f64,
    pub text: String,
}

impl PhasePrompt {
    pub fn to_value(&self) -> Value {
        json!({ "t": jnum(self.t), "text": self.text })
    }
}

/// A resposta parou por falta de limite ("You've hit your limit · resets 9:10pm").
#[derive(Clone, Debug, PartialEq)]
pub struct LimitHit {
    pub ts: f64,
    pub resets_at: Option<f64>,
    pub kind: Option<String>,
}

impl LimitHit {
    pub fn to_value(&self) -> Value {
        json!({ "ts": jnum(self.ts), "resetsAt": jnum_opt(self.resets_at), "type": self.kind })
    }
}

/// Estado de leitura de um transcript.
#[derive(Default)]
pub struct FileState {
    offset: u64,
    partial: Vec<u8>,
    pub msgs: IndexMap<String, Msg>,
    pub version: Value,
    pub entrypoint: Value,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub title: Value,
    pub last_prompt: Value,
    pub first_prompt: Option<String>,
    pub last_context: f64,
    pub last_tool: Value,
    pub last_ts: Option<f64>,
    pub last_type: Option<&'static str>,
    pub compactions: i64,
    /// último evento da conversa e ferramentas sem resultado ainda
    pub ev: Option<Ev>,
    pub open_tools: IndexMap<String, OpenTool>,
    /// prompts desde o último /compact (o /clear já abre outro transcript)
    pub phase: Vec<PhasePrompt>,
    pub limit_hit: Option<LimitHit>,
    pub mtime: f64,
    /// tarefas em segundo plano abertas (comando com run_in_background ou subagente): id -> início
    pub bg: IndexMap<String, f64>,
}

/// Resultado de `stats` (os campos do objeto que o JS devolve).
#[derive(Clone, Debug)]
pub struct Stats {
    pub version: Value,
    pub model: String,
    pub effort: Option<String>,
    pub entrypoint: Value,
    pub ev: Option<Ev>,
    pub open_tool: Option<OpenTool>,
    pub title: Value,
    pub last_tool: Value,
    pub last_ts: Option<f64>,
    pub last_type: Option<&'static str>,
    pub mtime: f64,
    pub messages: usize,
    pub compactions: i64,
    pub phase_prompts: Vec<PhasePrompt>,
    pub limit_hit: Option<LimitHit>,
    /// tarefas em segundo plano ainda rodando (iniciadas nas últimas 6 h)
    pub background: usize,
    pub tokens: Tokens,
    pub context: Context,
    pub burn_per_min: f64,
    pub sparkline: Vec<f64>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Tokens {
    pub input: f64,
    pub cache_read: f64,
    pub cache_create: f64,
    pub output: f64,
}

impl Tokens {
    pub fn to_value(&self) -> Value {
        json!({
            "input": jnum(self.input), "cacheRead": jnum(self.cache_read), "cacheCreate": jnum(self.cache_create),
            "output": jnum(self.output), "total": jnum(self.input + self.cache_read + self.cache_create + self.output),
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Context {
    pub used: f64,
    pub size: f64,
    pub pct: f64,
}

impl Context {
    pub fn to_value(&self) -> Value {
        json!({ "used": jnum(self.used), "size": jnum(self.size), "pct": jnum(self.pct) })
    }
}

impl Stats {
    pub fn to_value(&self) -> Value {
        json!({
            "version": self.version,
            "model": self.model,
            "effort": self.effort,
            "entrypoint": if truthy(&self.entrypoint) { self.entrypoint.clone() } else { Value::Null },
            "ev": self.ev.as_ref().map(Ev::to_value),
            "openTool": self.open_tool.as_ref().map(OpenTool::to_value),
            "title": self.title,
            "lastTool": self.last_tool,
            "lastTs": jnum_opt(self.last_ts),
            "lastType": self.last_type,
            "mtime": jnum(self.mtime),
            "messages": self.messages,
            "compactions": self.compactions,
            "phasePrompts": self.phase_prompts.iter().map(PhasePrompt::to_value).collect::<Vec<_>>(),
            "limitHit": self.limit_hit.as_ref().map(LimitHit::to_value),
            "tokens": self.tokens.to_value(),
            "context": self.context.to_value(),
            "burnPerMin": jnum(self.burn_per_min),
            "sparkline": self.sparkline.iter().map(|x| jnum(*x)).collect::<Vec<_>>(),
        })
    }
}

fn now_f() -> f64 {
    crate::shared::now_ms() as f64
}

fn mtime_ms(md: &fs::Metadata) -> f64 {
    md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos() as f64 / 1e6).unwrap_or(0.0)
}

/// `Date.parse(o.timestamp) || fallback`
fn ts_of(o: &Value) -> Option<f64> {
    o.get("timestamp").and_then(|v| v.as_str()).and_then(js::parse_date).filter(|t| *t != 0.0)
}

#[derive(Default)]
pub struct TranscriptTracker {
    pub files: IndexMap<String, FileState>,
}

impl TranscriptTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Lê o que foi acrescentado ao arquivo desde a última vez.
    pub fn read(&mut self, file: &str) -> Option<&FileState> {
        let md = match fs::metadata(file) {
            Ok(m) => m,
            Err(_) => return self.files.get(file),
        };
        let size = md.len();
        let fresh = self.files.get(file).map(|st| size < st.offset).unwrap_or(true);
        if fresh {
            self.files.insert(file.to_string(), FileState::default());
        }
        let st = self.files.get_mut(file)?;
        if size > st.offset {
            if let Ok(mut f) = fs::File::open(file) {
                let len = (size - st.offset) as usize;
                let mut buf = vec![0u8; len];
                let ok = f.seek(SeekFrom::Start(st.offset)).is_ok() && f.read_exact(&mut buf).is_ok();
                if ok {
                    st.offset = size;
                    let mut text = std::mem::take(&mut st.partial);
                    text.extend_from_slice(&buf);
                    let mut parts: Vec<&[u8]> = text.split(|b| *b == b'\n').collect();
                    let last = parts.pop().unwrap_or(&[]).to_vec();
                    for l in parts {
                        line(st, &String::from_utf8_lossy(l));
                    }
                    st.partial = last;
                }
            }
        }
        st.mtime = mtime_ms(&md);
        Some(st)
    }

    fn in_account(file: &str, prefix: Option<&str>) -> bool {
        match prefix {
            Some(p) if !p.is_empty() => file.replace('\\', "/").to_lowercase().starts_with(p),
            _ => true,
        }
    }

    /// Tokens "pesados" desde um instante, somando todos os transcripts lidos.
    /// Pesos aproximam o custo relativo: saída pesa mais, leitura de cache quase nada.
    /// prefix (opcional): só os transcripts de uma conta (pasta projects/ dela, normalizada)
    pub fn weighted_since(&self, since: f64, prefix: Option<&str>) -> f64 {
        let mut w = 0.0;
        for (file, st) in &self.files {
            if !Self::in_account(file, prefix) { continue; }
            for e in st.msgs.values() {
                if e.t > since { w += e.input + 1.25 * e.cc + 0.1 * e.cr + 5.0 * e.out; }
            }
        }
        w
    }

    /// Limites que o próprio Claude Code registrou ao parar ("You've hit your limit")
    pub fn limit_hits(&self, since: f64, prefix: Option<&str>) -> Vec<LimitHit> {
        let mut out = Vec::new();
        for (file, st) in &self.files {
            if !Self::in_account(file, prefix) { continue; }
            if let Some(h) = &st.limit_hit {
                if h.ts > since { out.push(h.clone()); }
            }
        }
        out
    }

    pub fn stats(&mut self, file: &str, now: f64) -> Option<Stats> {
        let st = self.read(file)?;
        let (mut input, mut cache_read, mut cache_create, mut output, mut recent) = (0.0, 0.0, 0.0, 0.0, 0.0);
        let mut buckets = vec![0.0f64; 30]; // tokens por minuto, últimos 30 min
        for e in st.msgs.values() {
            input += e.input;
            cache_read += e.cr;
            cache_create += e.cc;
            output += e.out;
            let age = now - e.t;
            let fresh = e.input + e.cc + e.out; // cache read custa bem menos; fica fora do ritmo
            if age < 5.0 * 60000.0 { recent += fresh; }
            let b = (age / 60000.0).floor();
            if (0.0..30.0).contains(&b) { buckets[29 - b as usize] += fresh; }
        }
        let model = st.model.clone().unwrap_or_default();
        let lm = model.to_lowercase();
        let one_m = lm.contains("[1m]") || has_1m_suffix(&lm);
        let ctx_size = if one_m || st.last_context > 200000.0 { 1_000_000.0 } else { 200_000.0 };
        let title = if truthy(&st.title) {
            st.title.clone()
        } else if truthy(&st.last_prompt) {
            st.last_prompt.clone()
        } else {
            st.first_prompt.clone().map(Value::from).unwrap_or(Value::Null)
        };
        Some(Stats {
            version: st.version.clone(),
            model,
            effort: st.effort.clone(),
            entrypoint: st.entrypoint.clone(),
            ev: st.ev.clone(),
            open_tool: st.open_tools.values().last().cloned(),
            title,
            last_tool: st.last_tool.clone(),
            last_ts: st.last_ts,
            last_type: st.last_type,
            mtime: st.mtime,
            messages: st.msgs.len(),
            compactions: st.compactions,
            phase_prompts: st.phase.clone(),
            limit_hit: st.limit_hit.clone(),
            background: st.bg.values().filter(|t| now - **t < 6.0 * 3_600_000.0).count(),
            tokens: Tokens { input, cache_read, cache_create, output },
            context: Context { used: st.last_context, size: ctx_size, pct: (st.last_context / ctx_size) * 100.0 },
            burn_per_min: js::round(recent / 5.0),
            sparkline: buckets,
        })
    }
}

/// `/-1m\b/` (já em minúsculas)
fn has_1m_suffix(m: &str) -> bool {
    let b = m.as_bytes();
    let mut from = 0;
    while let Some(p) = m[from..].find("-1m") {
        let end = from + p + 3;
        let next = b.get(end).copied();
        if !matches!(next, Some(c) if c.is_ascii_alphanumeric() || c == b'_') { return true; }
        from = from + p + 1;
    }
    false
}

/// texto colado vem embrulhado em <pasted_content>: fica o conteúdo
fn strip_pasted(txt: &str) -> String {
    let mut out = String::with_capacity(txt.len());
    let mut rest = txt;
    loop {
        let a = rest.find("<pasted_content");
        let b = rest.find("</pasted_content");
        let pos = match (a, b) {
            (Some(x), Some(y)) => Some(x.min(y)),
            (x, y) => x.or(y),
        };
        let Some(p) = pos else { out.push_str(rest); break };
        match rest[p..].find('>') {
            Some(gt) => {
                out.push_str(&rest[..p]);
                out.push(' ');
                rest = &rest[p + gt + 1..];
            }
            None => {
                // sem '>' não casa: segue procurando depois deste '<'
                out.push_str(&rest[..p + 1]);
                rest = &rest[p + 1..];
            }
        }
    }
    out
}

/// Id da tarefa em segundo plano iniciada por este resultado de ferramenta, se for o caso
fn bg_started(r: &Value) -> Option<String> {
    let text = match r.get("content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().filter_map(|p| p.get("text").and_then(|t| t.as_str())).collect::<Vec<_>>().join("\n"),
        _ => return None,
    };
    let after = |marker: &str| text.find(marker).map(|i| text[i + marker.len()..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect::<String>()).filter(|s| !s.is_empty());
    if text.contains("running in background with ID: ") { return after("running in background with ID: "); }
    if text.contains("agent launched") { return after("agentId: "); }
    None
}
/// Ids das tarefas que terminaram (<task-notification> … <task-id>X</task-id>)
fn bg_finished(t: &str) -> Vec<String> {
    if !t.contains("<task-notification>") { return vec![]; }
    t.split("<task-id>").skip(1).filter_map(|p| p.split("</task-id>").next()).map(|s| s.trim().to_string()).collect()
}

fn line(st: &mut FileState, l: &str) {
    if l.trim().is_empty() { return; }
    let Ok(o) = serde_json::from_str::<Value>(l) else { return };
    if truthy_opt(o.get("version")) { st.version = o["version"].clone(); }
    if truthy_opt(o.get("entrypoint")) { st.entrypoint = o["entrypoint"].clone(); }
    let sidechain = truthy_opt(o.get("isSidechain"));
    match o.get("type").and_then(|v| v.as_str()).unwrap_or("") {
        "custom-title" => {
            if truthy_opt(o.get("customTitle")) { st.title = o["customTitle"].clone(); }
        }
        "summary" => {
            if !truthy(&st.title) { st.title = o.get("summary").cloned().unwrap_or(Value::Null); }
        }
        "last-prompt" => st.last_prompt = o.get("lastPrompt").cloned().unwrap_or(Value::Null),
        "system" => {
            if o.get("subtype").and_then(|v| v.as_str()) == Some("compact_boundary") { st.phase.clear(); }
        }
        "user" => {
            if sidechain { return; }
            let compact_summary = truthy_opt(o.get("isCompactSummary"));
            if compact_summary { st.compactions += 1; }
            let c = o.get("message").and_then(|m| m.get("content"));
            let txt: Option<&str> = match c {
                Some(Value::String(s)) => Some(s),
                Some(Value::Array(a)) => a.iter().find(|p| p.get("type").and_then(|t| t.as_str()) == Some("text")).and_then(|p| p.get("text")).and_then(|t| t.as_str()),
                _ => None,
            };
            let txt = txt.filter(|t| !t.is_empty());
            if let Some(t) = txt {
                if !t.starts_with('<') && st.first_prompt.is_none() { st.first_prompt = Some(js::slice16(t, 120)); }
            }
            st.last_type = Some("user");
            let ts = ts_of(&o).unwrap_or_else(now_f);
            let results: Vec<&Value> = match c {
                Some(Value::Array(a)) => a.iter().filter(|p| p.get("type").and_then(|t| t.as_str()) == Some("tool_result")).collect(),
                _ => vec![],
            };
            // tarefa em segundo plano: começa no resultado da ferramenta e acaba no <task-notification>
            for r in &results { if let Some(id) = bg_started(r) { st.bg.insert(id, ts); } }
            if let Some(t) = txt { for id in bg_finished(t) { st.bg.shift_remove(&id); } }
            if !results.is_empty() {
                for r in results { st.open_tools.shift_remove(&key_of(r.get("tool_use_id"))); }
                st.ev = Some(Ev::new("result", ts));
            } else if txt.map(|t| t.contains("[Request interrupted by user")).unwrap_or(false) {
                st.open_tools.clear();
                st.ev = Some(Ev::new("interrupted", ts));
            } else if let Some(t) = txt.filter(|_| !truthy_opt(o.get("isMeta")) && !compact_summary) {
                st.ev = Some(Ev::new("prompt", ts));
                st.limit_hit = None;
                let clean = js::squash_ws(&strip_pasted(t));
                if !clean.is_empty() && !clean.starts_with('<') {
                    st.phase.push(PhasePrompt { t: ts, text: js::slice16(&clean, 400) });
                    if st.phase.len() > 40 { st.phase.remove(0); }
                }
            }
        }
        "assistant" => {
            let empty = Value::Object(Default::default());
            let m = o.get("message").filter(|m| truthy(m)).unwrap_or(&empty);
            if let Some(u) = m.get("usage").filter(|u| truthy(u)) {
                let id = key_of(js::or(m.get("id"), o.get("uuid")));
                let mut e = Msg {
                    t: ts_of(&o).unwrap_or_else(now_f),
                    input: js::num_or(u.get("input_tokens"), 0.0),
                    cr: js::num_or(u.get("cache_read_input_tokens"), 0.0),
                    cc: js::num_or(u.get("cache_creation_input_tokens"), 0.0),
                    out: js::num_or(u.get("output_tokens"), 0.0),
                };
                if let Some(prev) = st.msgs.get(&id) { e.t = prev.t; }
                st.msgs.insert(id, e);
                if !sidechain { st.last_context = e.input + e.cr + e.cc + e.out; }
            }
            let limited = o.get("error").and_then(|v| v.as_str()) == Some("rate_limit")
                || o.get("apiError").and_then(|v| v.as_str()) == Some("usage_limit_reached");
            if !sidechain && limited {
                // "You've hit your 5-hour limit · resets 9:10pm": guarda quando volta
                let q = js::or(o.get("quotaLimits"), o.get("apiErrorParams").and_then(|p| p.get("rate_limit_info")));
                let q = q.filter(|q| truthy(q));
                let ts = ts_of(&o).unwrap_or_else(now_f);
                let resets = q.and_then(|q| q.get("resetsAt")).filter(|v| truthy(v)).map(|v| js::number(v) * 1000.0);
                let kind = q.and_then(|q| q.get("rateLimitType")).filter(|v| truthy(v)).map(|v| js::to_str(Some(v)));
                st.limit_hit = Some(LimitHit { ts, resets_at: resets, kind });
                st.open_tools.clear();
                st.ev = Some(Ev::new("limit", ts));
                st.last_type = Some("assistant");
                st.last_ts = Some(ts);
                return;
            }
            let model = m.get("model").and_then(|v| v.as_str()).filter(|s| !s.is_empty() && !s.starts_with('<'));
            if !sidechain && model.is_some() { st.limit_hit = None; }
            if !sidechain {
                if let Some(md) = model { st.model = Some(md.to_string()); }
                if let Some(eff) = js::or(o.get("perTurnEffort"), o.get("effort")).and_then(|v| v.as_str()) {
                    st.effort = Some(eff.to_string());
                }
                let tool = match m.get("content") {
                    Some(Value::Array(a)) => a.iter().filter(|p| p.get("type").and_then(|t| t.as_str()) == Some("tool_use")).last(),
                    _ => None,
                };
                if let Some(t) = tool { st.last_tool = t.get("name").cloned().unwrap_or(Value::Null); }
                if let Some(t) = ts_of(&o) { st.last_ts = Some(t); }
                st.last_type = Some("assistant");
                let ts = st.last_ts;
                let stop = m.get("stop_reason").and_then(|v| v.as_str()).unwrap_or("");
                if let Some(t) = tool {
                    let name = t.get("name").cloned().unwrap_or(Value::Null);
                    let empty_in = Value::Object(Default::default());
                    let input = t.get("input").filter(|i| truthy(i)).unwrap_or(&empty_in);
                    let desc = describe_tool(name.as_str().unwrap_or(""), input);
                    st.open_tools.insert(key_of(t.get("id")), OpenTool { name: name.clone(), desc: desc.clone(), ts });
                    st.ev = Some(Ev { kind: "tool", ts, name: Some(name), desc: Some(desc) });
                } else if stop == "end_turn" || stop == "stop_sequence" {
                    st.open_tools.clear();
                    st.ev = Some(Ev { kind: "end", ts, name: None, desc: None });
                } else if stop == "max_tokens" || stop == "refusal" {
                    st.ev = Some(Ev { kind: "error", ts, name: None, desc: None });
                } else {
                    st.ev = Some(Ev { kind: "thinking", ts, name: None, desc: None });
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn tmp_file(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("monitor-core-test-{}-{}", std::process::id(), name));
        let _ = fs::create_dir_all(&d);
        d.join("s.jsonl")
    }

    fn append(p: &std::path::Path, lines: &[Value]) {
        let mut f = fs::OpenOptions::new().create(true).append(true).open(p).unwrap();
        for l in lines { writeln!(f, "{}", l).unwrap(); }
    }

    fn asst(ts: &str, id: &str, content: Value, stop: &str, usage: Value) -> Value {
        json!({ "type": "assistant", "timestamp": ts, "version": "2.1.0",
            "message": { "id": id, "model": "claude-opus-4-1", "content": content, "stop_reason": stop, "usage": usage } })
    }

    #[test]
    fn transcript_sintetico() {
        let p = tmp_file("tr");
        let _ = fs::remove_file(&p);
        let u = json!({ "input_tokens": 100, "cache_read_input_tokens": 1000, "cache_creation_input_tokens": 10, "output_tokens": 50 });
        append(&p, &[
            json!({ "type": "custom-title", "customTitle": "Meu título" }),
            json!({ "type": "user", "timestamp": "2026-01-01T00:00:00Z", "message": { "content": "Arrume <pasted_content id=1>o  bug</pasted_content> do login" } }),
            asst("2026-01-01T00:00:01Z", "m1", json!([{ "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "ls" } }]), "tool_use", u.clone()),
        ]);
        let mut tr = TranscriptTracker::new();
        let f = p.to_string_lossy().to_string();
        let s = tr.stats(&f, 1767225660000.0).unwrap();
        assert_eq!(s.title, Value::from("Meu título"));
        assert_eq!(s.ev.as_ref().unwrap().kind, "tool");
        assert_eq!(s.open_tool.as_ref().unwrap().name, Value::from("Bash"));
        assert_eq!(s.phase_prompts, vec![PhasePrompt { t: 1767225600000.0, text: "Arrume o bug do login".into() }]);
        assert_eq!(s.context.used, 1160.0);
        assert_eq!(s.tokens.to_value()["total"], Value::from(1160));
        assert_eq!(s.burn_per_min, 32.0); // (100+10+50)/5
        assert_eq!(s.sparkline[29 - 0], 160.0);

        // resultado da ferramenta fecha a ferramenta; fim da resposta; mesma mensagem não conta duas vezes
        append(&p, &[
            json!({ "type": "user", "timestamp": "2026-01-01T00:00:02Z", "message": { "content": [{ "type": "tool_result", "tool_use_id": "t1" }] } }),
            asst("2026-01-01T00:00:03Z", "m1", json!([{ "type": "text", "text": "ok" }]), "end_turn", u.clone()),
        ]);
        let s = tr.stats(&f, 1767225660000.0).unwrap();
        assert!(s.open_tool.is_none());
        assert_eq!(s.ev.as_ref().unwrap().kind, "end");
        assert_eq!(s.messages, 1);
        assert_eq!(tr.weighted_since(0.0, None), 100.0 + 12.5 + 100.0 + 250.0);

        // interrompido
        append(&p, &[json!({ "type": "user", "timestamp": "2026-01-01T00:00:04Z", "message": { "content": [{ "type": "text", "text": "[Request interrupted by user]" }] } })]);
        assert_eq!(tr.stats(&f, 0.0).unwrap().ev.unwrap().kind, "interrupted");

        // limite atingido
        append(&p, &[json!({ "type": "assistant", "timestamp": "2026-01-01T00:00:05Z", "error": "rate_limit",
            "quotaLimits": { "resetsAt": 1767240000u64, "rateLimitType": "five_hour" },
            "message": { "id": "m2", "model": "<synthetic>", "content": [{ "type": "text", "text": "limit" }] } })]);
        let s = tr.stats(&f, 0.0).unwrap();
        assert_eq!(s.ev.as_ref().unwrap().kind, "limit");
        let lh = s.limit_hit.unwrap();
        assert_eq!(lh, LimitHit { ts: 1767225605000.0, resets_at: Some(1767240000000.0), kind: Some("five_hour".into()) });
        assert_eq!(tr.limit_hits(1767225604000.0, None).len(), 1);
        assert_eq!(tr.limit_hits(1767225605000.0, None).len(), 0);

        // /compact zera os prompts da fase; prompt novo limpa o limite
        append(&p, &[
            json!({ "type": "system", "subtype": "compact_boundary" }),
            json!({ "type": "user", "isCompactSummary": true, "timestamp": "2026-01-01T00:00:06Z", "message": { "content": "This session is being continued" } }),
            json!({ "type": "user", "timestamp": "2026-01-01T00:00:07Z", "message": { "content": "segundo assunto" } }),
        ]);
        let s = tr.stats(&f, 0.0).unwrap();
        assert_eq!(s.compactions, 1);
        assert!(s.limit_hit.is_none());
        assert_eq!(s.phase_prompts.len(), 1);
        assert_eq!(s.phase_prompts[0].text, "segundo assunto");
        assert_eq!(s.ev.unwrap().kind, "prompt");

        // linha pela metade só entra quando completar
        let mut fh = fs::OpenOptions::new().append(true).open(&p).unwrap();
        write!(fh, "{}", r#"{"type":"custom-title","customTitle":"Nov"#).unwrap();
        assert_eq!(tr.stats(&f, 0.0).unwrap().title, Value::from("Meu título"));
        writeln!(fh, "{}", r#"o"}"#).unwrap();
        assert_eq!(tr.stats(&f, 0.0).unwrap().title, Value::from("Novo"));
        let _ = fs::remove_file(&p);
    }

    #[test]
    fn modelo_1m() {
        assert!(has_1m_suffix("claude-sonnet-4-1m"));
        assert!(!has_1m_suffix("claude-sonnet-4-1mx"));
        assert_eq!(strip_pasted("a<pasted_content x>b</pasted_content>c<d"), "a b c<d");
    }
}

#[cfg(test)]
mod tests_bg {
    use super::*;
    use serde_json::json;

    fn feed(st: &mut FileState, v: Value) { line(st, &v.to_string()); }

    #[test]
    fn tarefas_em_segundo_plano() {
        let mut st = FileState::default();
        let res = |id: &str, text: &str| json!({ "type": "user", "timestamp": "2026-12-11T10:00:00Z", "message": { "content": [{ "type": "tool_result", "tool_use_id": id, "content": text }] } });
        feed(&mut st, res("t1", "Command running in background with ID: bvx123. Output is being written to: C:\\x"));
        feed(&mut st, json!({ "type": "user", "timestamp": "2026-12-11T10:00:01Z", "message": { "content": [{ "type": "tool_result", "tool_use_id": "t2", "content": [{ "type": "text", "text": "Async agent launched successfully.\nagentId: a2ab544575b9fb8b5 (internal ID)" }] }] } }));
        assert_eq!(st.bg.keys().cloned().collect::<Vec<_>>(), vec!["bvx123", "a2ab544575b9fb8b5"]);
        feed(&mut st, json!({ "type": "user", "timestamp": "2026-12-11T10:05:00Z", "message": { "content": "<task-notification>\n<task-id>bvx123</task-id>\n<status>completed</status>\n</task-notification>" } }));
        assert_eq!(st.bg.len(), 1);
        feed(&mut st, json!({ "type": "user", "timestamp": "2026-12-11T10:06:00Z", "message": { "content": "<task-notification><task-id>a2ab544575b9fb8b5</task-id><status>completed</status></task-notification>" } }));
        assert!(st.bg.is_empty());
        // resultado comum não abre tarefa
        feed(&mut st, res("t3", "ok"));
        assert!(st.bg.is_empty());
    }
}
