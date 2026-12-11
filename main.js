// Claude Monitor: painel lateral discreto de consumo de tokens e sessões do Claude Code.
const { app, BrowserWindow, ipcMain, screen, Tray, Menu, nativeImage, Notification, shell, dialog, clipboard } = require('electron');
const path = require('path');
const fs = require('fs');
const { makePng } = require('./lib/icon');
const S = require('./lib/shared');
const C = require('./lib/collector');
const { identifyTopics } = require('./lib/topics');
const H = require('./lib/hooks-installer');
const U = require('./lib/updater');

// No app instalado os hooks ficam fora do .asar (o Node do sistema precisa lê-los)
const HOOKS_DIR = app.isPackaged
  ? path.join(process.resourcesPath, 'app.asar.unpacked', 'hooks')
  : path.join(__dirname, 'hooks');

// Hook nativo (Rust, native/): roda sem Node.js. Os hooks apontam para uma cópia em
// ~/.claude-monitor/bin com a versão no nome: um .exe em uso (ex.: esperando uma aprovação)
// fica travado no Windows, e assim a atualização do app nunca esbarra nele.
const NATIVE_SRC = app.isPackaged
  ? path.join(process.resourcesPath, 'native', 'claude-monitor-hook.exe')
  : path.join(__dirname, 'native', 'target', 'release', 'claude-monitor-hook.exe');
const NATIVE_BIN = path.join(S.STATE_DIR, 'bin');
let NATIVE_HOOK = null;
function prepareNativeHook() {
  try {
    if (!fs.existsSync(NATIVE_SRC)) return null;
    fs.mkdirSync(NATIVE_BIN, { recursive: true });
    const dst = path.join(NATIVE_BIN, `claude-monitor-hook-${app.isPackaged ? app.getVersion() : 'dev'}.exe`);
    const same = fs.existsSync(dst) && fs.readFileSync(dst).equals(fs.readFileSync(NATIVE_SRC));
    if (!same) {
      try { fs.copyFileSync(NATIVE_SRC, dst); } catch (e) { if (!fs.existsSync(dst)) throw e; } // em uso: fica o que já está lá
    }
    return dst;
  } catch (e) {
    console.error('hook nativo', e.message);
    return null;
  }
}
// Apaga cópias de versões anteriores que nenhuma conta usa mais (as em uso ficam para depois)
function cleanupNativeHooks() {
  if (!NATIVE_HOOK) return;
  let used = '';
  for (const acc of accounts()) { try { used += fs.readFileSync(H.settingsOf(acc.dir), 'utf8').toLowerCase(); } catch {} }
  try {
    for (const f of fs.readdirSync(NATIVE_BIN)) {
      if (!/^claude-monitor-hook-.*\.exe$/i.test(f) || f === path.basename(NATIVE_HOOK) || /-dev\.exe$/i.test(f)) continue;
      if (used.includes(f.toLowerCase())) continue;
      try { fs.unlinkSync(path.join(NATIVE_BIN, f)); } catch {}
    }
  } catch {}
}
// App atualizado: hooks deste app (Node ou nativo de outra versão) passam para o nativo atual
function migrateHooks() {
  if (!app.isPackaged || !NATIVE_HOOK) return;
  const fwd = (p) => p.replace(/\\/g, '/').toLowerCase();
  for (const acc of accounts()) {
    if (H.status(HOOKS_DIR, acc.dir, NATIVE_HOOK) !== 'other') continue;
    let txt = '';
    try { txt = fwd(fs.readFileSync(H.settingsOf(acc.dir), 'utf8')).replace(/\/\//g, '/'); } catch { continue; }
    if (![HOOKS_DIR, NATIVE_BIN].some((d) => txt.includes(fwd(d)))) continue; // aponta para outra instalação: não mexe
    try {
      H.install({ hooksDir: HOOKS_DIR, nativeExe: NATIVE_HOOK, claudeDir: acc.dir });
      console.log('hooks atualizados para o executável nativo:', acc.dir);
    } catch (e) { console.error('migrar hooks', acc.dir, e.message); }
  }
}

// Apps onde a sessão abre pelo link da extensão: esquema do link e nome do processo da janela
const SCHEMES = {
  vscode: { label: 'VS Code', proc: 'Code' },
  vscodium: { label: 'VSCodium', proc: 'VSCodium' },
  'vscode-insiders': { label: 'VS Code Insiders', proc: 'Code - Insiders' },
};
const SCHEME_BY_EXE = { 'code.exe': 'vscode', 'vscodium.exe': 'vscodium', 'code - insiders.exe': 'vscode-insiders' };

// Editor de cada sessão: sobe pelos processos a partir do Claude (pid gravado pelo hook)
// até achar o Code.exe ou o VSCodium.exe. Vale mais que o editor da conta, que fica de reserva.
const appByPid = new Map(); // pid -> esquema detectado ('' = não achou)
let detectRun = null;
function detectApps(pids) {
  const todo = [...new Set(pids.map(Number).filter((p) => Number.isInteger(p) && p > 0 && !appByPid.has(p)))];
  if (!todo.length) return detectRun || Promise.resolve(false);
  if (detectRun) return detectRun.then(() => detectApps(pids));
  const names = Object.keys(SCHEME_BY_EXE).map((n) => `'${n}'`).join(',');
  const ps = `$by=@{}; foreach($p in Get-CimInstance Win32_Process -Property ProcessId,ParentProcessId,Name){$by[[int]$p.ProcessId]=$p};`
    + ` $names=@(${names}); foreach($id in @(${todo.join(',')})){ $cur=$by[$id]; $hit='';`
    + ` for($i=0; $i -lt 8 -and $cur; $i++){ if($names -contains $cur.Name.ToLower()){ $hit=$cur.Name.ToLower(); break }; if($cur.ParentProcessId -eq $cur.ProcessId){break}; $cur=$by[[int]$cur.ParentProcessId] };`
    + ` Write-Output "$id=$hit" }`;
  detectRun = new Promise((resolve) => {
    require('child_process').execFile('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', ps], { windowsHide: true, timeout: 20000 }, (err, out) => {
      let changed = false;
      if (!err) {
        for (const line of String(out).split(/\r?\n/)) {
          const m = line.match(/^(\d+)=(.*)$/);
          if (!m) continue;
          const sc = SCHEME_BY_EXE[m[2].trim()] || '';
          appByPid.set(Number(m[1]), sc);
          if (sc) changed = true;
        }
      }
      detectRun = null;
      resolve(changed);
    });
  });
  return detectRun;
}
function applyDetected(state) {
  for (const s of state.sessions) {
    const sc = appByPid.get(Number(s.pid));
    if (sc) { s.scheme = sc; s.appDetected = true; }
    s.appLabel = SCHEMES[s.scheme]?.label || 'VS Code';
  }
  const unknown = state.sessions.filter((s) => s.pid && /vscode/i.test(s.entrypoint || '') && !appByPid.has(Number(s.pid))).map((s) => s.pid);
  if (unknown.length) detectApps(unknown).then((changed) => { if (changed) scheduleTick(0); });
}
function accounts() { return S.accountList(cfg); }
function accountById(id) { return accounts().find((a) => a.id === id) || accounts()[0]; }
async function sessionScheme(sessionId) {
  const s = lastState?.sessions?.find((x) => x.id === sessionId);
  // ainda não detectado (sessão acabou de aparecer): detecta agora
  if (s?.pid && !appByPid.has(Number(s.pid))) await detectApps([s.pid]);
  const sc = (s?.pid && appByPid.get(Number(s.pid))) || s?.scheme;
  return SCHEMES[sc] ? sc : 'vscode';
}

const WIDTH = 330;
const WIDTH_COLLAPSED = 62;
const POLL_MS = 2000;

let win = null;
let tray = null;
let cfg = S.loadConfig();
let lastState = null;
const seenPending = new Set();
const alertCooldown = new Map();

// Testes: dá para rodar ao lado do app instalado, com outra pasta de dados
if (process.env.CLAUDE_MONITOR_USERDATA) app.setPath('userData', process.env.CLAUDE_MONITOR_USERDATA);
if (!app.requestSingleInstanceLock()) app.quit();
app.on('second-instance', () => showWindow());

// Tamanho do modo mini, medido pela interface (só o conteúdo)
let miniHeight = 300;
let miniWidthTop = 260;   // posição Topo: o mini é uma faixa horizontal
let miniHeightTop = 72;
let sideHeight = 0;       // altura do conteúdo do painel lateral (até o último card)
let topHeight = 0;
let topWidth = 0;        // altura do conteúdo do painel na posição Topo, medida pela interface

// Auto-ocultar: a janela descansa no modo mini e "espia" (abre o painel) com o mouse em cima.
// Só vale grudado nas bordas.
let peeking = false;
// Modo mini "escondido na borda": no lugar dos medidores fica só uma tira fina na borda,
// e encostar o mouse nela abre o painel (funciona como o ocultar automático).
function edgeOn() { return cfg.miniStyle === 'edge' && !!cfg.snapEdges; }
function autoHideOn() { return !!cfg.snapEdges && (!!cfg.autoHide || cfg.miniStyle === 'edge'); }
function effCollapsed() { return autoHideOn() ? !peeking : !!cfg.collapsed; }
// Topo e Inferior: faixa horizontal no centro da borda
function isTop() { return cfg.side === 'top' || cfg.side === 'bottom'; }
function isBottom() { return cfg.side === 'bottom'; }
const EDGE_T = 6;          // espessura da tira do modo "escondido na borda"
const EDGE_LEN = 170;      // comprimento da tira na lateral
const EDGE_LEN_H = 240;    // comprimento da tira no topo/inferior

const FREE_HEIGHT = 0.72; // altura do painel solto, em fração da área de trabalho
const TOP_CARD = 300;     // largura de cada card na posição Topo
const TOP_SIDE = 294;     // coluna dos medidores na posição Topo

function clampTo(wa, b) {
  b.x = Math.round(Math.min(Math.max(b.x, wa.x), wa.x + wa.width - b.width));
  b.y = Math.round(Math.min(Math.max(b.y, wa.y), wa.y + wa.height - b.height));
  return b;
}
// Monitor da janela grudada: o escolhido (cfg.displayId) ou o principal
function disp() {
  return screen.getAllDisplays().find((d) => d.id === cfg.displayId) || screen.getPrimaryDisplay();
}
// Onde o mini fica ao longo da borda (0 = início, 1 = fim; padrão no meio)
function along() { const a = Number(cfg.edgeAlong); return Number.isFinite(a) ? Math.min(1, Math.max(0, a)) : 0.5; }
function workAreaAt(p) { return (p ? screen.getDisplayNearestPoint({ x: Math.round(p.x), y: Math.round(p.y) }) : screen.getPrimaryDisplay()).workArea; }

function miniSize(wa) {
  if (edgeOn()) return isTop() ? { width: EDGE_LEN_H, height: EDGE_T } : { width: EDGE_T, height: EDGE_LEN };
  if (isTop()) return { width: Math.min(Math.max(miniWidthTop, 120), wa.width), height: Math.min(Math.max(miniHeightTop, 40), 200) };
  return { width: WIDTH_COLLAPSED, height: Math.max(120, Math.min(miniHeight, wa.height)) };
}
function fullSize(wa) {
  if (isTop()) {
    const n = Math.max(1, lastState?.sessions?.length || 1);
    const h = topHeight ? Math.min(Math.max(topHeight, 140), Math.round(wa.height * 0.7)) : Math.min(Math.round(wa.height * 0.5), 390);
    // largura medida pela interface (fim do último card); antes da medida, uma estimativa
    const w = topWidth || TOP_SIDE + 22 + n * (TOP_CARD + 8);
    return { width: Math.min(wa.width - 40, Math.max(w, 360)), height: h };
  }
  const max = cfg.snapEdges ? wa.height : Math.round(wa.height * 0.92);
  return { width: WIDTH, height: sideHeight ? Math.min(Math.max(sideHeight, 200), max) : (cfg.snapEdges ? wa.height : Math.round(wa.height * FREE_HEIGHT)) };
}

// y de uma janela grudada na faixa horizontal (topo ou inferior)
function hY(wa, height) { return isBottom() ? wa.y + wa.height - height : wa.y; }

// mini grudado: na lateral, centralizado na vertical; no topo/inferior, centralizado na horizontal
function snappedMini() {
  const wa = disp().workArea;
  const { width, height } = miniSize(wa);
  if (isTop()) return clampTo(wa, { x: wa.x + along() * wa.width - width / 2, y: hY(wa, height), width, height });
  const x = cfg.side === 'left' ? wa.x : wa.x + wa.width - width;
  return clampTo(wa, { x, y: wa.y + along() * wa.height - height / 2, width, height });
}
function miniBounds() {
  if (cfg.snapEdges || !cfg.miniPos) return snappedMini();
  const wa = workAreaAt(cfg.miniPos);
  return clampTo(wa, { x: cfg.miniPos.x, y: cfg.miniPos.y, ...miniSize(wa) });
}
function fullBounds() {
  if (cfg.snapEdges) {
    const wa = disp().workArea;
    const { width, height } = fullSize(wa);
    if (isTop()) return clampTo(wa, { x: wa.x + along() * wa.width - width / 2, y: hY(wa, height), width, height });
    // aberto pelo mouse: o painel cobre a tira/mini (senão o mouse ficava fora e ele fechava e reabria)
    let y = wa.y;
    if (autoHideOn()) {
      const m = snappedMini();
      if (m.y + m.height > y + height) y = m.y + m.height - height;
    }
    return clampTo(wa, { x: cfg.side === 'left' ? wa.x : wa.x + wa.width - width, y, width, height });
  }
  if (!cfg.pos) {
    // abre a partir do mini, para o lado de dentro da tela
    const m = miniBounds();
    const wa = workAreaAt({ x: m.x + m.width / 2, y: m.y + m.height / 2 });
    const { width, height } = fullSize(wa);
    if (isTop()) return clampTo(wa, { x: m.x + m.width / 2 - width / 2, y: isBottom() ? m.y + m.height - height : m.y, width, height });
    const right = m.x + m.width / 2 > wa.x + wa.width / 2;
    return clampTo(wa, { x: right ? m.x + m.width - width : m.x, y: m.y + m.height / 2 - height / 2, width, height });
  }
  const wa = workAreaAt(cfg.pos);
  return clampTo(wa, { x: cfg.pos.x, y: cfg.pos.y, ...fullSize(wa) });
}
function bounds() { return effCollapsed() ? miniBounds() : fullBounds(); }

// setBounds do próprio monitor não conta como "o usuário arrastou"
let ownMoveUntil = 0;
function placeWindow(b) {
  ownMoveUntil = Date.now() + 500;
  win.setBounds(b);
}

let animTimer = null;

function sendPrefs() {
  win.webContents.send('prefs', {
    alwaysOnTop: cfg.alwaysOnTop, side: cfg.side, collapsed: effCollapsed(),
    autoHide: !!cfg.autoHide && !!cfg.snapEdges, snapEdges: cfg.snapEdges, theme: cfg.theme, cards: cfg.cards,
    miniStyle: cfg.miniStyle, edge: edgeOn(),
  });
  if (settingsWin && !settingsWin.isDestroyed()) settingsWin.webContents.send('theme', cfg.theme);
}

function applyWindowPrefs() {
  if (!win) return;
  clearInterval(animTimer); animTimer = null;
  win.setMovable(false); // o arrasto é do próprio monitor (ver drag-start)
  placeWindow(bounds());
  win.setAlwaysOnTop(!!cfg.alwaysOnTop, 'floating');
  sendPrefs();
  setupAutoHide();
}

// O deslize é feito pela interface (CSS transform, no ritmo da tela): mover a janela por timer
// no processo principal dava poucos quadros e irregulares (stutter). A janela vai direto para
// o lugar final com o conteúdo fora da vista, e o conteúdo desliza para dentro (ou para fora).
let sliding = false;
let peekGen = 0;
let slideSeq = 0;
let slideWait = null;
function slideStep(phase) {
  if (slideWait) slideWait.done();
  const seq = ++slideSeq;
  return new Promise((resolve) => {
    const t = setTimeout(() => done(), 700); // interface não respondeu: segue assim mesmo
    function done() { clearTimeout(t); if (slideWait?.seq === seq) slideWait = null; resolve(); }
    slideWait = { seq, done };
    if (!win || win.isDestroyed()) return done();
    win.webContents.send('slide', { seq, phase, dir: cfg.side || 'right' });
  });
}
ipcMain.on('slide-ack', (_e, seq) => { if (slideWait && slideWait.seq === seq) slideWait.done(); });

async function peek(open) {
  if (!win || peeking === open) return;
  peeking = open;
  const gen = ++peekGen;
  clearInterval(animTimer); animTimer = null;
  sliding = true;
  try {
    if (open) {
      // aberto pelo mouse fica na frente mesmo sem "sempre visível" (volta ao esconder)
      if (!cfg.alwaysOnTop) { win.setAlwaysOnTop(true, 'floating'); win.moveTop(); }
      sendPrefs();                 // painel completo, ainda fora da vista
      await slideStep('prep');
      if (gen !== peekGen) return;
      placeWindow(fullBounds());
      await slideStep('in');
    } else {
      await slideStep('out');
      if (gen !== peekGen) return;
      placeWindow(miniBounds());
      if (!cfg.alwaysOnTop && !(lastState?.pending?.length)) win.setAlwaysOnTop(false);
      sendPrefs();
      await slideStep('reset');
    }
  } finally {
    if (gen === peekGen) sliding = false;
  }
}

// ---------- arrastar ----------
// Grudado: o mini desliza pela borda e pode ir para outro monitor (gruda na borda dele);
// o painel lateral só troca de monitor. Solto: vai para qualquer lugar, em qualquer monitor.
let drag = null;
function startDrag(ox, oy) {
  if (!win || drag) return;
  clearInterval(animTimer); animTimer = null;
  const b = win.getBounds();
  drag = { ox: Math.round(ox), oy: Math.round(oy), w: b.width, h: b.height, last: null };
  drag.timer = setInterval(dragStep, 12);
}
function dragTarget() {
  const p = screen.getCursorScreenPoint();
  const d = screen.getDisplayNearestPoint(p);
  const wa = d.workArea;
  const collapsed = effCollapsed();
  if (!cfg.snapEdges) return { d, b: { x: p.x - drag.ox, y: p.y - drag.oy, width: drag.w, height: drag.h } };
  const sz = collapsed ? miniSize(wa) : fullSize(wa);
  if (isTop()) return { d, b: clampTo(wa, { x: p.x - drag.ox, y: hY(wa, sz.height), ...sz }) };
  const x = cfg.side === 'left' ? wa.x : wa.x + wa.width - sz.width;
  const y = collapsed ? p.y - drag.oy : wa.y;
  return { d, b: clampTo(wa, { x, y, ...sz }) };
}
function dragStep() {
  if (!drag || !win || win.isDestroyed()) return stopDrag();
  const { b } = dragTarget();
  const k = `${b.x},${b.y},${b.width},${b.height}`;
  if (k !== drag.last) { drag.last = k; placeWindow(b); }
}
function stopDrag() {
  if (!drag) return;
  clearInterval(drag.timer);
  const { d, b } = dragTarget();
  drag = null;
  if (!win || win.isDestroyed()) return;
  if (cfg.snapEdges) {
    const wa = d.workArea;
    const a = isTop() ? (b.x + b.width / 2 - wa.x) / wa.width : (b.y + b.height / 2 - wa.y) / wa.height;
    const patch = { displayId: d.id };
    if (effCollapsed() || isTop()) patch.edgeAlong = Math.round(Math.min(1, Math.max(0, a)) * 1000) / 1000;
    cfg = S.saveConfig(patch);
    placeWindow(bounds());
  } else {
    cfg = S.saveConfig(effCollapsed() ? { miniPos: { x: b.x, y: b.y } } : { pos: { x: b.x, y: b.y } });
  }
  if (tray) tray.setContextMenu(buildTrayMenu());
  notifySettings();
}

// Mouse em cima abre; fora por um instante fecha (pedido pendente segura aberto)
let hoverTimer = null;
let insideSince = 0;
let outsideSince = 0;
let pointerHeld = 0; // quando o botão do mouse foi apertado dentro do painel (0 = solto)
let peekHoldUntil = 0; // aberto pela bandeja/botão: segura até o mouse entrar (ou o prazo acabar)
ipcMain.on('pointer-held', (_e, on) => { pointerHeld = on ? Date.now() : 0; });
function setupAutoHide() {
  clearInterval(hoverTimer); hoverTimer = null;
  if (!autoHideOn()) { peeking = false; return; }
  hoverTimer = setInterval(() => {
    if (!win || win.isDestroyed() || !win.isVisible() || animTimer || sliding || drag) return;
    const p = screen.getCursorScreenPoint();
    const b = win.getBounds();
    // aberto, tolera uns pixels fora da borda (barra de rolagem fica bem no limite)
    const m = peeking ? 18 : 0;
    const within = (r, k) => p.x >= r.x - k && p.x < r.x + r.width + k && p.y >= r.y - k && p.y < r.y + r.height + k;
    // aberto: a área da tira/mini também conta como dentro
    let inside = within(b, m) || (peeking && within(snappedMini(), 4));
    // tira na borda: vale também o espaço entre ela e a borda da tela (ex.: barra de tarefas embaixo)
    if (!peeking && edgeOn() && !inside) {
      const sb = disp().bounds;
      if (isTop()) inside = p.x >= b.x && p.x < b.x + b.width && (isBottom() ? p.y >= b.y && p.y < sb.y + sb.height : p.y < b.y + b.height && p.y >= sb.y);
      else inside = p.y >= b.y && p.y < b.y + b.height && (cfg.side === 'left' ? p.x < b.x + b.width && p.x >= sb.x : p.x >= b.x && p.x < sb.x + sb.width);
    }
    const now = Date.now();
    if (inside) { outsideSince = 0; insideSince = insideSince || now; peekHoldUntil = 0; } else { insideSince = 0; outsideSince = outsideSince || now; }
    if (!peeking && inside && now - insideSince >= (edgeOn() ? 120 : 60)) peek(true);
    // botão do mouse apertado no painel (ex.: arrastando a barra de rolagem) segura aberto
    if (pointerHeld && now - pointerHeld > 15000) pointerHeld = 0;
    const hold = (lastState?.pending?.length || 0) > 0 || !!pointerHeld || now < peekHoldUntil;
    if (peeking && !inside && !hold && now - outsideSince >= 300) peek(false);
  }, 40);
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
      autoplayPolicy: 'no-user-gesture-required',
      // recolhido (tira fina, coberta por outras janelas) o Chromium pausaria os quadros
      // e o deslize de abrir começaria travado
      backgroundThrottling: false,
    },
  });
  win.setAlwaysOnTop(!!cfg.alwaysOnTop, 'floating');
  win.loadFile(path.join(__dirname, 'renderer', 'index.html'));
  win.once('ready-to-show', () => { win.showInactive(); applyWindowPrefs(); });
  win.on('close', (e) => { if (!app.isQuitting) { e.preventDefault(); win.hide(); } });
  win.on('blur', () => { lastBlur = Date.now(); });
  // Solto: guarda onde o usuário largou (mini e painel têm posições próprias)
  win.on('moved', () => {
    if (cfg.snapEdges || Date.now() < ownMoveUntil || animTimer || sliding) return;
    const b = win.getBounds();
    if (effCollapsed()) cfg = S.saveConfig({ miniPos: { x: b.x, y: b.y } });
    else if (!cfg.autoHide) cfg = S.saveConfig({ pos: { x: b.x, y: b.y } });
  });
}

// Configurações: janela própria (abre pela engrenagem do painel e pela bandeja)
let settingsWin = null;
function openSettings() {
  if (settingsWin && !settingsWin.isDestroyed()) {
    if (settingsWin.isMinimized()) settingsWin.restore();
    settingsWin.show();
    settingsWin.focus();
    return;
  }
  settingsWin = new BrowserWindow({
    width: 540, height: 760, minWidth: 440, minHeight: 480,
    title: 'Claude Monitor · Configurações',
    icon: path.join(__dirname, 'assets', 'icon.ico'),
    backgroundColor: '#17181c',
    autoHideMenuBar: true,
    show: false,
    webPreferences: {
      preload: path.join(__dirname, 'preload.js'),
      contextIsolation: true,
      nodeIntegration: false,
      autoplayPolicy: 'no-user-gesture-required',
    },
  });
  settingsWin.setMenu(null);
  settingsWin.loadFile(path.join(__dirname, 'renderer', 'settings.html'));
  settingsWin.once('ready-to-show', () => settingsWin.show());
  settingsWin.on('closed', () => { settingsWin = null; });
}
function notifySettings() {
  if (settingsWin && !settingsWin.isDestroyed()) settingsWin.webContents.send('settings-changed');
}

function showWindow() {
  if (!win) return;
  win.showInactive();
}
// Pela bandeja: mostra e traz para a frente (sem "sempre visível" a janela podia abrir atrás das outras)
let lastBlur = 0;
function raiseWindow() {
  if (!win) return;
  win.show();
  win.moveTop();
  win.focus();
}
// Abre o painel completo (bandeja, duplo clique, menu)
function openFull() {
  if (!win) return;
  if (!win.isVisible()) win.showInactive();
  if (autoHideOn()) { peekHoldUntil = Date.now() + 8000; peek(true); }
  else if (cfg.collapsed) setPref({ collapsed: false });
  raiseWindow();
}
// Clique simples na bandeja: oculto → mini (no modo borda, abre o painel); coberto por outra janela → só traz para a frente;
// mini → expande; expandido → oculta. Duplo clique: sempre abre o painel.
function trayClick() {
  if (!win) return;
  if (!win.isVisible()) {
    if (edgeOn()) return openFull();
    if (!effCollapsed()) setPref({ collapsed: true });
    return raiseWindow();
  }
  const front = !!cfg.alwaysOnTop || win.isFocused() || Date.now() - lastBlur < 1500;
  if (!front) return raiseWindow();
  if (effCollapsed()) return openFull();
  if (autoHideOn()) { peekHoldUntil = 0; peek(false); return; }
  win.hide();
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
  notifySettings();
}

async function installHooks(ask = true, accountId = 'main') {
  const acc = accountById(accountId);
  if (ask) {
    const { response } = await dialog.showMessageBox({
      type: 'question', buttons: ['Instalar', 'Agora não'], defaultId: 0, cancelId: 1,
      title: 'Claude Monitor',
      message: `Registrar os hooks do Claude Monitor no Claude Code${acc.main ? '' : ` (conta ${acc.name})`}?`,
      detail: `Altera o ${H.settingsOf(acc.dir)} (com backup) para o monitor saber o status das sessões, autoaprovar e receber as perguntas. Hooks de outros apps não são mexidos.`,
    });
    if (response !== 0) return;
  }
  try {
    const log = H.install({ hooksDir: HOOKS_DIR, nativeExe: NATIVE_HOOK, claudeDir: acc.dir });
    dialog.showMessageBox({ type: 'info', title: 'Claude Monitor', message: `Hooks instalados${acc.main ? '' : ` · ${acc.name}`}`, detail: log.join('\n') });
  } catch (e) {
    dialog.showMessageBox({ type: 'error', title: 'Claude Monitor', message: 'Não deu para instalar os hooks', detail: e.message });
  }
  if (tray) tray.setContextMenu(buildTrayMenu());
  notifySettings();
}

async function uninstallHooks(accountId = 'main') {
  const acc = accountById(accountId);
  const { response } = await dialog.showMessageBox({
    type: 'question', buttons: ['Remover', 'Cancelar'], defaultId: 1, cancelId: 1,
    title: 'Claude Monitor', message: `Remover os hooks do Claude Monitor do Claude Code${acc.main ? '' : ` (conta ${acc.name})`}?`,
  });
  if (response !== 0) return;
  const log = H.uninstall(acc.dir);
  dialog.showMessageBox({ type: 'info', title: 'Claude Monitor', message: 'Hooks removidos', detail: log.join('\n') });
  if (tray) tray.setContextMenu(buildTrayMenu());
  notifySettings();
}

function hooksMenuItem() {
  return accounts().map((acc) => {
    const st = H.status(HOOKS_DIR, acc.dir, NATIVE_HOOK);
    const who = acc.main && accounts().length === 1 ? '' : ` (${acc.name})`;
    if (st === 'ok') return { label: `Hooks do Claude Code${who}: instalados`, submenu: [{ label: 'Reinstalar', click: () => installHooks(false, acc.id) }, { label: 'Remover…', click: () => uninstallHooks(acc.id) }] };
    if (st === 'other') return { label: `Hooks${who}: apontam para outra pasta, atualizar…`, click: () => installHooks(true, acc.id) };
    return { label: `Instalar hooks do Claude Code${who}…`, click: () => installHooks(true, acc.id) };
  });
}

// Primeira execução do app instalado: liga a inicialização e oferece os hooks
async function firstRun() {
  if (!app.isPackaged || cfg.packagedInit) return;
  cfg = S.saveConfig({ packagedInit: true });
  setStartup(true);
  if (H.status(HOOKS_DIR, undefined, NATIVE_HOOK) !== 'ok') await installHooks(true);
}

function makeTrayIcon() {
  return nativeImage.createFromBuffer(makePng(32), { scaleFactor: 2 });
}

// Atualização automática: espera um momento em que o painel não está em uso
// (sem pergunta pendente, sem o mouse em cima, sem arrastar) e reinicia já atualizado.
let autoInstallTimer = null;
function scheduleAutoInstall() {
  if (autoInstallTimer) return;
  autoInstallTimer = setInterval(() => {
    if (!cfg.autoUpdate || U.state().status !== 'ready') { clearInterval(autoInstallTimer); autoInstallTimer = null; return; }
    if (drag || animTimer || sliding || (lastState?.pending?.length || 0) > 0) return;
    if (win && !win.isDestroyed() && win.isVisible()) {
      const p = screen.getCursorScreenPoint();
      const b = win.getBounds();
      if (p.x >= b.x - 20 && p.x < b.x + b.width + 20 && p.y >= b.y - 20 && p.y < b.y + b.height + 20) return;
    }
    if (settingsWin && !settingsWin.isDestroyed() && settingsWin.isFocused()) return;
    clearInterval(autoInstallTimer); autoInstallTimer = null;
    notify(`update-auto-${U.state().version}`, 'Claude Monitor atualizando', `Instalando a versão ${U.state().version}; o monitor volta sozinho em instantes.`, 0);
    setTimeout(() => U.install(), 1500);
  }, 20000);
}

function updateMenuItem() {
  const u = U.state();
  if (u.status === 'ready') return { label: `Atualizar para ${u.version} e reiniciar`, click: () => U.install() };
  if (u.status === 'downloading') return { label: `Baixando ${u.version || 'atualização'}… ${u.percent}%`, enabled: false };
  if (u.status === 'dev') return { label: 'Atualizações: só no app instalado', enabled: false };
  return { label: 'Procurar atualizações', click: () => U.check() };
}

function buildTrayMenu() {
  return Menu.buildFromTemplate([
    { label: 'Abrir o painel', click: openFull },
    { label: 'Mostrar / esconder', click: () => (win.isVisible() ? win.hide() : raiseWindow()) },
    { label: 'Configurações…', click: openSettings },
    updateMenuItem(),
    { type: 'separator' },
    { label: 'Sempre visível', type: 'checkbox', checked: !!cfg.alwaysOnTop, click: () => setPref({ alwaysOnTop: !cfg.alwaysOnTop }) },
    {
      label: 'Posição',
      submenu: [['right', 'Direita'], ['left', 'Esquerda'], ['top', 'Topo (centro)'], ['bottom', 'Inferior (centro)']].map(([v, label]) => ({
        label, type: 'radio', checked: (cfg.side || 'right') === v, click: () => setPref({ side: v }),
      })),
    },
    { label: 'Recolhido', type: 'checkbox', checked: !!cfg.collapsed, enabled: !autoHideOn(), click: () => setPref({ collapsed: !cfg.collapsed }) },
    { label: 'Ocultar automaticamente (abre com o mouse)', type: 'checkbox', checked: !!cfg.autoHide && !!cfg.snapEdges, enabled: !!cfg.snapEdges, click: () => setPref({ autoHide: !cfg.autoHide }) },
    {
      label: 'Modo mini',
      submenu: [['mini', 'Mini (medidores)'], ['edge', 'Escondido na borda (abre com o mouse)']].map(([v, label]) => ({
        label, type: 'radio', checked: (cfg.miniStyle || 'mini') === v, enabled: v === 'mini' || !!cfg.snapEdges, click: () => setPref({ miniStyle: v }),
      })),
    },
    { label: 'Grudar nas bordas', type: 'checkbox', checked: !!cfg.snapEdges, click: () => setPref({ snapEdges: !cfg.snapEdges }) },
    { label: 'Monitor', submenu: displayList().map((m) => ({ label: m.label, type: 'radio', checked: m.id === disp().id, click: () => setPref({ displayId: m.id }) })) },
    { label: 'Iniciar com o Windows', type: 'checkbox', checked: startupEnabled(), click: () => setStartup(!startupEnabled()) },
    {
      label: 'Janela de contexto',
      submenu: [[200000, '200k'], [400000, '400k'], [1000000, '1M'], [0, 'Automático (200k → 1M)']].map(([v, label]) => ({
        label, type: 'radio', checked: (cfg.contextWindow || 0) === v,
        click: () => { cfg = S.saveConfig({ contextWindow: v }); tray.setContextMenu(buildTrayMenu()); scheduleTick(0); notifySettings(); },
      })),
    },
    { type: 'separator' },
    ...hooksMenuItem(),
    { type: 'separator' },
    { label: 'Abrir pasta de dados', click: () => shell.openPath(S.STATE_DIR) },
    { label: 'Sair', click: () => { app.isQuitting = true; app.quit(); } },
  ]);
}

function displayList() {
  const prim = screen.getPrimaryDisplay().id;
  return screen.getAllDisplays().map((d, i) => ({
    id: d.id,
    label: `Monitor ${i + 1}${d.id === prim ? ' (principal)' : ''} · ${d.size.width}×${d.size.height}`,
  }));
}

function setPref(patch) {
  // outro monitor: a posição solta é recalculada lá
  if ('displayId' in patch && patch.displayId !== cfg.displayId) patch = { ...patch, pos: null, miniPos: null };
  // auto-ocultar: recolher/expandir só espia, não muda a preferência guardada
  // solto não tem auto-ocultar: desligar a borda desliga o auto-ocultar
  if (patch.snapEdges === false) patch = { ...patch, autoHide: false };
  if (patch.autoHide === true && !(patch.snapEdges ?? cfg.snapEdges)) { const { autoHide, ...r } = patch; patch = r; }
  if (autoHideOn() && 'collapsed' in patch && !('autoHide' in patch) && !('snapEdges' in patch) && !('miniStyle' in patch)) {
    const { collapsed, ...rest } = patch;
    if (Object.keys(rest).length) cfg = S.saveConfig(rest);
    peek(!collapsed);
    if (tray) tray.setContextMenu(buildTrayMenu());
    return;
  }
  if ('autoHide' in patch || 'miniStyle' in patch) peeking = false;
  cfg = S.saveConfig(patch);
  applyWindowPrefs();
  if (tray) tray.setContextMenu(buildTrayMenu());
  notifySettings();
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
    if (autoHideOn()) peek(true);
    else if (cfg.collapsed) setPref({ collapsed: false });
    showWindow();
    if (!cfg.alwaysOnTop) { win.setAlwaysOnTop(true, 'floating'); win.flashFrame(true); }
    const s = state.sessions.find((x) => x.id === p.session_id);
    notify(`pend-${p.id}`, p.kind === 'question' ? 'Claude tem uma pergunta' : 'Claude pede aprovação',
      `${s?.title || 'Sessão'}: ${p.kind === 'question' ? p.questions?.[0]?.question || '' : p.summary || p.tool_name}`, 0);
  }
  if (!state.pending.length && !cfg.alwaysOnTop && !(autoHideOn() && peeking) && win?.isAlwaysOnTop()) { win.setAlwaysOnTop(false); win.flashFrame(false); }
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

const watchers = new Map(); // pasta normalizada -> FSWatcher
function startWatchers() {
  const watch = (dir, opts, filter, create = true) => {
    const k = S.normPath(dir);
    if (watchers.has(k)) return;
    try {
      if (create) fs.mkdirSync(dir, { recursive: true });
      else if (!fs.existsSync(dir)) return;
      const w = fs.watch(dir, opts, (_ev, file) => { if (!file || filter(String(file))) scheduleTick(); });
      w.on('error', () => {});
      watchers.set(k, w);
    } catch (e) {
      console.error('watch', dir, e.message);
    }
  };
  // sessions/, pending/, answers/, ratelimits*.json; ignora o que o próprio monitor grava
  watch(S.STATE_DIR, { recursive: true }, (f) => !/heartbeat|usage-cache|config.json|.tmp$/.test(f));
  // transcripts de cada conta (a principal é criada se faltar; as extras só se existirem)
  for (const acc of accounts()) watch(path.join(acc.dir, 'projects'), { recursive: true }, (f) => f.endsWith('.jsonl'), acc.main);
}

// Som quando uma sessão termina de responder (Trabalhando -> Pronto)
const prevStatus = new Map();
let statusSeeded = false;
function checkDoneSound(state) {
  let play = false;
  for (const s of state.sessions) {
    const p = prevStatus.get(s.id);
    if (statusSeeded && (p === 'working' || p === 'stalled') && s.status === 'done') play = true;
    prevStatus.set(s.id, s.status);
  }
  statusSeeded = true;
  const snd = cfg.soundOnDone;
  if (play && snd && snd !== 'none' && win && !win.isDestroyed()) win.webContents.send('play-sound', { name: snd, volume: cfg.soundVolume });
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
    state.config.collapsed = effCollapsed();
    state.config.edge = edgeOn();
    state.update = U.state();
    applyDetected(state);
    lastState = state;
    if (win && !win.isDestroyed()) win.webContents.send('state', state);
    checkAutoContinue(state);
    checkDoneSound(state);
    if (isTop() && win && !win.isDestroyed() && !effCollapsed() && !animTimer && !sliding) {
      const b = bounds();
      const cur = win.getBounds();
      if (b.width !== cur.width || b.x !== cur.x || b.height !== cur.height) placeWindow(b);
    }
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

// ---------- configurações ----------
const THEMES = ['black', 'graphite', 'midnight', 'amethyst', 'forest', 'wine', 'ocean', 'light', 'coffee', 'amber', 'rose', 'indigo', 'sky', 'rust', 'neon', 'sand'];
const CARD_KEYS = ['activity', 'context', 'stats', 'spark', 'buttons', 'footer'];
const WINDOW_KEYS = ['alwaysOnTop', 'side', 'collapsed', 'autoHide', 'snapEdges', 'displayId', 'theme', 'miniStyle'];
const BOOL_KEYS = ['autoUpdate', 'alwaysOnTop', 'collapsed', 'autoHide', 'snapEdges', 'autoApprove', 'autoContinue', 'usageApi', 'questionsInMonitor', 'permissionsInMonitor'];
const NUM_KEYS = {
  soundVolume: [0, 100],
  autoContinueDelaySec: [0, 1800], usageApiIntervalSec: [30, 3600], activeWindowMin: [10, 1440],
  questionTimeoutSec: [30, 3600], permissionTimeoutSec: [30, 3600],
};
const ALERT_NUM = { contextWarnPct: [10, 100], contextCritPct: [10, 100], limitWarnPct: [10, 100], burnTokensPerMin: [1000, 10000000] };

ipcMain.handle('get-settings', () => {
  const c = S.loadConfig();
  const { sessionAutoApprove, sessionAutoContinue, dismissedSessions, pos, miniPos, packagedInit, ...rest } = c;
  const accs = S.accountList(c).map((a) => ({
    id: a.id, main: !!a.main, name: a.name, dir: a.dir, scheme: a.scheme,
    hooks: H.status(HOOKS_DIR, a.dir, NATIVE_HOOK), login: fs.existsSync(path.join(a.dir, '.credentials.json')),
  }));
  return {
    cfg: { ...rest, displayId: disp().id }, displays: displayList(), startup: startupEnabled(), hooks: H.status(HOOKS_DIR, undefined, NATIVE_HOOK), nativeHook: !!NATIVE_HOOK, dataDir: S.STATE_DIR, version: app.getVersion(), update: U.state(),
    accounts: accs, detected: detectAccountDirs(accs), schemes: Object.entries(SCHEMES).map(([id, v]) => [id, v.label]),
  };
});

// Outras pastas de configuração do Claude Code na pasta do usuário (ex.: ~/.claude-codium)
function detectAccountDirs(known) {
  const have = new Set(known.map((a) => S.normPath(a.dir)));
  const out = [];
  try {
    for (const f of fs.readdirSync(S.HOME)) {
      if (!/^\.claude/i.test(f) || /^\.claude-monitor$/i.test(f)) continue;
      const dir = path.join(S.HOME, f);
      if (have.has(S.normPath(dir))) continue;
      try {
        if (!fs.statSync(dir).isDirectory()) continue;
        if (fs.existsSync(path.join(dir, '.credentials.json')) || fs.existsSync(path.join(dir, 'projects'))) out.push(dir);
      } catch {}
    }
  } catch {}
  return out;
}
ipcMain.handle('pick-account-dir', async () => {
  const r = await dialog.showOpenDialog(settingsWin && !settingsWin.isDestroyed() ? settingsWin : undefined, {
    title: 'Pasta de configuração do Claude Code da outra conta (CLAUDE_CONFIG_DIR)',
    defaultPath: S.HOME, properties: ['openDirectory', 'showHiddenFiles'],
  });
  return r.canceled ? null : r.filePaths[0] || null;
});

ipcMain.handle('save-settings', (_e, patch = {}) => {
  const out = {};
  const errors = {};
  const num = (v, [lo, hi]) => { const n = Math.round(Number(v)); return Number.isFinite(n) ? Math.min(hi, Math.max(lo, n)) : null; };
  for (const k of BOOL_KEYS) if (k in patch) out[k] = !!patch[k];
  if ('side' in patch) out.side = ['left', 'right', 'top', 'bottom'].includes(patch.side) ? patch.side : 'right';
  if ('miniStyle' in patch) out.miniStyle = patch.miniStyle === 'edge' ? 'edge' : 'mini';
  // contas: nome, pasta de configuração do Claude Code e o app (VS Code ou VSCodium)
  if (patch.mainAccount && typeof patch.mainAccount === 'object') {
    const m = {};
    if ('name' in patch.mainAccount) m.name = String(patch.mainAccount.name || '').trim().slice(0, 40) || 'Principal';
    if ('scheme' in patch.mainAccount) m.scheme = SCHEMES[patch.mainAccount.scheme] ? patch.mainAccount.scheme : 'vscode';
    if (Object.keys(m).length) out.mainAccount = m;
  }
  if (Array.isArray(patch.accounts)) {
    const list = [];
    const bad = [];
    for (const a of patch.accounts) {
      const dir = String(a?.dir || '').trim();
      if (!dir) continue;
      if (!path.isAbsolute(dir) || !fs.existsSync(dir) || !fs.statSync(dir).isDirectory()) { bad.push(dir); continue; }
      if (S.normPath(dir) === S.normPath(S.CLAUDE_DIR)) { bad.push(`${dir} (é a conta principal)`); continue; }
      if (list.some((x) => S.normPath(x.dir) === S.normPath(dir))) continue;
      list.push({ name: String(a.name || '').trim().slice(0, 40) || path.basename(dir), dir, scheme: SCHEMES[a.scheme] ? a.scheme : 'vscode' });
    }
    if (bad.length) errors.accounts = `Pasta inválida: ${bad.join(' · ')}`;
    out.accounts = list;
  }
  if ('displayId' in patch) { const id = Number(patch.displayId); if (screen.getAllDisplays().some((d) => d.id === id)) out.displayId = id; }
  if ('theme' in patch) out.theme = THEMES.includes(patch.theme) ? patch.theme : 'black';
  if (patch.cards && typeof patch.cards === 'object') {
    const c = {};
    for (const k of CARD_KEYS) if (k in patch.cards) c[k] = !!patch.cards[k];
    if (Object.keys(c).length) out.cards = c;
  }
  if ('soundOnDone' in patch) out.soundOnDone = ['none', 'chime', 'drop', 'chord', 'pop', 'soft', 'marimba', 'ping', 'harp', 'bowl', 'rise', 'bubble', 'digital'].includes(patch.soundOnDone) ? patch.soundOnDone : 'none';
  for (const [k, r] of Object.entries(NUM_KEYS)) if (k in patch) { const n = num(patch[k], r); if (n !== null) out[k] = n; }
  if ('contextWindow' in patch) { const n = Number(patch.contextWindow); if ([0, 200000, 400000, 1000000].includes(n)) out.contextWindow = n; }
  if (patch.alerts && typeof patch.alerts === 'object') {
    const a = {};
    if ('notify' in patch.alerts) a.notify = !!patch.alerts.notify;
    for (const [k, r] of Object.entries(ALERT_NUM)) if (k in patch.alerts) { const n = num(patch.alerts[k], r); if (n !== null) a[k] = n; }
    if (Object.keys(a).length) out.alerts = a;
  }
  if (Array.isArray(patch.autoApproveExclude)) {
    const list = patch.autoApproveExclude.map((x) => String(x).trim()).filter(Boolean);
    const bad = list.filter((x) => { try { new RegExp(x, 'i'); return false; } catch { return true; } });
    if (bad.length) errors.autoApproveExclude = `Expressão inválida: ${bad.join(' · ')}`;
    else out.autoApproveExclude = list;
  }
  if ('startup' in patch) setStartup(!!patch.startup);
  if ('accounts' in out) setTimeout(startWatchers, 0);

  const winPatch = {};
  for (const k of WINDOW_KEYS) if (k in out) { winPatch[k] = out[k]; delete out[k]; }
  if (Object.keys(out).length) cfg = S.saveConfig(out);
  if (Object.keys(winPatch).length) setPref(winPatch);
  else if (tray) tray.setContextMenu(buildTrayMenu());
  scheduleTick(0);
  return { ok: !Object.keys(errors).length, errors };
});
ipcMain.handle('open-settings', () => { openSettings(); return true; });
ipcMain.handle('focus-session', async (_e, { sessionId, entrypoint }) => {
  if (!/^[0-9a-f-]{36}$/i.test(String(sessionId))) return { ok: false };
  if (!/vscode/i.test(entrypoint || '')) return { ok: false, msg: 'Essa sessão não é do VS Code: abra-a no próprio Claude' };
  const sc = await sessionScheme(sessionId);
  try { await shell.openExternal(`${sc}://anthropic.claude-code/open?session=${encodeURIComponent(sessionId)}`); return { ok: true }; }
  catch (e) { return { ok: false, msg: `Não deu para abrir o ${SCHEMES[sc].label}` }; }
});
ipcMain.on('drag-start', (_e, p) => startDrag(p?.x || 0, p?.y || 0));
ipcMain.on('drag-end', () => stopDrag());
ipcMain.handle('update-check', () => { U.check(); return U.state(); });
ipcMain.handle('update-install', () => U.install());
ipcMain.handle('hooks-install', async (_e, accountId) => { await installHooks(false, accountId || 'main'); return H.status(HOOKS_DIR, accountById(accountId).dir, NATIVE_HOOK); });
ipcMain.handle('hooks-uninstall', async (_e, accountId) => { await uninstallHooks(accountId || 'main'); return H.status(HOOKS_DIR, accountById(accountId).dir, NATIVE_HOOK); });
ipcMain.handle('open-data-dir', () => { shell.openPath(S.STATE_DIR); return true; });
ipcMain.handle('set-pref', (_e, patch) => {
  const allowed = {};
  for (const k of ['alwaysOnTop', 'side', 'collapsed', 'autoHide', 'snapEdges', 'miniStyle']) if (k in patch) allowed[k] = patch[k];
  if ('side' in allowed && !['left', 'right', 'top', 'bottom'].includes(allowed.side)) delete allowed.side;
  if ('miniStyle' in allowed) allowed.miniStyle = allowed.miniStyle === 'edge' ? 'edge' : 'mini';
  if ('autoHide' in allowed) allowed.autoHide = !!allowed.autoHide;
  if ('snapEdges' in allowed) allowed.snapEdges = !!allowed.snapEdges;
  setPref(allowed);
  return true;
});
ipcMain.handle('set-auto-continue', (_e, { sessionId, value }) => {
  if (sessionId) cfg = S.saveConfig({ sessionAutoContinue: { [sessionId]: !!value } });
  else cfg = S.saveConfig({ autoContinue: !!value });
  tick();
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

function typeInVsCode(command, text, scheme = 'vscode') {
  return new Promise((resolve) => {
    const { execFile } = require('child_process');
    const args = [
      '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
      '-File', path.join(SCRIPTS_DIR, 'send-to-vscode.ps1'), '-Command', command,
      '-Process', SCHEMES[scheme]?.proc || 'Code',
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
  return sendToSession(sessionId, command, entrypoint, topic, { source: ins.source, topics: ins.topics || [] });
});

async function sendToSession(sessionId, command, entrypoint, topic = '', more = {}) {
  const line = topic ? `${command} ${topic}` : command;
  const extra = { line, ...more };
  if (/vscode/i.test(entrypoint || '')) {
    const sc = await sessionScheme(sessionId);
    try {
      await shell.openExternal(`${sc}://anthropic.claude-code/open?session=${encodeURIComponent(sessionId)}`);
      const code = await typeInVsCode(command, topic, sc);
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
}

// Retomar depois do limite: a resposta parou por falta de limite e a sessão tem a chave
// ligada. Passado o reset (+ folga), digita "continue" na sessão do VS Code.
// Uma sessão por vez; se o VS Code não vier para a frente, tenta de novo a cada 3 min (até 5x).
const resumeTries = new Map();
let resuming = false;
async function checkAutoContinue(state) {
  if (resuming) return;
  const now = Date.now();
  for (const s of state.sessions) {
    const lh = s.limitHit;
    if (!lh || !s.autoContinue) continue;
    const lw = lh.type === 'seven_day' ? state.limits.sevenDay : state.limits.fiveHour;
    const resetAt = lh.resetsAt || lw?.resetsAt;
    if (!resetAt || now < resetAt + (cfg.autoContinueDelaySec || 60) * 1000) continue;
    let r = resumeTries.get(s.id);
    if (!r || r.hitTs !== lh.ts) { r = { hitTs: lh.ts, tries: 0, nextAt: 0 }; resumeTries.set(s.id, r); }
    if (r.tries >= 5 || now < r.nextAt) continue;
    r.tries++;
    r.nextAt = now + 3 * 60000;
    if (!/vscode/i.test(s.entrypoint || '')) {
      r.tries = 5;
      notify(`resume-${s.id}-${lh.ts}`, 'Limite do Claude renovado', `${s.title}: digite "continue" para retomar (só no VS Code o monitor digita sozinho).`, 0);
      continue;
    }
    resuming = true;
    try {
      const res = await sendToSession(s.id, 'continue', s.entrypoint);
      if (res.mode === 'sent') notify(`resume-${s.id}-${lh.ts}`, 'Claude retomado', `${s.title}: "continue" enviado depois do reset do limite.`, 0);
      else if (r.tries >= 5) notify(`resume-fail-${s.id}-${lh.ts}`, 'Não deu para retomar o Claude', `${s.title}: o VS Code não veio para a frente. "continue" está copiado: cole na sessão.`, 0);
    } finally {
      resuming = false;
    }
    return;
  }
}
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
ipcMain.handle('side-height', (_e, h) => {
  h = Math.round(Number(h) || 0);
  if (h > 0 && Math.abs(h - sideHeight) > 2) {
    sideHeight = h;
    if (!isTop() && !effCollapsed() && win && !animTimer && !sliding && !drag) placeWindow(bounds());
  }
  return true;
});
ipcMain.handle('top-height', (_e, sz) => {
  const h = Math.round(Number(sz?.h ?? sz) || 0);
  const w = Math.round(Number(sz?.w) || 0);
  let changed = false;
  if (h > 0 && Math.abs(h - topHeight) > 2) { topHeight = h; changed = true; }
  if (w > 0 && Math.abs(w - topWidth) > 2) { topWidth = w; changed = true; }
  if (changed && isTop() && !effCollapsed() && win && !animTimer && !sliding && !drag) placeWindow(bounds());
  return true;
});
ipcMain.handle('mini-height', (_e, sz) => {
  const w = Math.round(Number(sz?.w) || 0);
  const h = Math.round(Number(sz?.h ?? sz) || 0);
  let changed = false;
  if (sz?.top) {
    if (w > 0 && Math.abs(w - miniWidthTop) > 1) { miniWidthTop = w; changed = true; }
    if (h > 0 && Math.abs(h - miniHeightTop) > 1) { miniHeightTop = h; changed = true; }
  } else if (h > 0 && Math.abs(h - miniHeight) > 1) { miniHeight = h; changed = true; }
  if (changed && effCollapsed() && win && !animTimer && !sliding) placeWindow(bounds());
  return true;
});

app.whenReady().then(() => {
  NATIVE_HOOK = prepareNativeHook();
  migrateHooks();
  setTimeout(cleanupNativeHooks, 60000);
  createWindow();
  tray = new Tray(makeTrayIcon());
  if (!app.isPackaged) global.monitorDev = { tray, BrowserWindow, screen }; // testes em desenvolvimento (inspector)
  tray.setToolTip('Claude Monitor');
  tray.setContextMenu(buildTrayMenu());
  // Clique na bandeja: oculto → abre o monitor pequeno na lateral; pequeno → expande; expandido → oculta.
  // No Windows um duplo clique chega como clique + duplo clique + clique: o clique simples
  // espera um instante para ver se vem o duplo, e o clique que fecha o duplo é ignorado.
  let clickTimer = null;
  let lastDbl = 0;
  tray.on('click', () => {
    if (Date.now() - lastDbl < 600) return;
    clearTimeout(clickTimer);
    clickTimer = setTimeout(() => { clickTimer = null; trayClick(); }, 250);
  });
  tray.on('double-click', () => {
    lastDbl = Date.now();
    clearTimeout(clickTimer); clickTimer = null;
    openFull();
  });
  screen.on('display-metrics-changed', applyWindowPrefs);
  screen.on('display-removed', applyWindowPrefs);
  screen.on('display-added', () => { if (tray) tray.setContextMenu(buildTrayMenu()); });
  tick();
  setInterval(tick, POLL_MS);
  startWatchers();
  firstRun();
  U.init((st) => {
    if (tray) tray.setContextMenu(buildTrayMenu());
    notifySettings();
    if (st.status === 'ready') {
      if (cfg.autoUpdate) scheduleAutoInstall();
      else notify(`update-${st.version}`, `Claude Monitor ${st.version} pronto`, 'Clique em "Atualizar" no painel para reiniciar já na versão nova.', 0);
    }
    scheduleTick(0);
  });
});

app.on('before-quit', () => {
  app.isQuitting = true;
  try { fs.unlinkSync(S.FILES.heartbeat); } catch {}
});
app.on('window-all-closed', (e) => e.preventDefault());
