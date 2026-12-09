// Claude Monitor: painel lateral discreto de consumo de tokens e sessões do Claude Code.
const { app, BrowserWindow, ipcMain, screen, Tray, Menu, nativeImage, Notification, shell, dialog, clipboard } = require('electron');
const path = require('path');
const fs = require('fs');
const { makePng } = require('./lib/icon');
const S = require('./lib/shared');
const C = require('./lib/collector');
const { identifyTopics } = require('./lib/topics');
const H = require('./lib/hooks-installer');

// No app instalado os hooks ficam fora do .asar (o Node do sistema precisa lê-los)
const HOOKS_DIR = app.isPackaged
  ? path.join(process.resourcesPath, 'app.asar.unpacked', 'hooks')
  : path.join(__dirname, 'hooks');

const WIDTH = 330;
const WIDTH_COLLAPSED = 70;
const POLL_MS = 2000;

let win = null;
let tray = null;
let cfg = S.loadConfig();
let lastState = null;
const seenPending = new Set();
const alertCooldown = new Map();

if (!app.requestSingleInstanceLock()) app.quit();
app.on('second-instance', () => showWindow());

// Altura do modo compacto, medida pela interface (só o conteúdo, centralizado na lateral)
let miniHeight = 300;

function bounds() {
  const wa = screen.getPrimaryDisplay().workArea;
  const width = cfg.collapsed ? WIDTH_COLLAPSED : WIDTH;
  const x = cfg.side === 'left' ? wa.x : wa.x + wa.width - width;
  if (cfg.collapsed) {
    const height = Math.max(120, Math.min(miniHeight, wa.height));
    return { x, y: Math.round(wa.y + (wa.height - height) / 2), width, height };
  }
  return { x, y: wa.y, width, height: wa.height };
}

function applyWindowPrefs() {
  if (!win) return;
  win.setBounds(bounds());
  win.setAlwaysOnTop(!!cfg.alwaysOnTop, 'floating');
  win.webContents.send('prefs', { alwaysOnTop: cfg.alwaysOnTop, side: cfg.side, collapsed: cfg.collapsed });
}

function createWindow() {
  win = new BrowserWindow({
    ...bounds(),
    frame: false,
    transparent: true,
    resizable: false,
    movable: false,
    minimizable: true,
    maximizable: false,
    skipTaskbar: true,
    alwaysOnTop: !!cfg.alwaysOnTop,
    hasShadow: false,
    show: false,
    title: 'Claude Monitor',
    icon: path.join(__dirname, 'assets', 'icon.ico'),
    webPreferences: {
      preload: path.join(__dirname, 'preload.js'),
      contextIsolation: true,
      nodeIntegration: false,
    },
  });
  win.setAlwaysOnTop(!!cfg.alwaysOnTop, 'floating');
  win.loadFile(path.join(__dirname, 'renderer', 'index.html'));
  win.once('ready-to-show', () => { win.showInactive(); applyWindowPrefs(); });
  win.on('close', (e) => { if (!app.isQuitting) { e.preventDefault(); win.hide(); } });
}

function showWindow() {
  if (!win) return;
  win.showInactive();
}

// Atalho na pasta Inicializar do Windows (liga/desliga pelo menu da bandeja)
const STARTUP_LNK = path.join(app.getPath('appData'), 'Microsoft', 'Windows', 'Start Menu', 'Programs', 'Startup', 'Claude Monitor.lnk');
const ICON_ICO = path.join(__dirname, 'assets', 'icon.ico');

// App instalado: chave Run do registro (login item). Em desenvolvimento: atalho na pasta Inicializar.
function startupEnabled() {
  if (app.isPackaged) return app.getLoginItemSettings().openAtLogin;
  return fs.existsSync(STARTUP_LNK);
}

function setStartup(on) {
  try {
    if (app.isPackaged) {
      app.setLoginItemSettings({ openAtLogin: !!on });
      if (fs.existsSync(STARTUP_LNK)) fs.unlinkSync(STARTUP_LNK); // atalho antigo do setup.ps1
    } else if (on) {
      shell.writeShortcutLink(STARTUP_LNK, 'create', {
        target: process.execPath,
        args: `"${__dirname}"`,
        cwd: __dirname,
        icon: ICON_ICO,
        iconIndex: 0,
        description: 'Claude Monitor',
      });
    } else if (fs.existsSync(STARTUP_LNK)) {
      fs.unlinkSync(STARTUP_LNK);
    }
  } catch (e) {
    console.error('startup', e);
  }
  if (tray) tray.setContextMenu(buildTrayMenu());
}

async function installHooks(ask = true) {
  if (ask) {
    const { response } = await dialog.showMessageBox({
      type: 'question', buttons: ['Instalar', 'Agora não'], defaultId: 0, cancelId: 1,
      title: 'Claude Monitor',
      message: 'Registrar os hooks do Claude Monitor no Claude Code?',
      detail: 'Altera o ~/.claude/settings.json (com backup) para o monitor saber o status das sessões, autoaprovar e receber as perguntas. Hooks de outros apps não são mexidos.',
    });
    if (response !== 0) return;
  }
  try {
    const log = H.install({ hooksDir: HOOKS_DIR });
    dialog.showMessageBox({ type: 'info', title: 'Claude Monitor', message: 'Hooks instalados', detail: log.join('\n') });
  } catch (e) {
    dialog.showMessageBox({ type: 'error', title: 'Claude Monitor', message: 'Não deu para instalar os hooks', detail: e.message });
  }
  if (tray) tray.setContextMenu(buildTrayMenu());
}

async function uninstallHooks() {
  const { response } = await dialog.showMessageBox({
    type: 'question', buttons: ['Remover', 'Cancelar'], defaultId: 1, cancelId: 1,
    title: 'Claude Monitor', message: 'Remover os hooks do Claude Monitor do Claude Code?',
  });
  if (response !== 0) return;
  const log = H.uninstall();
  dialog.showMessageBox({ type: 'info', title: 'Claude Monitor', message: 'Hooks removidos', detail: log.join('\n') });
  if (tray) tray.setContextMenu(buildTrayMenu());
}

function hooksMenuItem() {
  const st = H.status(HOOKS_DIR);
  if (st === 'ok') return { label: 'Hooks do Claude Code: instalados', submenu: [{ label: 'Reinstalar', click: () => installHooks(false) }, { label: 'Remover…', click: uninstallHooks }] };
  if (st === 'other') return { label: 'Hooks: apontam para outra pasta, atualizar…', click: () => installHooks() };
  return { label: 'Instalar hooks do Claude Code…', click: () => installHooks() };
}

// Primeira execução do app instalado: liga a inicialização e oferece os hooks
async function firstRun() {
  if (!app.isPackaged || cfg.packagedInit) return;
  cfg = S.saveConfig({ packagedInit: true });
  setStartup(true);
  if (H.status(HOOKS_DIR) !== 'ok') await installHooks(true);
}

function makeTrayIcon() {
  return nativeImage.createFromBuffer(makePng(32), { scaleFactor: 2 });
}

function buildTrayMenu() {
  return Menu.buildFromTemplate([
    { label: 'Mostrar / esconder', click: () => (win.isVisible() ? win.hide() : showWindow()) },
    { label: 'Sempre visível', type: 'checkbox', checked: !!cfg.alwaysOnTop, click: () => setPref({ alwaysOnTop: !cfg.alwaysOnTop }) },
    { label: 'Lado esquerdo', type: 'checkbox', checked: cfg.side === 'left', click: () => setPref({ side: cfg.side === 'left' ? 'right' : 'left' }) },
    { label: 'Recolhido', type: 'checkbox', checked: !!cfg.collapsed, click: () => setPref({ collapsed: !cfg.collapsed }) },
    { label: 'Iniciar com o Windows', type: 'checkbox', checked: startupEnabled(), click: () => setStartup(!startupEnabled()) },
    {
      label: 'Janela de contexto',
      submenu: [[200000, '200k'], [400000, '400k'], [1000000, '1M'], [0, 'Automático (200k → 1M)']].map(([v, label]) => ({
        label, type: 'radio', checked: (cfg.contextWindow || 0) === v,
        click: () => { cfg = S.saveConfig({ contextWindow: v }); tray.setContextMenu(buildTrayMenu()); scheduleTick(0); },
      })),
    },
    { type: 'separator' },
    hooksMenuItem(),
    { type: 'separator' },
    { label: 'Abrir pasta de dados', click: () => shell.openPath(S.STATE_DIR) },
    { label: 'Sair', click: () => { app.isQuitting = true; app.quit(); } },
  ]);
}

function setPref(patch) {
  cfg = S.saveConfig(patch);
  applyWindowPrefs();
  if (tray) tray.setContextMenu(buildTrayMenu());
}

function notify(key, title, body, cooldownMin = 10) {
  if (!cfg.alerts?.notify || !Notification.isSupported()) return;
  const last = alertCooldown.get(key) || 0;
  if (Date.now() - last < cooldownMin * 60000) return;
  alertCooldown.set(key, Date.now());
  const n = new Notification({ title, body, silent: false });
  n.on('click', () => showWindow());
  n.show();
}

function checkAlerts(state) {
  const a = cfg.alerts;
  for (const [k, w, label] of [['5h', state.limits.fiveHour, 'limite de 5 horas'], ['7d', state.limits.sevenDay, 'limite semanal']]) {
    if (w && w.pct >= a.limitWarnPct) notify(`lim-${k}`, `Claude: ${Math.round(w.pct)}% do ${label}`, 'Vá com calma: considere sessões menores e /clear entre assuntos.', 60);
  }
  for (const s of state.sessions) {
    for (const adv of s.advice) {
      if (adv.level === 'crit') notify(`${s.id}-${adv.key}`, `Claude · ${s.title}`, adv.text);
    }
  }
  // Pedidos novos: traz o painel para a frente e avisa
  for (const p of state.pending) {
    if (seenPending.has(p.id)) continue;
    seenPending.add(p.id);
    if (cfg.collapsed) setPref({ collapsed: false });
    showWindow();
    if (!cfg.alwaysOnTop) { win.setAlwaysOnTop(true, 'floating'); win.flashFrame(true); }
    const s = state.sessions.find((x) => x.id === p.session_id);
    notify(`pend-${p.id}`, p.kind === 'question' ? 'Claude tem uma pergunta' : 'Claude pede aprovação',
      `${s?.title || 'Sessão'}: ${p.kind === 'question' ? p.questions?.[0]?.question || '' : p.summary || p.tool_name}`, 0);
  }
  if (!state.pending.length && !cfg.alwaysOnTop && win?.isAlwaysOnTop()) { win.setAlwaysOnTop(false); win.flashFrame(false); }
}

// Atualização por evento: hooks (pasta de estado) e transcripts (.jsonl) avisam na hora;
// o ciclo de POLL_MS fica só como garantia (processos fechados, contagem dos modais).
let ticking = false;
let tickAgain = false;
let tickTimer = null;

let lastTickAt = 0;
let lastBeat = 0;
const MIN_TICK_MS = 250;

function scheduleTick(delay = 60) {
  if (tickTimer) return;
  const wait = Math.max(delay, MIN_TICK_MS - (Date.now() - lastTickAt));
  tickTimer = setTimeout(() => { tickTimer = null; tick(); }, wait);
}

function startWatchers() {
  const watch = (dir, opts, filter) => {
    try {
      fs.mkdirSync(dir, { recursive: true });
      const w = fs.watch(dir, opts, (_ev, file) => { if (!file || filter(String(file))) scheduleTick(); });
      w.on('error', () => {});
    } catch (e) {
      console.error('watch', dir, e.message);
    }
  };
  // sessions/, pending/, answers/, ratelimits.json; ignora o que o próprio monitor grava
  watch(S.STATE_DIR, { recursive: true }, (f) => !/heartbeat|usage-cache|config.json|.tmp$/.test(f));
  watch(S.FILES.projects, { recursive: true }, (f) => f.endsWith('.jsonl'));
}

async function tick() {
  if (ticking) { tickAgain = true; return; }
  ticking = true;
  try {
    lastTickAt = Date.now();
    S.ensureDirs();
    if (lastTickAt - lastBeat > 3000) { fs.writeFileSync(S.FILES.heartbeat, String(lastTickAt)); lastBeat = lastTickAt; }
    cfg = S.loadConfig();
    const state = await C.collect();
    lastState = state;
    if (win && !win.isDestroyed()) win.webContents.send('state', state);
    checkAlerts(state);
    if (tray) {
      const l = state.limits;
      const pend = state.pending.length ? ` · ${state.pending.length} pendente(s)` : '';
      tray.setToolTip(`Claude Monitor · 5h ${l.fiveHour ? Math.round(l.fiveHour.pct) + '%' : '—'} · semana ${l.sevenDay ? Math.round(l.sevenDay.pct) + '%' : '—'}${pend}`);
    }
  } catch (e) {
    console.error('tick', e);
  } finally {
    ticking = false;
    if (tickAgain) { tickAgain = false; scheduleTick(0); }
  }
}

ipcMain.handle('get-state', () => lastState);
ipcMain.handle('set-pref', (_e, patch) => {
  const allowed = {};
  for (const k of ['alwaysOnTop', 'side', 'collapsed']) if (k in patch) allowed[k] = patch[k];
  setPref(allowed);
  return true;
});
ipcMain.handle('set-auto-approve', (_e, { sessionId, value }) => {
  if (sessionId) cfg = S.saveConfig({ sessionAutoApprove: { [sessionId]: !!value } });
  else cfg = S.saveConfig({ autoApprove: !!value });
  tick();
  return true;
});
// /compact e /clear: não há API para executar um comando numa sessão aberta.
// No VS Code: o link da extensão foca a caixa do Claude daquela sessão e um script
// digita o comando e aperta Enter, só se o VS Code estiver na frente.
// Nos outros clientes (ou se a trava falhar), o comando vai para a área de transferência.
const SESSION_COMMANDS = new Set(['/compact', '/clear']);
const SCRIPTS_DIR = app.isPackaged
  ? path.join(process.resourcesPath, 'app.asar.unpacked', 'scripts')
  : path.join(__dirname, 'scripts');

function typeInVsCode(command, text) {
  return new Promise((resolve) => {
    const { execFile } = require('child_process');
    const args = [
      '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
      '-File', path.join(SCRIPTS_DIR, 'send-to-vscode.ps1'), '-Command', command,
    ];
    if (text) args.push('-TextB64', Buffer.from(text, 'utf8').toString('base64'));
    execFile('powershell.exe', args, { windowsHide: true, timeout: 15000 }, (err) => resolve(err ? (err.code ?? 1) : 0));
  });
}

// /compact: a IA lista os assuntos tratados desde o último /compact e todos entram
// na instrução do resumo, para nenhum se perder. Sem IA, vale a lista pelos prompts.
async function compactInstruction(sessionId) {
  const prompts = C.phasePrompts(sessionId);
  if (!prompts.length) return { text: '', source: 'none' };
  const r = await identifyTopics(sessionId, prompts);
  let topics = r.topics;
  let source = r.topics ? 'ia' : 'prompts';
  if (!topics) {
    console.error('assuntos por IA:', r.error);
    topics = C.topicHints(prompts).options;
  }
  if (!topics.length) return { text: '', source: 'none' };
  const text = `Fase concluída. Assuntos tratados: ${topics.join('; ')}. `
    + 'No resumo, guarde de cada assunto as decisões, os arquivos alterados e o que ficou pendente.';
  return { text, source, topics };
}

ipcMain.handle('session-command', async (_e, { sessionId, command, entrypoint }) => {
  if (!SESSION_COMMANDS.has(command) || !/^[0-9a-f-]{36}$/i.test(String(sessionId))) return { ok: false };
  const ins = command === '/compact' ? await compactInstruction(sessionId) : { text: '', source: 'none' };
  const topic = ins.text.replace(/\s+/g, ' ').trim().slice(0, 900);
  const line = topic ? `${command} ${topic}` : command;
  const extra = { line, source: ins.source, topics: ins.topics || [] };
  if (/vscode/i.test(entrypoint || '')) {
    try {
      await shell.openExternal(`vscode://anthropic.claude-code/open?session=${encodeURIComponent(sessionId)}`);
      const code = await typeInVsCode(command, topic);
      if (code === 0) return { ok: true, mode: 'sent', ...extra };
      console.error('send-to-vscode saiu com', code);
    } catch (e) {
      console.error('vscode', e.message);
    }
    clipboard.writeText(line);
    return { ok: true, mode: 'fallback', ...extra };
  }
  clipboard.writeText(line);
  return { ok: true, mode: 'clipboard', ...extra };
});
ipcMain.handle('dismiss-session', (_e, sessionId) => {
  // grava direto para poder limpar entradas antigas (o merge da config não apaga chaves)
  const raw = S.readJSON(S.FILES.config, {});
  const keep = {};
  const week = Date.now() - 7 * 86400000;
  for (const [k, v] of Object.entries(raw.dismissedSessions || {})) if (v > week) keep[k] = v;
  keep[sessionId] = Date.now();
  raw.dismissedSessions = keep;
  S.writeJSON(S.FILES.config, raw);
  cfg = S.loadConfig();
  tick();
  return true;
});
ipcMain.handle('answer', (_e, { id, payload }) => {
  C.answer(id, payload);
  setTimeout(tick, 400);
  return true;
});
ipcMain.handle('release', (_e, { id }) => { C.cancelPending(id); setTimeout(tick, 300); return true; });
ipcMain.handle('refresh-usage', async () => { await C.refreshUsageApi(S.loadConfig(), true); await tick(); return true; });
ipcMain.handle('open-path', (_e, p) => { if (p && fs.existsSync(p)) shell.openPath(p); return true; });
ipcMain.handle('hide', () => { win.hide(); return true; });
ipcMain.handle('mini-height', (_e, h) => {
  h = Math.round(Number(h) || 0);
  if (h > 0 && Math.abs(h - miniHeight) > 1) {
    miniHeight = h;
    if (cfg.collapsed && win) win.setBounds(bounds());
  }
  return true;
});

app.whenReady().then(() => {
  createWindow();
  tray = new Tray(makeTrayIcon());
  tray.setToolTip('Claude Monitor');
  tray.setContextMenu(buildTrayMenu());
  tray.on('click', () => (win.isVisible() ? win.hide() : showWindow()));
  screen.on('display-metrics-changed', applyWindowPrefs);
  tick();
  setInterval(tick, POLL_MS);
  startWatchers();
  firstRun();
});

app.on('before-quit', () => {
  app.isQuitting = true;
  try { fs.unlinkSync(S.FILES.heartbeat); } catch {}
});
app.on('window-all-closed', (e) => e.preventDefault());
