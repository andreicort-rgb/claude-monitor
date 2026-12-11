# Claude Monitor

Painel lateral discreto (Electron) para acompanhar o consumo do Claude Code.

**Download:** [instalador para Windows (.exe)](https://github.com/andreicort-rgb/claude-monitor/releases/latest). A partir da 2.4.0 os hooks são um executável nativo (Rust, pasta `native/`): não precisa mais do Node.js, e cada chamada de hook leva ~30 ms em vez de ~80 ms. Ao atualizar, o monitor troca sozinho os hooks em Node pelo executável (com backup do settings.json).

- **Gauges de 5 h e da semana** em %, de verde a vermelho, com hora (e dia) do reset.
- **Sessões abertas**, cada uma com:
  - status: **Trabalhando**, **Pronto** (terminou o que você pediu), **Precisa de você** (pergunta ou aprovação), **Sem limite** (parou por falta de limite, com a hora em que volta), **Ociosa**, **Parada?** (sem sinal há 15 min) e **Erro**;
  - o que o Claude está fazendo agora, versão do Claude Code e modelo;
  - contexto usado (barra com marcas em 60% e 80%), tokens/min dos últimos 5 min, saída, total e gráfico dos últimos 30 min;
  - botões **/compact** e **/clear**: o /compact usa a IA (`claude -p` com Haiku, na sua conta, sem ferramentas e sem hooks) para listar todos os assuntos tratados desde o último /compact e envia `/compact Fase concluída. Assuntos tratados: A; B; C...`, para o resumo guardar todos eles. Se a IA não responder, a lista sai dos próprios prompts. Em sessões do VS Code, o monitor foca a sessão pelo link da extensão e digita o comando com Enter (só se o VS Code estiver na frente; senão copia o comando). No app desktop e no terminal o botão copia o comando para colar;
  - **×** para fechar o card (ele volta se a sessão receber um pedido novo);
  - chave **retomar**: se a resposta parar por falta de limite, digita `continue` na sessão do VS Code logo depois do reset (desligada por padrão);
  - chave **autoaprovar** por sessão (ligada por padrão; a chave "auto padrão" vale para sessões novas).
- **Modal de perguntas**: quando o Claude usa uma pergunta de múltipla escolha, ela aparece no painel e você responde ali. "Responder no Claude" devolve a pergunta para a janela do Claude.
- **Modal de aprovação** quando a autoaprovação está desligada ou o comando casa com uma regra de proteção.
- Botões: configurações (engrenagem), sempre visível (alfinete), trocar de posição (direita → esquerda → topo → inferior), recolher (modo mini), esconder (fica na bandeja).
- **Posição Topo e Inferior**: o modo mini vira uma faixa horizontal no centro da borda e o painel mostra os cards lado a lado.
- **Ocultar automaticamente**: fica no modo mini e o painel desliza para fora da borda ao passar o mouse (só com "Grudar nas bordas").
- **Modo mini: Mini ou Escondido na borda**: no modo escondido fica só uma tira fina na borda da tela; encoste o mouse nela (ou na barra de tarefas logo abaixo, na posição Inferior) para abrir o painel, que se esconde de novo quando o mouse sai.
- **Várias contas do Claude**: cada conta do Claude Code usa uma pasta de configuração própria (`CLAUDE_CONFIG_DIR`, ex.: o VS Code numa conta e o VSCodium em outra). Em Configurações → Contas do Claude, adicione a pasta da outra conta: o painel mostra os medidores de 5 h e da semana de cada conta, os cards ganham o nome da conta e os hooks são instalados no `settings.json` de cada uma. O editor de cada sessão (VS Code, VSCodium ou VS Code Insiders) é descoberto sozinho pelo processo que abriu o Claude e vale para o clique no card, /compact, /clear e retomar; o editor escolhido na conta fica de reserva.
- **Bandeja**: clique abre o mini (já na frente das outras janelas, mesmo sem "sempre visível"), o segundo clique expande e o terceiro esconde; se o painel estiver atrás de outra janela, o clique só o traz para a frente. Duplo clique abre o painel completo.
- **Grudar nas bordas** desligado: arraste o painel e o modo mini para onde quiser; cada um lembra a posição.
- **Som** quando uma sessão termina de responder: 12 opções (Sino, Gota, Acorde, Marimba, Harpa, Tigela…), com volume.
- **Configurações** numa janela própria (engrenagem ou menu da bandeja); as mudanças valem na hora.
- **Limites estimados** quando a API de uso pede pausa (429): parte da última leitura e soma os tokens gastos nos transcripts desde então (aparece com ≈).
- **Arrastar**: grudado, o mini desliza pela borda e pode ir para outro monitor; solto, painel e mini vão para qualquer lugar. Botão de grudar/soltar ao lado da engrenagem.
- **Temas**: 16 temas, de Preto (padrão) a Claro e Areia.
- **Cards configuráveis**: escolha se mostra o "Agora", contexto, tokens, gráfico, botões e rodapé; versão, modelo e esforço ficam num "?" que abre ao passar o mouse.
- **Atualização automática**: procura versões novas nas releases do GitHub a cada hora, baixa e instala sozinho quando o painel não está em uso (dá para desligar e atualizar pelo botão).
- **Clique no card** abre a sessão no VS Code.
- Notificações do Windows para pedidos novos, contexto crítico, consumo alto e limite acima de 80%.
- Selo ⚡ do effort HIGH/XHIGH no Opus com brilho lento e discreto.

## Instalador (.exe)

```powershell
npm run dist
```

Precisa do Rust (https://rustup.rs; a toolchain `stable-x86_64-pc-windows-gnu` basta, sem Visual Studio): o `npm run dist` compila antes o hook nativo (`native/`, `npm run build:native`) e o coloca em `resources/native/`. O app copia o executável para `~/.claude-monitor/bin/claude-monitor-hook-<versão>.exe` e os hooks apontam para essa cópia, para a atualização nunca esbarrar num executável em uso. Diagnóstico: com `CLAUDE_MONITOR_HOOK_LOG=<arquivo>` o executável anota cada chamada.

Gera `dist\ClaudeMonitor-Setup-<versão>.exe`. O instalador é por usuário (sem pedir admin), deixa escolher a pasta, cria os atalhos na área de trabalho e no menu Iniciar e abre o monitor no fim. Na primeira vez que o monitor abre, ele já liga o início com o Windows e pergunta se pode registrar os hooks. Pelo menu da bandeja dá para instalar, reinstalar ou remover os hooks e ligar/desligar a inicialização. Os hooks rodam com o Node.js do sistema. O desinstalador remove os hooks e a inicialização. Atualizar instalando por cima mantém os dois.

O .exe não é assinado, então o Windows SmartScreen pode avisar na primeira execução ("Mais informações" → "Executar assim mesmo").

## Sessões fechadas

O hook guarda o processo do Claude de cada sessão. Se ele some (aba do VS Code ou terminal fechado sem "sessão encerrada"), o card sai na hora. No app desktop o processo pode dormir com a sessão ainda aberta, então lá o card sai pelo SessionEnd ou depois de 4 h sem atividade.

## Setup sem instalador (pasta do projeto)

```powershell
npm run setup
```

Instala o Electron se faltar, gera o ícone, cria os atalhos na área de trabalho e no menu Iniciar e coloca o monitor na inicialização do Windows. Opções do `setup.ps1`: `-NoStartup`, `-Hooks` (também registra os hooks), `-Start` (abre no fim) e `-Uninstall` (remove os atalhos). A inicialização também liga e desliga pelo menu do ícone na bandeja ("Iniciar com o Windows").

## Limite da API de uso (HTTP 429)

O endpoint de uso limita consultas por login. Se outros apps (Clawd, BurnClaw, WhereMyTokens…) também consultam, o limite é dividido. O monitor consulta a cada 5 min. Quando recebe 429, ele espera (respeita o `Retry-After` ou aumenta a pausa de 5 até 60 min) e continua mostrando o último valor bom, com a idade. Esse valor fica salvo em `~/.claude-monitor/usage-cache.json`.

## Como rodar manualmente

```powershell
npm install
```

```powershell
npm run install-hooks
```

```powershell
npm start
```

Depois de instalar os hooks, abra uma sessão nova do Claude Code para eles valerem.

## De onde vêm os dados

| Dado | Fonte |
|---|---|
| % de 5 h e semana | statusline do Claude Code (CLI) ou, no app desktop, o endpoint de uso que o `/usage` consulta, com o token local de `~/.claude/.credentials.json` (só leitura, a cada 3 min; desligue com `"usageApi": false`) |
| Status, atividade, perguntas, aprovações | hooks em `hooks/monitor-hook.js` |
| Tokens, contexto, versão, modelo, título | transcripts em `~/.claude/projects/*/*.jsonl` |
| Status e "Agora:" em tempo real | o sinal mais recente entre o hook e o transcript (ferramenta chamada, resultado, fim da resposta) |

O painel é avisado na hora em que um hook ou transcript muda (sem esperar ciclo), com no máximo 4 atualizações por segundo.

O estado fica em `~/.claude-monitor/` (`config.json`, `sessions/`, `pending/`, `answers/`).

## Autoaprovação e proteção

A autoaprovação aprova toda permissão da sessão, **exceto** quando a ferramenta e a entrada casam com algum regex de `autoApproveExclude` no `~/.claude-monitor/config.json`. O padrão já protege `rm -rf`, `Remove-Item -Recurse`, `git push --force`, `git reset --hard`, `git clean -f`, qualquer coisa com `RDB<n>`, `DROP TABLE` e `global_kill`. Esses casos vão para o modal.

Se o monitor estiver fechado, nada muda: as perguntas e aprovações seguem o fluxo normal do Claude.

## Configuração (`~/.claude-monitor/config.json`)

```json
{
  "autoApprove": true,
  "autoApproveExclude": ["rm\\s+-[a-z]*r[a-z]*f", "RDB\\d"],
  "questionsInMonitor": true,
  "permissionsInMonitor": true,
  "questionTimeoutSec": 600,
  "permissionTimeoutSec": 300,
  "usageApi": true,
  "activeWindowMin": 240,
  "contextWindow": 400000,
  "alerts": { "notify": true, "contextWarnPct": 60, "contextCritPct": 80, "burnTokensPerMin": 60000, "limitWarnPct": 80 }
}
```

A barra de contexto usa uma janela fixa de 400k (`contextWindow`). Para trocar: menu do ícone na bandeja → **Janela de contexto** (200k, 400k, 1M ou Automático). Com `0`, o monitor volta ao automático: 200k, trocando para 1M quando o uso passa de 200k.

## Convivência com Clawd e BurnClaw

O instalador não mexe nos hooks de outros apps. Se mais de um app segurar o `PermissionRequest` ao mesmo tempo, quem responder primeiro decide. Se houver conflito, desligue a parte de aprovação em um deles (`"permissionsInMonitor": false` e `"questionsInMonitor": false` aqui).

## Desinstalar

```powershell
npm run uninstall-hooks
```

## Versão 3 (Tauri, em migração)

A pasta `tauri/` tem o monitor reescrito em Rust com [Tauri 2](https://tauri.app): a mesma interface (`renderer/`, que roda nos dois apps pela ponte `renderer/bridge.js`) com o "main" em Rust (`tauri/src-tauri/src`) e o núcleo compartilhado com os hooks (`native/`, biblioteca `monitor_core`: configuração, contas, coletor, transcripts, API de uso, hooks e statusline). O app Electron continua funcionando até a versão Tauri chegar ao mesmo nível.

| | Electron (2.x) | Tauri (3.x) |
|---|---|---|
| Instalador | ~100 MB | ~5 MB (+ WebView2, já presente no Windows 10/11) |
| Hooks | executável nativo desde a 2.4.0 | executável nativo |
| Atualização | electron-updater (`latest.yml`) | tauri-plugin-updater (`latest.json`, assinado) |

**Pré-requisitos para compilar:** Rust (`rustup`), Visual Studio Build Tools com C++ (MSVC) e Node.js só para o CLI do Tauri. A pasta `tauri/src-tauri` fixa a toolchain MSVC (`rust-toolchain.toml`).

```powershell
cd tauri; npm install; npx tauri dev
```

```powershell
$env:TAURI_SIGNING_PRIVATE_KEY = Get-Content -Raw "$HOME\.tauri\claude-monitor.key"; cd tauri; npx tauri build
```

O instalador sai em `tauri\src-tauri\target\release\bundle\nsis\`, com o `.sig` da atualização. A chave privada (`~/.tauri/claude-monitor.key`) fica fora do repositório: guarde um backup, porque sem ela os apps instalados não aceitam atualizações novas.

**Saída da versão Electron:** a release 3.0.0 leva também um `latest.yml` apontando para o instalador do Tauri. O app Electron instalado baixa e roda esse instalador como uma atualização normal; o instalador fecha e remove o app Electron (sem tirar os hooks) e abre o monitor novo, que troca os hooks pelo executável nativo de todas as contas e registra a inicialização com o Windows.
