// Atualização pelas releases do GitHub (electron-updater).
// Procura ao abrir e a cada hora, baixa em segundo plano e deixa pronta:
// um clique em "Atualizar" reinicia o monitor já na versão nova.
const { app } = require('electron');

const state = { status: app.isPackaged ? 'idle' : 'dev', version: null, percent: 0, error: null, checkedAt: null, current: app.getVersion() };
let au = null;
let onChange = () => {};

function set(patch) {
  Object.assign(state, patch);
  onChange({ ...state });
}

function init(cb) {
  onChange = cb || onChange;
  if (!app.isPackaged) return; // rodando pelo código-fonte: não há o que atualizar
  try {
    ({ autoUpdater: au } = require('electron-updater'));
  } catch (e) {
    set({ status: 'error', error: 'electron-updater ausente' });
    return;
  }
  au.autoDownload = true;
  au.autoInstallOnAppQuit = true;
  au.logger = null;
  au.on('checking-for-update', () => set({ status: 'checking', error: null }));
  au.on('update-available', (i) => set({ status: 'downloading', version: i?.version || null, percent: 0 }));
  au.on('update-not-available', () => set({ status: 'none', checkedAt: Date.now() }));
  au.on('download-progress', (p) => set({ status: 'downloading', percent: Math.round(p?.percent || 0) }));
  au.on('update-downloaded', (i) => set({ status: 'ready', version: i?.version || state.version, percent: 100, checkedAt: Date.now() }));
  au.on('error', (e) => set({ status: 'error', error: String(e?.message || e).split('\n')[0].slice(0, 160), checkedAt: Date.now() }));
  setTimeout(check, 15000);
  setInterval(check, 3600 * 1000); // a cada hora
}

function check() {
  if (!au || state.status === 'downloading' || state.status === 'ready') return;
  au.checkForUpdates().catch((e) => set({ status: 'error', error: String(e?.message || e).split('\n')[0].slice(0, 160) }));
}

function install() {
  if (!au || state.status !== 'ready') return false;
  app.isQuitting = true;
  setImmediate(() => au.quitAndInstall(true, true)); // instala em silêncio e abre de novo
  return true;
}

module.exports = { init, check, install, state: () => ({ ...state }) };
