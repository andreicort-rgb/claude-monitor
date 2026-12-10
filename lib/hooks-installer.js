// Registra/remove os hooks e a statusline do Claude Monitor no ~/.claude/settings.json.
// Usado pelo script (npm run install-hooks) e pelo app instalado (menu da bandeja).
// Sempre faz backup e nunca remove hooks de outros apps.
const fs = require('fs');
const path = require('path');
const { execSync } = require('child_process');
const S = require('./shared');

// settings.json da conta (pasta de configuração do Claude Code); padrão: a principal
const SETTINGS = path.join(S.CLAUDE_DIR, 'settings.json');
const settingsOf = (claudeDir) => (claudeDir ? path.join(claudeDir, 'settings.json') : SETTINGS);
const MARK = 'monitor-hook.js';
const EVENTS_ASYNC = [
  'SessionStart', 'UserPromptSubmit', 'PreToolUse', 'PostToolUse', 'PostToolUseFailure',
  'Notification', 'Stop', 'StopFailure', 'SubagentStop', 'PreCompact', 'SessionEnd',
];

const fwd = (p) => p.replace(/\\/g, '/');

// Node.js do sistema (o hook roda fora do Electron)
function findNode() {
  if (!process.versions.electron) return process.execPath;
  try {
    const out = execSync('where node', { encoding: 'utf8', windowsHide: true });
    const first = out.split(/\r?\n/).find((l) => l.trim().toLowerCase().endsWith('node.exe'));
    if (first) return first.trim();
  } catch {}
  const guess = 'C:\\Program Files\\nodejs\\node.exe';
  return fs.existsSync(guess) ? guess : null;
}

function backup(tag, SETTINGS) {
  if (!fs.existsSync(SETTINGS)) return null;
  const bak = `${SETTINGS}.bak-monitor-${tag}-${new Date().toISOString().replace(/[:.]/g, '-')}`;
  fs.copyFileSync(SETTINGS, bak);
  return bak;
}

// 'none' | 'ok' | 'other' (instalado apontando para outra pasta)
function status(hooksDir, claudeDir) {
  const s = S.readJSON(settingsOf(claudeDir), {});
  const txt = JSON.stringify(s.hooks?.PermissionRequest || []);
  if (!txt.includes(MARK)) return 'none';
  return txt.toLowerCase().includes(fwd(path.join(hooksDir, MARK)).toLowerCase()) ? 'ok' : 'other';
}

function install({ hooksDir, node = findNode(), forceStatusline = false, claudeDir } = {}) {
  const SETTINGS = settingsOf(claudeDir);
  if (claudeDir && !fs.existsSync(claudeDir)) throw new Error(`Pasta da conta não existe: ${claudeDir}`);
  const log = [];
  if (!node) throw new Error('Node.js não encontrado. Instale o Node 18+ (os hooks rodam com ele).');
  const hookScript = fwd(path.join(hooksDir, 'monitor-hook.js'));
  const slScript = fwd(path.join(hooksDir, 'statusline.js'));
  if (!fs.existsSync(hookScript)) throw new Error(`Hook não encontrado: ${hookScript}`);

  const settings = S.readJSON(SETTINGS, {});
  const bak = backup('install', SETTINGS);
  if (bak) log.push(`Backup: ${bak}`);
  settings.hooks = settings.hooks || {};

  const addHook = (event, hook, matcher = '') => {
    const list = settings.hooks[event] || [];
    for (const g of list) g.hooks = (g.hooks || []).filter((h) => !JSON.stringify(h).includes(MARK));
    settings.hooks[event] = list.filter((g) => g.hooks.length);
    settings.hooks[event].push({ matcher, hooks: [hook] });
  };
  for (const ev of EVENTS_ASYNC) {
    addHook(ev, { type: 'command', command: node, args: [hookScript], async: true, timeout: 10 });
  }
  // Síncrono: precisa devolver a decisão (autoaprovar / resposta do modal)
  addHook('PermissionRequest', { type: 'command', command: node, args: [hookScript], timeout: 900 }, '*');

  if (!settings.statusLine || forceStatusline || JSON.stringify(settings.statusLine).includes('statusline.js')) {
    settings.statusLine = { type: 'command', command: `"${node}" "${slScript}"`, padding: 0 };
    log.push('Statusline do monitor instalada (aparece no Claude Code do terminal).');
  } else {
    log.push('Já existe outra statusline: mantida.');
  }

  S.writeJSON(SETTINGS, settings);
  S.ensureDirs();
  log.push(`Hooks registrados em ${SETTINGS}`);
  const others = (settings.hooks.PermissionRequest || []).filter((g) => !JSON.stringify(g).includes(MARK));
  if (others.length) {
    log.push('Atenção: há outros hooks de PermissionRequest (ex.: Clawd, BurnClaw). Se algum também segurar a aprovação, vale quem decidir primeiro.');
  }
  log.push('Abra uma sessão nova do Claude Code para os hooks valerem.');
  return log;
}

function uninstall(claudeDir) {
  const SETTINGS = settingsOf(claudeDir);
  const settings = S.readJSON(SETTINGS, null);
  if (!settings) return ['settings.json não encontrado.'];
  backup('uninstall', SETTINGS);
  let removed = 0;
  for (const [ev, list] of Object.entries(settings.hooks || {})) {
    for (const g of list) {
      const before = (g.hooks || []).length;
      g.hooks = (g.hooks || []).filter((h) => !JSON.stringify(h).includes(MARK));
      removed += before - g.hooks.length;
    }
    settings.hooks[ev] = list.filter((g) => g.hooks.length);
    if (!settings.hooks[ev].length) delete settings.hooks[ev];
  }
  const log = [];
  if (settings.statusLine && JSON.stringify(settings.statusLine).includes('statusline.js')) {
    delete settings.statusLine;
    log.push('Statusline do monitor removida.');
  }
  S.writeJSON(SETTINGS, settings);
  log.push(`${removed} hook(s) do Claude Monitor removido(s).`);
  return log;
}

module.exports = { install, uninstall, status, findNode, SETTINGS, settingsOf };
