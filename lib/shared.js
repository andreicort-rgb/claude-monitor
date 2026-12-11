// Caminhos, configuração e utilitários compartilhados entre o app Electron e os hooks.
const fs = require('fs');
const path = require('path');
const os = require('os');
const crypto = require('crypto');

const HOME = os.homedir();
const STATE_DIR = process.env.CLAUDE_MONITOR_DIR || path.join(HOME, '.claude-monitor');
const CLAUDE_DIR = process.env.CLAUDE_CONFIG_DIR || path.join(HOME, '.claude');

const DIRS = {
  sessions: path.join(STATE_DIR, 'sessions'),
  pending: path.join(STATE_DIR, 'pending'),
  answers: path.join(STATE_DIR, 'answers'),
};

const FILES = {
  config: path.join(STATE_DIR, 'config.json'),
  heartbeat: path.join(STATE_DIR, 'heartbeat'),
  ratelimits: path.join(STATE_DIR, 'ratelimits.json'),
  credentials: path.join(CLAUDE_DIR, '.credentials.json'),
  projects: path.join(CLAUDE_DIR, 'projects'),
};

const DEFAULT_CONFIG = {
  // Autoaprovação: valor padrão para sessões novas e valor por sessão (id -> bool)
  autoApprove: true,
  sessionAutoApprove: {},
  // Retomar sozinho: quando a resposta parar por falta de limite, digita "continue"
  // na sessão do VS Code logo depois do reset. Padrão para sessões novas e por sessão.
  autoContinue: false,
  sessionAutoContinue: {},
  autoContinueDelaySec: 60, // folga depois do horário de reset
  // Som quando uma sessão termina de responder: none | chime | drop | chord | pop | soft
  soundOnDone: 'chime',
  autoUpdate: true,  // versão nova baixada: instala sozinho quando o painel não está em uso
  soundVolume: 60,
  // Cards fechados à mão: id -> quando. Voltam se a sessão receber um pedido novo.
  dismissedSessions: {},
  // Nunca autoaprova quando "ferramenta + entrada" casar com um destes regex (vai para o modal)
  autoApproveExclude: [
    'rm\\s+-[a-z]*r[a-z]*f',
    'Remove-Item[^"]*-Recurse',
    'git\\s+push\\b[^"]*(--force|-f\\b)',
    'git\\s+reset\\s+--hard',
    'git\\s+clean\\s+-[a-z]*f',
    // escrita (set/kill/merge em global, UPDATE/DELETE, %Save…) numa base RDB; leitura passa
    '^(?=[\\s\\S]*RDB\\d)(?=[\\s\\S]*(\\b(set|s|kill|k|zkill|merge|m)\\s+\\^|\\b(insert\\s+into|delete\\s+from|truncate\\s+table)\\b|\\bupdate\\s+\\S+\\s+set\\b|%(Save|Delete|DeleteId|KillExtent)\\(|"mode"\\s*:\\s*"(set|put|kill|delete)"))',
    'DROP\\s+(TABLE|DATABASE)',
    'global_kill',
  ],
  // Perguntas e aprovações respondidas no monitor
  questionsInMonitor: true,
  permissionsInMonitor: true,
  questionTimeoutSec: 600,
  permissionTimeoutSec: 300,
  // Consulta o uso do plano na API do Claude Code (token local do ~/.claude/.credentials.json)
  usageApi: true,
  // proxy para baixar atualizações (versão Tauri): manual | windows | none
  proxyMode: 'manual',
  proxyHost: '192.168.15.250',
  proxyPort: 3128,
  usageApiIntervalSec: 60, // mínimo 30; com 429 entra a pausa e o monitor estima pelos transcripts
  // Contas do Claude: a principal é a pasta ~/.claude (ou CLAUDE_CONFIG_DIR);
  // as extras são outras pastas de configuração (ex.: VSCodium com CLAUDE_CONFIG_DIR próprio)
  mainAccount: { name: 'Principal', scheme: 'vscode' },
  accounts: [],       // [{ name, dir, scheme: 'vscode' | 'vscodium' }]
  // Janela
  alwaysOnTop: true,
  side: 'right',      // right | left | top | bottom (top/bottom: centro, mini horizontal)
  collapsed: false,
  autoHide: false,   // fica no modo mini e abre o painel ao passar o mouse
  miniStyle: 'mini', // mini (medidores) | edge (escondido na borda: só uma tira; o mouse abre o painel)
  snapEdges: true,   // grudado na borda da tela; desligado, dá para arrastar
  pos: null,         // posição livre do painel (snapEdges desligado)
  miniPos: null,     // posição livre do modo mini
  displayId: null,   // monitor da janela grudada (null = principal)
  edgeAlong: 0.5,    // posição do mini ao longo da borda (0 a 1)
  theme: 'black',    // black | graphite | midnight | amethyst | forest | wine | ocean | light
  // O que aparece nos cards
  cards: { activity: false, context: true, stats: false, spark: false, buttons: false, footer: true },
  // Sessões e alertas
  activeWindowMin: 240,
  // Tamanho da janela de contexto usado na barra. 0 = automático (200k, ou 1M se passar de 200k)
  contextWindow: 400000,
  alerts: {
    notify: true,
    contextWarnPct: 60,
    contextCritPct: 80,
    burnTokensPerMin: 60000,
    limitWarnPct: 80,
  },
};

function ensureDirs() {
  for (const d of Object.values(DIRS)) fs.mkdirSync(d, { recursive: true });
}

function readJSON(file, fallback = null) {
  try {
    return JSON.parse(fs.readFileSync(file, 'utf8'));
  } catch {
    return fallback;
  }
}

function writeJSON(file, obj) {
  const tmp = `${file}.${process.pid}.${Date.now()}.tmp`;
  const data = JSON.stringify(obj, null, 2);
  try {
    fs.writeFileSync(tmp, data);
    fs.renameSync(tmp, file);
  } catch {
    try { fs.unlinkSync(tmp); } catch {}
    fs.writeFileSync(file, data);
  }
}

function deepMerge(base, over) {
  if (!over || typeof over !== 'object' || Array.isArray(over)) return over === undefined ? base : over;
  const out = { ...base };
  for (const [k, v] of Object.entries(over)) {
    out[k] = base && typeof base[k] === 'object' && !Array.isArray(base[k]) ? deepMerge(base[k], v) : v;
  }
  return out;
}

function loadConfig() {
  return deepMerge(DEFAULT_CONFIG, readJSON(FILES.config, {}));
}

function saveConfig(patch) {
  ensureDirs();
  const cur = readJSON(FILES.config, {});
  const next = deepMerge(cur, patch);
  writeJSON(FILES.config, next);
  return deepMerge(DEFAULT_CONFIG, next);
}

function monitorAlive() {
  try {
    return Date.now() - fs.statSync(FILES.heartbeat).mtimeMs < 15000;
  } catch {
    return false;
  }
}

// ---------- contas ----------
// Caminho comparável (Windows não diferencia maiúsculas; barras dos dois tipos)
function normPath(p) {
  return path.resolve(String(p || '')).replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase();
}
function accountKey(dir) {
  return crypto.createHash('sha1').update(normPath(dir)).digest('hex').slice(0, 10);
}
// Pasta de configuração a partir do transcript: <dir>/projects/<projeto>/<sessão>.jsonl
function configDirOfTranscript(tp) {
  if (!tp) return null;
  const d = path.dirname(path.dirname(path.dirname(String(tp))));
  return path.basename(path.dirname(path.dirname(String(tp)))).toLowerCase() === 'projects' ? d : null;
}
// Limites gravados pela statusline: um arquivo por pasta de configuração
function ratelimitsFile(dir) {
  return path.join(STATE_DIR, `ratelimits-${accountKey(dir)}.json`);
}
// Principal + extras, sem repetir pasta
function accountList(cfg) {
  const out = [];
  const seen = new Set();
  const add = (a) => {
    const k = accountKey(a.dir);
    if (seen.has(k)) return;
    seen.add(k);
    out.push({ ...a, key: k, prefix: normPath(path.join(a.dir, 'projects')) + '/' });
  };
  const m = cfg?.mainAccount || {};
  add({ id: 'main', main: true, name: m.name || 'Principal', dir: CLAUDE_DIR, scheme: m.scheme || 'vscode' });
  for (const a of Array.isArray(cfg?.accounts) ? cfg.accounts : []) {
    if (a && a.dir) add({ id: accountKey(a.dir), name: a.name || path.basename(a.dir), dir: a.dir, scheme: a.scheme || 'vscode' });
  }
  return out;
}
function accountOfPath(accounts, tp) {
  if (!tp) return accounts[0];
  const n = normPath(tp);
  return accounts.find((a) => n.startsWith(a.prefix)) || accounts[0];
}

function safeId(s) {
  return String(s || 'desconhecida').replace(/[^a-zA-Z0-9_-]/g, '_');
}

module.exports = {
  HOME, STATE_DIR, CLAUDE_DIR, DIRS, FILES, DEFAULT_CONFIG,
  ensureDirs, readJSON, writeJSON, loadConfig, saveConfig, monitorAlive, safeId, deepMerge,
  normPath, accountKey, configDirOfTranscript, ratelimitsFile, accountList, accountOfPath,
};
