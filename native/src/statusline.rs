//! Statusline do Claude Code (igual a hooks/statusline.js): grava limites de uso e contexto
//! para o monitor e imprime uma linha curta no terminal.
use crate::shared::*;
use serde_json::{json, Value};
use std::path::PathBuf;

fn norm(w: &Value) -> Value {
    let pct = ["used_percentage", "utilization", "percent"].iter().find_map(|k| w.get(*k).and_then(|v| v.as_f64())).unwrap_or(0.0);
    let resets = w.get("resets_at").filter(|v| !v.is_null()).or_else(|| w.get("resetsAt")).cloned().unwrap_or(Value::Null);
    json!({ "pct": pct, "resets_at": resets })
}

pub fn run(raw: &str) -> String {
    let Ok(d) = serde_json::from_str::<Value>(raw) else { return "Claude".into() };
    ensure_dirs();
    let empty = json!({});
    let rl = d.get("rate_limits").filter(|v| v.is_object()).unwrap_or(&empty);
    let five = rl.get("five_hour").filter(|v| v.is_object());
    let seven = rl.get("seven_day").filter(|v| v.is_object());
    let tp = d.get("transcript_path").and_then(|v| v.as_str()).unwrap_or("");
    if five.is_some() || seven.is_some() {
        // cada conta (pasta de configuração) tem o seu arquivo: o transcript diz de qual pasta é
        let dir = config_dir_of_transcript(tp).unwrap_or_else(claude_dir);
        write_json(&ratelimits_file(&dir), &json!({
            "source": "statusline", "updated": now_ms(),
            "five_hour": five.map(norm), "seven_day": seven.map(norm),
        }));
    }
    let cw = d.get("context_window").filter(|v| v.is_object()).unwrap_or(&empty);
    if let Some(sid) = d.get("session_id").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        let file: PathBuf = sessions_dir().join(format!("{}.json", safe_id(sid)));
        let mut cur = read_obj(&file);
        cur.insert("session_id".into(), json!(sid));
        if cur.get("cwd").map_or(true, |v| v.as_str().map_or(true, |s| s.is_empty())) {
            let cwd = d.get("cwd").filter(|v| !v.is_null()).or_else(|| d.pointer("/workspace/current_dir")).cloned();
            if let Some(c) = cwd { cur.insert("cwd".into(), c); }
        }
        if cur.get("transcript_path").map_or(true, |v| v.as_str().map_or(true, |s| s.is_empty())) && !tp.is_empty() {
            cur.insert("transcript_path".into(), json!(tp));
        }
        let model = d.pointer("/model/display_name").or_else(|| d.pointer("/model/id")).cloned();
        cur.insert("sl".into(), json!({
            "updated": now_ms(),
            "version": d.get("version"),
            "model": model,
            "contextPct": cw.get("used_percentage"),
            "contextSize": cw.get("context_window_size"),
            "costUsd": d.pointer("/cost/total_cost_usd"),
        }));
        write_json(&file, &Value::Object(cur));
    }
    let mut parts = vec![d.pointer("/model/display_name").and_then(|v| v.as_str()).unwrap_or("Claude").to_string()];
    if let Some(p) = cw.get("used_percentage").and_then(|v| v.as_f64()) { parts.push(format!("ctx {}%", p.round())); }
    if let Some(w) = five { parts.push(format!("5h {}%", norm(w)["pct"].as_f64().unwrap_or(0.0).round())); }
    if let Some(w) = seven { parts.push(format!("7d {}%", norm(w)["pct"].as_f64().unwrap_or(0.0).round())); }
    parts.join(" · ")
}
