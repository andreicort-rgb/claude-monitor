//! Pequenos equivalentes das regras do JavaScript (truthy, Number(), Date.parse,
//! índices em UTF-16, Math.round, Math.min com NaN...) para o port ficar fiel ao lib/*.js.
use serde_json::Value;

/// Valor "truthy" como no JS.
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|x| x != 0.0 && !x.is_nan()).unwrap_or(false),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

pub fn truthy_opt(v: Option<&Value>) -> bool {
    v.map(truthy).unwrap_or(false)
}

/// `a || b` do JS.
pub fn or<'a>(a: Option<&'a Value>, b: Option<&'a Value>) -> Option<&'a Value> {
    if truthy_opt(a) { a } else { b }
}

/// Número para o JSON como o JS imprime: inteiro sem ".0"; NaN/Infinity viram null.
pub fn jnum(x: f64) -> Value {
    if !x.is_finite() {
        Value::Null
    } else if x.fract() == 0.0 && x.abs() < 9.007_199_254_740_992e15 {
        Value::from(x as i64)
    } else {
        Value::from(x)
    }
}

pub fn jnum_opt(x: Option<f64>) -> Value {
    x.map(jnum).unwrap_or(Value::Null)
}

/// `Number(v)` do JS.
pub fn number(v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::Bool(b) => if *b { 1.0 } else { 0.0 },
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() { 0.0 } else { parse_num_str(t) }
        }
        _ => f64::NAN,
    }
}

fn parse_num_str(t: &str) -> f64 {
    match t {
        "Infinity" | "+Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        _ if t.chars().any(|c| c.is_ascii_alphabetic() && c != 'e' && c != 'E') => f64::NAN,
        _ => t.parse::<f64>().unwrap_or(f64::NAN),
    }
}

/// Número de um campo (como `o.x || 0` quando o campo é numérico).
pub fn num_or(v: Option<&Value>, d: f64) -> f64 {
    match v {
        Some(x) if truthy(x) => number(x),
        _ => d,
    }
}

/// Número de um campo, ou None se ausente/null.
pub fn num_opt(v: Option<&Value>) -> Option<f64> {
    match v {
        None | Some(Value::Null) => None,
        Some(x) => Some(number(x)),
    }
}

pub fn round(x: f64) -> f64 {
    (x + 0.5).floor()
}

/// Math.min / Math.max (propagam NaN, ao contrário do f64::min/max).
pub fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() { f64::NAN } else { a.min(b) }
}
pub fn max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() { f64::NAN } else { a.max(b) }
}

/// String(v) simplificado (para regex testados em valores que podem não ser texto).
pub fn to_str(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(x) => x.to_string(),
    }
}

/// Valor dentro de uma template string do JS (`${v}`).
pub fn template(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => match jnum(n.as_f64().unwrap_or(f64::NAN)) { Value::Null => "NaN".into(), x => x.to_string() },
        Some(Value::Array(_)) | Some(Value::Object(_)) => "[object Object]".into(),
        Some(x) => x.to_string(),
    }
}

pub fn str_of(v: Option<&Value>) -> Option<&str> {
    v.and_then(|v| v.as_str())
}

// ---------- texto em UTF-16 (length/slice do JS) ----------
pub fn len16(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `s.slice(0, n)` do JS (n em unidades UTF-16; não corta um par substituto ao meio).
pub fn slice16(s: &str, n: usize) -> String {
    let mut used = 0;
    let mut end = 0;
    for (i, c) in s.char_indices() {
        let w = c.len_utf16();
        if used + w > n { return s[..i].to_string(); }
        used += w;
        end = i + c.len_utf8();
    }
    s[..end].to_string()
}

/// Índice UTF-16 de um índice em bytes.
pub fn idx16(s: &str, byte_idx: usize) -> usize {
    s[..byte_idx].encode_utf16().count()
}

/// `s.replace(/\s+/g, ' ').trim()`
pub fn squash_ws(s: &str) -> String {
    s.split(is_js_space).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ")
}

pub fn is_js_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// path.basename do Node no Windows (aceita / e \, ignora a barra final).
pub fn basename(p: &str) -> String {
    let t = p.trim_end_matches(['/', '\\']);
    let b = t.rsplit(['/', '\\']).next().unwrap_or("");
    if b.len() == 2 && b.ends_with(':') && t.len() == 2 { return String::new(); }
    b.to_string()
}

// ---------- datas ----------
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// `Date.parse` para o formato ISO 8601 (o que o Claude Code grava). Sem fuso = hora local, como o JS.
pub fn parse_date(s: &str) -> Option<f64> {
    let b = s.trim().as_bytes();
    let num = |from: usize, len: usize| -> Option<i64> {
        let part = b.get(from..from + len)?;
        if !part.iter().all(|c| c.is_ascii_digit()) { return None; }
        std::str::from_utf8(part).ok()?.parse().ok()
    };
    let y = num(0, 4)?;
    let (mut mo, mut d) = (1, 1);
    let mut i = 4;
    if b.get(i) == Some(&b'-') {
        mo = num(5, 2)?;
        i = 7;
        if b.get(i) == Some(&b'-') { d = num(8, 2)?; i = 10; }
    }
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) { return None; }
    let (mut h, mut mi, mut sec, mut ms) = (0i64, 0i64, 0i64, 0f64);
    let mut has_time = false;
    let mut offset: Option<i64> = None; // minutos
    if i < b.len() && (b[i] == b'T' || b[i] == b't' || b[i] == b' ') {
        has_time = true;
        h = num(i + 1, 2)?;
        if b.get(i + 3) != Some(&b':') { return None; }
        mi = num(i + 4, 2)?;
        i += 6;
        if b.get(i) == Some(&b':') {
            sec = num(i + 1, 2)?;
            i += 3;
            if b.get(i) == Some(&b'.') || b.get(i) == Some(&b',') {
                i += 1;
                let st = i;
                while i < b.len() && b[i].is_ascii_digit() { i += 1; }
                if i == st { return None; }
                let digits = std::str::from_utf8(&b[st..i.min(st + 3)]).ok()?;
                let mut v: f64 = digits.parse().ok()?;
                for _ in digits.len()..3 { v *= 10.0; }
                ms = v;
            }
        }
        if h > 24 || mi > 59 || sec > 59 { return None; }
        match b.get(i) {
            Some(b'Z') | Some(b'z') => { offset = Some(0); i += 1; }
            Some(&c) if c == b'+' || c == b'-' => {
                let oh = num(i + 1, 2)?;
                let (om, adv) = if b.get(i + 3) == Some(&b':') { (num(i + 4, 2)?, 6) } else { (num(i + 3, 2).unwrap_or(0), if num(i + 3, 2).is_some() { 5 } else { 3 }) };
                let sign = if c == b'-' { -1 } else { 1 };
                offset = Some(sign * (oh * 60 + om));
                i += adv;
            }
            _ => {}
        }
    }
    if i != b.len() { return None; }
    let days = days_from_civil(y, mo, d);
    let utc = ((days * 24 + h) * 60 + mi) * 60_000 + sec * 1000;
    let mut t = utc as f64 + ms;
    match offset {
        Some(o) => t -= (o * 60_000) as f64,
        None if has_time => t -= local_offset_min(t) as f64 * 60_000.0,
        None => {}
    }
    Some(t)
}

/// Partes da data/hora local: (ano, mês, dia, dia da semana 0=domingo, hora, minuto).
#[cfg(windows)]
pub fn local_parts(ms: f64) -> (i32, u32, u32, u32, u32, u32) {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    let ft100 = (ms.floor() as i64 + 11_644_473_600_000) * 10_000;
    let ft = FILETIME { dwLowDateTime: ft100 as u32, dwHighDateTime: (ft100 >> 32) as u32 };
    unsafe {
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut loc: SYSTEMTIME = std::mem::zeroed();
        if FileTimeToSystemTime(&ft, &mut utc) == 0 || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut loc) == 0 {
            return utc_parts(ms);
        }
        (loc.wYear as i32, loc.wMonth as u32, loc.wDay as u32, loc.wDayOfWeek as u32, loc.wHour as u32, loc.wMinute as u32)
    }
}

#[cfg(not(windows))]
pub fn local_parts(ms: f64) -> (i32, u32, u32, u32, u32, u32) {
    utc_parts(ms)
}

fn utc_parts(ms: f64) -> (i32, u32, u32, u32, u32, u32) {
    let total_min = (ms / 60_000.0).floor() as i64;
    let days = total_min.div_euclid(1440);
    let mins = total_min.rem_euclid(1440);
    // civil_from_days
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    let wday = (days + 4).rem_euclid(7);
    (y as i32, m as u32, d as u32, wday as u32, (mins / 60) as u32, (mins % 60) as u32)
}

/// Diferença local - UTC em minutos no instante dado.
pub fn local_offset_min(ms: f64) -> i64 {
    let (y, mo, d, _, h, mi) = local_parts(ms);
    let local = (days_from_civil(y as i64, mo as i64, d as i64) * 24 + h as i64) * 60 + mi as i64;
    let utc = (ms / 60_000.0).floor() as i64;
    local - utc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn datas_iso() {
        assert_eq!(parse_date("2026-01-01T00:00:00.123456+00:00"), Some(1767225600123.0));
        assert_eq!(parse_date("2026-01-01T00:00:00.123Z"), Some(1767225600123.0));
        assert_eq!(parse_date("2026-01-01T03:00:00-03:00"), Some(1767247200000.0));
        assert_eq!(parse_date("2026-01-01"), Some(1767225600000.0));
        assert_eq!(parse_date("lixo"), None);
        assert_eq!(utc_parts(1767225600123.0), (2026, 1, 1, 4, 0, 0));
    }

    #[test]
    fn utf16_e_numeros() {
        assert_eq!(slice16("a😀b", 2), "a");
        assert_eq!(slice16("a😀b", 3), "a😀");
        assert_eq!(len16("a😀b"), 4);
        assert_eq!(jnum(45.0), Value::from(45));
        assert_eq!(jnum(f64::NAN), Value::Null);
        assert_eq!(number(&Value::from(" 12 ")), 12.0);
        assert!(number(&Value::from("abc")).is_nan());
        assert_eq!(basename("C:\\x\\proj\\"), "proj");
        assert_eq!(squash_ws("  a \n\t b  "), "a b");
    }
}
