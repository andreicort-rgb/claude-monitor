//! Atualização pelas releases do GitHub (latest.json e instalador assinados com a chave do app).
//! Procura ao abrir e a cada hora, baixa em segundo plano e deixa pronta; com "Atualizar sozinho",
//! instala quando o painel não está em uso (sem pergunta pendente, sem o mouse em cima).
use crate::state::{self as st, b, lock};
use crate::win;
use serde_json::json;
use std::sync::Mutex;
use std::time::Duration;

enum Ready {
    /// baixado pela rede do Windows: instalador já conferido pela assinatura
    Arquivo(std::path::PathBuf),
}
static READY: Mutex<Option<Ready>> = Mutex::new(None);

fn set(patch: serde_json::Value) {
    {
        let mut s = lock();
        if let (Some(u), serde_json::Value::Object(p)) = (s.update.as_object_mut(), patch) { for (k, v) in p { u.insert(k, v); } }
    }
    crate::tray::refresh();
    crate::cmds::notify_settings();
    crate::tick::schedule();
}

pub fn init() {
    if cfg!(debug_assertions) { set(json!({ "status": "dev" })); return; }
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(15));
        loop {
            check();
            std::thread::sleep(Duration::from_secs(3600));
        }
    });
    // instala sozinho num momento em que o painel não está em uso
    std::thread::spawn(|| loop {
        std::thread::sleep(Duration::from_secs(20));
        let (auto, ready) = { let s = lock(); (b(&s.cfg, "autoUpdate"), s.update["status"] == "ready") };
        if !auto || !ready || !idle() { continue; }
        let v = lock().update["version"].as_str().unwrap_or("").to_string();
        crate::tick::notify(&format!("update-auto-{v}"), "Claude Monitor atualizando", &format!("Instalando a versão {v}; o monitor volta sozinho em instantes."), 0);
        std::thread::sleep(Duration::from_millis(1500));
        install();
    });
}

fn idle() -> bool {
    let s = lock();
    if s.drag.is_some() || s.sliding { return false; }
    if s.last_state.as_ref().and_then(|v| v["pending"].as_array()).map_or(0, |a| a.len()) > 0 { return false; }
    drop(s);
    if let (Some(w), Ok(p)) = (win::main_win(), st::ctx().app.cursor_position()) {
        if w.is_visible().unwrap_or(false) {
            let r = win::win_rect(&w);
            if p.x >= r.x - 20.0 && p.x < r.x + r.w + 20.0 && p.y >= r.y - 20.0 && p.y < r.y + r.h + 20.0 { return false; }
        }
    }
    true
}

pub fn check() {
    if cfg!(debug_assertions) { return; }
    let status = lock().update["status"].as_str().unwrap_or("").to_string();
    if status == "downloading" || status == "ready" || status == "checking" { return; }
    // sempre pela rede do Windows, com o proxy das Configurações e o login do Windows (NTLM):
    // o atualizador do Tauri não autentica no proxy da empresa e falhava no download do GitHub
    std::thread::spawn(|| {
        set(json!({ "status": "checking", "error": null }));
        if let Err(e) = fallback_check() {
            set(json!({ "status": "error", "error": short(&e), "checkedAt": monitor_core::shared::now_ms() }));
        }
    });
}
fn b_auto() -> bool { b(&lock().cfg, "autoUpdate") }
fn short(s: &str) -> String { s.lines().next().unwrap_or("").chars().take(160).collect() }

/// Instala a versão baixada (o instalador fecha o monitor e abre a versão nova)
pub fn install() {
    let Some(ready) = READY.lock().unwrap().take() else { return };
    match ready {
        Ready::Arquivo(path) => {
            // o instalador começa depois que o monitor fechar; --updated faz ele abrir a versão nova no fim
            // (PowerShell com o comando codificado: o cmd não entende as aspas escapadas pelo Rust)
            // espera o monitor (e o WebView2 dele) fechar de verdade: com os arquivos em uso a
            // instalação falha em silêncio no modo passivo
            let script = format!(
                "Wait-Process -Id {pid} -Timeout 30 -ErrorAction SilentlyContinue; \
                 $t = (Get-Date).AddSeconds(20); while ((Get-Process msedgewebview2 -ErrorAction SilentlyContinue | Where-Object {{ $_.Path -and (Get-CimInstance Win32_Process -Filter \"ProcessId=$($_.Id)\").CommandLine -match 'local.claude-monitor' }}) -and (Get-Date) -lt $t) {{ Start-Sleep -Milliseconds 300 }}; \
                 Start-Sleep -Seconds 1; \
                 $p = Start-Process -FilePath '{file}' -ArgumentList '/UPDATE','/P','--updated' -PassThru; $p.WaitForExit(); \
                 'instalador saiu com ' + $p.ExitCode",
                pid = std::process::id(),
                file = path.display().to_string().replace('\'', "''"));
            match run_ps_detached(&script) {
                Ok(_) => st::ctx().app.exit(0),
                Err(e) => set(json!({ "status": "error", "error": short(&e) })),
            }
        }
    }
}

// ---------- reserva: rede do Windows ----------

/// Baixa pela rede do Windows (.NET): proxy do sistema (inclusive detecção automática/PAC) e as
/// credenciais do usuário, como o navegador. Com destino, grava o arquivo; sem, devolve o texto.
fn encode_ps(script: &str) -> String {
    use base64::Engine;
    let utf16: Vec<u8> = script.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
    base64::engine::general_purpose::STANDARD.encode(utf16)
}
/// Roda um script PowerShell que continua depois que o monitor fecha. É criado pelo WMI
/// (Win32_Process.Create): não é filho do monitor nem fica no job dele, que mataria o processo
/// junto com o app. Registra o que fez em %TEMP%\claude-monitor-update\instalar.log.
fn run_ps_detached(script: &str) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let log = std::env::temp_dir().join("claude-monitor-update").join("instalar.log");
    let log = log.to_string_lossy().replace('\'', "''");
    let inner = format!("try {{ (Get-Date).ToString('s') + ' iniciando' | Out-File -Append -Encoding utf8 '{log}'; $o = & {{ {script} }} | Out-String; ((Get-Date).ToString('s') + ' ' + $o.Trim()) | Out-File -Append -Encoding utf8 '{log}' }} catch {{ 'erro: ' + $_ | Out-File -Append -Encoding utf8 '{log}' }}");
    let cmdline = format!("powershell.exe -NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -EncodedCommand {}", encode_ps(&inner));
    let outer = format!("$r = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{{ CommandLine = '{cmdline}' }}; if ($r.ReturnValue -ne 0) {{ throw \"Win32_Process.Create: $($r.ReturnValue)\" }}");
    let out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &encode_ps(&outer)])
        .creation_flags(0x0800_0000)
        .output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(err.lines().find(|l| !l.trim().is_empty()).unwrap_or("não deu para iniciar o instalador").trim().to_string());
    }
    Ok(())
}

fn win_get(url: &str, dest: Option<&std::path::Path>) -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    let q = |s: &str| s.replace('\'', "''");
    let action = match dest {
        Some(d) => format!("$w.DownloadFile('{}', '{}'); 'ok'", q(url), q(&d.to_string_lossy())),
        None => format!("$w.DownloadString('{}')", q(url)),
    };
    // proxy: manual (endereço e porta das Configurações), windows (o do sistema) ou nenhum;
    // autentica com o login do Windows (NTLM/Kerberos), sem pedir senha
    let cfg = lock().cfg.clone();
    let proxy = match st::st(&cfg, "proxyMode", "manual") {
        "none" => "$p=New-Object Net.WebProxy".to_string(),
        "windows" => "$p=[Net.WebRequest]::GetSystemWebProxy()".to_string(),
        _ => format!("$p=New-Object Net.WebProxy('http://{}:{}')", q(st::st(&cfg, "proxyHost", "192.168.15.250")), st::f(&cfg, "proxyPort", 3128.0) as u32),
    };
    let script = format!(
        "$ErrorActionPreference='Stop'; [Net.ServicePointManager]::SecurityProtocol=[Net.SecurityProtocolType]::Tls12; \
         {proxy}; $p.Credentials=[Net.CredentialCache]::DefaultNetworkCredentials; \
         $w=New-Object Net.WebClient; $w.Proxy=$p; $w.Headers.Add('User-Agent','claude-monitor'); \
         [Console]::OutputEncoding=[Text.Encoding]::UTF8; {action}");
    let enc = encode_ps(&script);
    let out = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &enc])
        .creation_flags(0x0800_0000)
        .output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(err.lines().find(|l| !l.trim().is_empty()).unwrap_or("falhou").trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn ver(v: &str) -> Vec<u64> { v.trim_start_matches('v').split(['.', '-']).map(|x| x.parse().unwrap_or(0)).collect() }

fn updater_conf() -> serde_json::Value {
    st::ctx().app.config().plugins.0.get("updater").cloned().unwrap_or(json!({}))
}

/// Confere a assinatura (minisign) do instalador com a chave pública do app
fn verify(bytes: &[u8], signature_b64: &str) -> Result<(), String> {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    let pk_txt = String::from_utf8(b64.decode(updater_conf()["pubkey"].as_str().unwrap_or("")).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let sig_txt = String::from_utf8(b64.decode(signature_b64.trim()).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let pk = minisign_verify::PublicKey::decode(&pk_txt).map_err(|e| format!("chave: {e}"))?;
    let sig = minisign_verify::Signature::decode(&sig_txt).map_err(|e| format!("assinatura: {e}"))?;
    pk.verify(bytes, &sig, false).map_err(|_| "assinatura do pacote não confere".to_string())
}

fn fallback_check() -> Result<(), String> {
    let conf = updater_conf();
    let endpoint = conf["endpoints"][0].as_str().ok_or("sem endpoint")?.to_string();
    let txt = win_get(&endpoint, None)?;
    let j: serde_json::Value = serde_json::from_str(&txt).map_err(|e| format!("latest.json: {e}"))?;
    let version = j["version"].as_str().unwrap_or("").to_string();
    // teste: CLAUDE_MONITOR_FINGIR_VERSAO faz o app se achar numa versão antiga
    let current = std::env::var("CLAUDE_MONITOR_FINGIR_VERSAO").unwrap_or_else(|_| st::ctx().app.package_info().version.to_string());
    if ver(&version) <= ver(&current) { set(json!({ "status": "none", "error": null, "checkedAt": monitor_core::shared::now_ms() })); return Ok(()); }
    let p = &j["platforms"]["windows-x86_64"];
    let (url, sig) = (p["url"].as_str().ok_or("sem url")?, p["signature"].as_str().ok_or("sem assinatura")?);
    set(json!({ "status": "downloading", "version": version, "percent": 0, "error": null }));
    let dir = std::env::temp_dir().join("claude-monitor-update");
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join(format!("ClaudeMonitor-Setup-{version}.exe"));
    win_get(url, Some(&file))?;
    let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
    if let Err(e) = verify(&bytes, sig) { let _ = std::fs::remove_file(&file); return Err(e); }
    *READY.lock().unwrap() = Some(Ready::Arquivo(file));
    set(json!({ "status": "ready", "percent": 100, "checkedAt": monitor_core::shared::now_ms() }));
    if !b_auto() { crate::tick::notify(&format!("update-{version}"), &format!("Claude Monitor {version} pronto"), "Clique em \"Atualizar\" no painel para reiniciar já na versão nova.", 0); }
    Ok(())
}

#[tauri::command]
pub async fn update_check() -> serde_json::Value { check(); lock().update.clone() }
#[tauri::command]
pub async fn update_install() -> bool { std::thread::spawn(install); true }
