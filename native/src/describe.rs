//! Descrição curta do que o Claude está fazendo (igual a lib/describe.js).
use serde_json::Value;

pub fn trunc(s: &str, n: usize) -> String {
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > n {
        let mut out: String = s.chars().take(n.saturating_sub(1)).collect();
        out.push('…');
        out
    } else {
        s
    }
}

fn base(p: Option<&str>) -> String {
    match p {
        Some(p) if !p.is_empty() => p.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("").to_string(),
        _ => String::new(),
    }
}

fn s<'a>(t: &'a Value, k: &str) -> Option<&'a str> {
    t.get(k).and_then(|v| v.as_str())
}

fn val(t: &Value, k: &str) -> String {
    match t.get(k) {
        Some(Value::String(x)) => x.clone(),
        Some(Value::Null) | None => String::new(),
        Some(v) => v.to_string(),
    }
}

pub fn describe_tool(name: &str, t: &Value) -> String {
    let or = |a: &str, b: &str| {
        let x = val(t, a);
        if x.is_empty() { val(t, b) } else { x }
    };
    match name {
        "Bash" | "PowerShell" => format!("{}: {}", name, trunc(&or("description", "command"), 60)),
        "Read" => format!("Lendo {}", base(s(t, "file_path"))),
        "Edit" | "MultiEdit" => format!("Editando {}", base(s(t, "file_path"))),
        "Write" => format!("Escrevendo {}", base(s(t, "file_path"))),
        "NotebookEdit" => format!("Editando notebook {}", base(s(t, "notebook_path"))),
        "Grep" => format!("Buscando \"{}\"", trunc(&val(t, "pattern"), 40)),
        "Glob" => format!("Procurando arquivos {}", trunc(&val(t, "pattern"), 40)),
        "WebFetch" => "Lendo página web".to_string(),
        "WebSearch" => format!("Pesquisando: {}", trunc(&val(t, "query"), 50)),
        "Task" | "Agent" => format!("Subagente: {}", trunc(&or("description", "subagent_type"), 50)),
        "AskUserQuestion" => "Fazendo uma pergunta para você".to_string(),
        "Skill" => format!("Skill {}", trunc(&val(t, "skill"), 40)),
        _ if name.starts_with("mcp__") => {
            let parts: Vec<&str> = name.split("__").collect();
            format!("MCP {} › {}", trunc(parts.get(1).copied().unwrap_or(""), 25), parts.get(2..).map(|p| p.join("__")).unwrap_or_default())
        }
        _ => format!("Usando {}", name),
    }
}
