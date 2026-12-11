/* Ponte para o app em Tauri: expõe o mesmo window.monitor do preload do Electron,
   chamando os comandos do Rust. No Electron o preload já definiu window.monitor e isto não faz nada. */
(function () {
  const T = window.__TAURI__;
  if (window.monitor || !T) return;
  const invoke = (cmd, args) => T.core.invoke(cmd, args || {});
  const on = (name, cb) => { T.event.listen(name, (e) => cb(e.payload)); };
  window.monitor = {
    onState: (cb) => on('state', cb),
    onPrefs: (cb) => on('prefs', cb),
    getState: () => invoke('get_state'),
    setPref: (patch) => invoke('set_pref_cmd', { patch }),
    setAutoApprove: (sessionId, value) => invoke('set_auto_approve', { sessionId, value }),
    setAutoContinue: (sessionId, value) => invoke('set_auto_continue', { sessionId, value }),
    getSettings: () => invoke('get_settings'),
    saveSettings: (patch) => invoke('save_settings', { patch }),
    openSettings: () => invoke('open_settings_cmd'),
    focusSession: (sessionId, entrypoint) => invoke('focus_session', { sessionId, entrypoint }),
    checkUpdate: () => invoke('update_check'),
    installUpdate: () => invoke('update_install'),
    installHooks: (accountId) => invoke('hooks_install', { accountId: accountId || null }),
    uninstallHooks: (accountId) => invoke('hooks_uninstall', { accountId: accountId || null }),
    pickAccountDir: () => invoke('pick_account_dir'),
    openDataDir: () => invoke('open_data_dir'),
    onSettingsChanged: (cb) => on('settings-changed', () => cb()),
    onPlaySound: (cb) => on('play-sound', cb),
    onTheme: (cb) => on('theme', cb),
    onSlide: (cb) => on('slide', cb),
    slideAck: (seq) => invoke('slide_ack', { seq }),
    dragStart: (x, y) => invoke('drag_start', { x, y }),
    dragEnd: () => invoke('drag_end'),
    pointerHeld: (on) => invoke('pointer_held', { on: !!on }),
    dismissSession: (sessionId) => invoke('dismiss_session', { sessionId }),
    sessionCommand: (sessionId, command, entrypoint) => invoke('session_command', { sessionId, command, entrypoint: entrypoint || null }),
    answer: (id, payload) => invoke('answer', { id, payload }),
    release: (id) => invoke('release', { id }),
    refreshUsage: () => invoke('refresh_usage'),
    openPath: (p) => invoke('open_path', { path: p }),
    hide: () => invoke('hide'),
    setMiniHeight: (h) => invoke('mini_height', { size: h }),
    setTopHeight: (h) => invoke('top_height', { size: h }),
    setSideHeight: (h) => invoke('side_height', { h }),
  };
})();
