//! Identifica com IA os assuntos tratados numa fase da sessão (prompts desde o
//! último /compact), para o /compact guardar todos eles no resumo (igual a lib/topics.js).
//! Usa o próprio Claude Code em modo headless (claude -p, Haiku): mesma conta do
//! usuário, sem ferramentas, sem MCP, sem gravar sessão e sem disparar hooks
//! (senão o monitor mostraria um card dessa consulta).
use crate::js;
use crate::transcript::PhasePrompt;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn no_window(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Caminho do claude CLI (procura uma vez só).
pub fn find_claude() -> Option<PathBuf> {
    static BIN: OnceLock<Option<PathBuf>> = OnceLock::new();
    BIN.get_or_init(|| {
        let exe = if cfg!(windows) { "claude.exe" } else { "claude" };
        let local = crate::shared::home_dir().join(".local").join("bin").join(exe);
        if local.exists() { return Some(local); }
        let finder = if cfg!(windows) { "where" } else { "which" };
        let out = no_window(Command::new(finder).arg("claude")).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        if !out.status.success() { return None; }
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let lines: Vec<&str> = text.split(['\r', '\n']).filter(|l| !l.is_empty()).collect();
        let ends = |l: &&str, ext: &str| l.to_lowercase().ends_with(ext);
        lines.iter().find(|l| ends(l, ".exe")).or_else(|| lines.iter().find(|l| ends(l, ".cmd"))).or(lines.first()).map(PathBuf::from)
    })
    .clone()
}

pub fn build_prompt(prompts: &[PhasePrompt]) -> String {
    // os mais recentes cabem inteiros; os antigos são encurtados
    let mut items: Vec<String> = prompts.iter().enumerate().map(|(i, p)| format!("{}. {}", i + 1, js::slice16(&p.text, 600))).collect();
    let mut body = items.join("\n");
    while js::len16(&body) > 12000 && items.len() > 1 {
        items.remove(0);
        body = items.join("\n");
    }
    [
        "Abaixo estão, em ordem, os pedidos que um usuário fez numa sessão de programação com o Claude Code.",
        "Identifique TODOS os assuntos (tarefas ou temas) distintos tratados. Junte pedidos sobre a mesma coisa;",
        "confirmações curtas (\"sim\", \"instala\", \"ok\") pertencem ao assunto anterior e não viram assunto.",
        "Responda SOMENTE com um array JSON de strings em português, cada uma com até 10 palavras,",
        "na ordem em que surgiram, no máximo 8 itens. Nada antes nem depois do array.",
        "",
        "<pedidos>",
        &body,
        "</pedidos>",
    ]
    .join("\n")
}

/// Lista de assuntos na resposta (o primeiro "[" até o último "]").
pub fn parse_topics(out: &str) -> Option<Vec<String>> {
    let a = out.find('[')?;
    let b = out.rfind(']')?;
    if b < a { return None; }
    let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&out[a..=b]) else { return None };
    let list: Vec<String> = arr.iter().filter_map(|x| x.as_str()).map(js::squash_ws).filter(|s| !s.is_empty()).take(8).collect();
    if list.is_empty() { None } else { Some(list) }
}

/// sessão -> (nº de prompts, assuntos)
fn cache() -> &'static Mutex<HashMap<String, (usize, Vec<String>)>> {
    static C: OnceLock<Mutex<HashMap<String, (usize, Vec<String>)>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Roda `claude -p` com os prompts da fase. Devolve (assuntos, erro).
/// Bloqueante (até `timeout`): chame numa thread.
pub fn identify_topics(session_id: &str, prompts: &[PhasePrompt], timeout: Duration) -> (Option<Vec<String>>, Option<String>) {
    if prompts.is_empty() { return (None, Some("sem prompts nesta fase".into())); }
    if let Some((n, t)) = cache().lock().ok().and_then(|c| c.get(session_id).cloned()) {
        if n == prompts.len() { return (Some(t), None); }
    }
    let Some(bin) = find_claude() else { return (None, Some("claude CLI não encontrado".into())) };
    let tmp = std::env::temp_dir();
    let settings = tmp.join("claude-monitor-topics-settings.json");
    let _ = std::fs::write(&settings, r#"{"disableAllHooks":true}"#);
    let settings_s = settings.to_string_lossy().into_owned();
    let args: Vec<&str> = vec![
        "-p", "--model", "haiku", "--output-format", "text",
        "--tools", "", "--strict-mcp-config", "--no-session-persistence",
        "--settings", &settings_s,
    ];
    let mut cmd = Command::new(&bin);
    // .cmd: o Rust já chama pelo cmd.exe (o shell: true do JS)
    no_window(cmd.args(&args).current_dir(&tmp).env("CLAUDE_MONITOR_SKIP", "1"))
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return (None, Some(format!("spawn {} {}", bin.display(), e))),
    };
    let prompt = build_prompt(prompts);
    let mut stdin = child.stdin.take();
    let w = std::thread::spawn(move || {
        if let Some(s) = stdin.as_mut() { let _ = s.write_all(prompt.as_bytes()); }
        drop(stdin);
    });
    let pipe = |r: Option<Box<dyn Read + Send>>| std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = r { let _ = r.by_ref().take(1 << 20).read_to_end(&mut buf); }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let out_t = pipe(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let err_t = pipe(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let start = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if start.elapsed() >= timeout => {
                let _ = child.kill();
                timed_out = true;
                break child.wait().ok();
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => break None,
        }
    };
    let _ = w.join();
    let stdout = out_t.join().unwrap_or_default();
    let stderr = err_t.join().unwrap_or_default();
    let topics = parse_topics(&stdout);
    if let Some(t) = &topics {
        if let Ok(mut c) = cache().lock() { c.insert(session_id.to_string(), (prompts.len(), t.clone())); }
        return (topics, None);
    }
    let failed = timed_out || !status.map(|s| s.success()).unwrap_or(false);
    let err = if failed {
        // mesma mensagem do execFile do Node
        format!("Command failed: {} {}\n{}", bin.display(), args.join(" "), stderr)
    } else {
        let s = if !stderr.is_empty() { stderr } else { stdout };
        let s = js::slice16(&s, 200);
        if s.is_empty() { "resposta sem lista".into() } else { s }
    };
    (None, Some(err))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_a_lista_de_assuntos() {
        assert_eq!(parse_topics("Claro!\n[\"Login  quebrado\", 3, \" \", \"Deploy\"]\nfim"), Some(vec!["Login quebrado".into(), "Deploy".into()]));
        assert_eq!(parse_topics("sem lista"), None);
        assert_eq!(parse_topics("[]"), None);
        assert_eq!(parse_topics("[\"a\"] e [\"b\"]"), None); // do primeiro [ ao último ]: JSON inválido
        assert_eq!(parse_topics("{\"x\": [1]}"), None);
        let many: Vec<String> = (0..12).map(|i| format!("\"t{i}\"")).collect();
        assert_eq!(parse_topics(&format!("[{}]", many.join(","))).unwrap().len(), 8);
    }

    #[test]
    fn monta_o_prompt() {
        let ps = vec![PhasePrompt { t: 0.0, text: "a".repeat(700) }, PhasePrompt { t: 0.0, text: "b".into() }];
        let p = build_prompt(&ps);
        assert!(p.contains(&format!("1. {}\n2. b\n</pedidos>", "a".repeat(600))));
        let many: Vec<PhasePrompt> = (0..30).map(|_| PhasePrompt { t: 0.0, text: "x".repeat(600) }).collect();
        let p = build_prompt(&many);
        assert!(!p.contains("\n1. ") && p.contains("\n30. "));
    }
}
