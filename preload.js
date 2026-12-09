const { contextBridge, ipcRenderer } = require('electron');

contextBridge.exposeInMainWorld('monitor', {
  onState: (cb) => ipcRenderer.on('state', (_e, s) => cb(s)),
  onPrefs: (cb) => ipcRenderer.on('prefs', (_e, p) => cb(p)),
  getState: () => ipcRenderer.invoke('get-state'),
  setPref: (patch) => ipcRenderer.invoke('set-pref', patch),
  setAutoApprove: (sessionId, value) => ipcRenderer.invoke('set-auto-approve', { sessionId, value }),
  dismissSession: (sessionId) => ipcRenderer.invoke('dismiss-session', sessionId),
  sessionCommand: (sessionId, command, entrypoint, text) => ipcRenderer.invoke('session-command', { sessionId, command, entrypoint, text }),
  answer: (id, payload) => ipcRenderer.invoke('answer', { id, payload }),
  release: (id) => ipcRenderer.invoke('release', { id }),
  refreshUsage: () => ipcRenderer.invoke('refresh-usage'),
  openPath: (p) => ipcRenderer.invoke('open-path', p),
  hide: () => ipcRenderer.invoke('hide'),
  setMiniHeight: (h) => ipcRenderer.invoke('mini-height', h),
});
