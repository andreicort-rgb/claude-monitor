// Tela de configurações: cada mudança grava na hora (o main valida e aplica).
(() => {
  const api = window.monitor || mockApi();
  const $ = (id) => document.getElementById(id);
  const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);

  const THEMES = [
    ['black', 'Preto', '#0b0b0d', '#d97757'], ['graphite', 'Grafite', '#26282d', '#a3b1c6'],
    ['midnight', 'Meia-noite', '#0f1628', '#5b9cf0'], ['amethyst', 'Ametista', '#1b1229', '#a78bfa'],
    ['forest', 'Floresta', '#0f1d17', '#4cc38a'], ['wine', 'Vinho', '#241016', '#e0607e'],
    ['ocean', 'Oceano', '#0b1e25', '#2ec4c4'], ['light', 'Claro', '#f4f3ef', '#c45a38'],
    ['coffee', 'Café', '#21180f', '#c8956b'], ['amber', 'Âmbar', '#1f1808', '#f5b83d'],
    ['rose', 'Rosa', '#24111c', '#f472b6'], ['indigo', 'Índigo', '#13132e', '#818cf8'],
    ['sky', 'Céu', '#0e1b29', '#38bdf8'], ['rust', 'Ferrugem', '#23110a', '#ea6a35'],
    ['neon', 'Neon', '#0b0818', '#e040fb'], ['sand', 'Areia', '#efe6d4', '#b0702a'],
  ];

  const SECTIONS = [
    {
      title: 'Aparência',
      items: [
        { k: 'theme', type: 'theme', label: 'Tema' },
      ],
    },
    {
      title: 'Janela',
      items: [
        { k: 'alwaysOnTop', type: 'bool', label: 'Sempre visível', help: 'Fica acima das outras janelas.' },
        { k: 'side', type: 'select', label: 'Posição', options: [['right', 'Direita'], ['left', 'Esquerda'], ['top', 'Topo (centro)'], ['bottom', 'Inferior (centro)']], help: 'No topo e na parte inferior, o modo mini vira uma faixa horizontal e os cards aparecem lado a lado.' },
        { k: 'snapEdges', type: 'bool', label: 'Grudar nas bordas', help: 'Grudado, o mini desliza pela borda (arraste-o). Solto, o painel e o mini vão para qualquer lugar. Também pelo botão ao lado da engrenagem.' },
        { k: 'displayId', type: 'display', label: 'Monitor', help: 'Ou arraste a janela até o outro monitor.' },
        { k: 'autoHide', type: 'bool', label: 'Ocultar automaticamente', disabledIf: (c) => !c.snapEdges, help: 'Fica no modo mini e abre o painel ao passar o mouse. Só com "Grudar nas bordas" ligado.' },
        { k: 'miniStyle', type: 'select', label: 'Modo mini', options: [['mini', 'Mini (medidores)'], ['edge', 'Escondido na borda']], disabledIf: (c) => !c.snapEdges, help: 'Escondido na borda: fica só uma tira fina na borda da tela; encoste o mouse nela para abrir o painel. Só com "Grudar nas bordas" ligado.' },
        { k: 'collapsed', type: 'bool', label: 'Recolhido (modo mini)', disabledIf: (c) => (c.autoHide || c.miniStyle === 'edge') && c.snapEdges, help: 'Com o ocultar automático ou o modo escondido na borda, quem decide é o mouse.' },
        { k: 'startup', type: 'bool', label: 'Iniciar com o Windows' },
      ],
    },
    {
      title: 'Sessões',
      items: [
        { k: 'autoApprove', type: 'bool', label: 'Autoaprovar em sessões novas', help: 'Cada card tem a sua chave; esta é a posição inicial.' },
        { k: 'autoContinue', type: 'bool', label: 'Retomar em sessões novas', help: 'Quando a resposta parar por falta de limite, digita "continue" no VS Code depois do reset.' },
        { k: 'autoContinueDelaySec', type: 'number', label: 'Folga depois do reset', unit: 's', min: 0, max: 1800 },
        { k: 'contextWindow', type: 'select', label: 'Janela de contexto da barra', options: [[200000, '200k'], [400000, '400k'], [1000000, '1M'], [0, 'Automático (200k → 1M)']] },
        { k: 'activeWindowMin', type: 'number', label: 'Mostrar sessões ativas nos últimos', unit: 'min', min: 10, max: 1440 },
      ],
    },
    {
      title: 'Cards',
      items: [
        { k: 'cards.activity', type: 'bool', label: 'O que está fazendo agora' },
        { k: 'cards.context', type: 'bool', label: 'Barra de contexto' },
        { k: 'cards.stats', type: 'bool', label: 'Números de tokens (tok/min, saída, total)' },
        { k: 'cards.spark', type: 'bool', label: 'Gráfico dos últimos 30 min' },
        { k: 'cards.buttons', type: 'bool', label: 'Botões /compact e /clear' },
        { k: 'cards.footer', type: 'bool', label: 'Rodapé com retomar e autoaprovar' },
      ],
    },
    {
      title: 'Perguntas e aprovações',
      items: [
        { k: 'questionsInMonitor', type: 'bool', label: 'Responder perguntas do Claude no monitor' },
        { k: 'permissionsInMonitor', type: 'bool', label: 'Aprovar permissões no monitor', help: 'Desligado: o que não for autoaprovado volta para o Claude Code.' },
        { k: 'autoApproveExclude', type: 'lines', label: 'Nunca autoaprovar (regras de proteção)', help: 'Uma expressão regular por linha, sem diferenciar maiúsculas, testada contra "ferramenta + entrada". O que casar vai para o modal em vez de ser autoaprovado. A regra de RDB barra só escrita (set/kill/merge em global, UPDATE/DELETE, %Save…); leitura passa.' },
        { k: 'questionTimeoutSec', type: 'number', label: 'Esperar resposta de pergunta por', unit: 's', min: 30, max: 3600 },
        { k: 'permissionTimeoutSec', type: 'number', label: 'Esperar aprovação por', unit: 's', min: 30, max: 3600 },
      ],
    },
    {
      title: 'Limites de uso',
      items: [
        { k: 'usageApi', type: 'bool', label: 'Consultar a API de uso', help: 'Sem ela, os medidores vêm só da statusline das sessões abertas.' },
        { k: 'usageApiIntervalSec', type: 'number', label: 'Atualizar a cada', unit: 's', min: 30, max: 3600, help: 'Se a API pedir pausa (429), os medidores passam a ser estimados pelos tokens gastos desde a última leitura (aparecem com ≈).' },
      ],
    },
    {
      title: 'Rede',
      items: [
        { k: 'proxyMode', type: 'select', label: 'Proxy para as atualizações', options: [['manual', 'Manual (endereço abaixo)'], ['windows', 'O do Windows'], ['none', 'Sem proxy']], help: 'Entra com o login do Windows, sem pedir senha. Para testar: Atualizações → Procurar atualizações.' },
        { k: 'proxyHost', type: 'text', label: 'Endereço IP do proxy', disabledIf: (c) => c.proxyMode !== 'manual' },
        { k: 'proxyPort', type: 'number', label: 'Porta', min: 1, max: 65535, disabledIf: (c) => c.proxyMode !== 'manual' },
      ],
    },
    {
      title: 'Alertas',
      items: [
        { k: 'alerts.notify', type: 'bool', label: 'Notificações do Windows' },
        { k: 'alerts.limitWarnPct', type: 'number', label: 'Avisar quando o limite passar de', unit: '%', min: 10, max: 100 },
        { k: 'alerts.contextWarnPct', type: 'number', label: 'Contexto: atenção a partir de', unit: '%', min: 10, max: 100 },
        { k: 'alerts.contextCritPct', type: 'number', label: 'Contexto: notificar a partir de', unit: '%', min: 10, max: 100 },
        { k: 'alerts.burnTokensPerMin', type: 'number', label: 'Consumo alto a partir de', unit: 'tok/min', min: 1000, max: 10000000 },
      ],
    },
    {
      title: 'Som',
      items: [
        { k: 'soundOnDone', type: 'sound', label: 'Quando o Claude terminar de responder' },
        { k: 'soundVolume', type: 'number', label: 'Volume', unit: '%', min: 0, max: 100 },
      ],
    },
  ];

  let data = null;

  const get = (k) => k.split('.').reduce((o, p) => o?.[p], k === 'startup' ? { startup: data.startup } : data.cfg);
  const patchFor = (k, v) => {
    const [a, b] = k.split('.');
    return b ? { [a]: { [b]: v } } : { [a]: v };
  };

  let savedTimer = null;
  async function save(k, v) {
    const r = await api.saveSettings(patchFor(k, v));
    const errEl = document.querySelector(`[data-err="${k}"]`);
    if (errEl) errEl.textContent = r?.errors?.[k] || '';
    if (!r?.ok) return; // mantém o que foi digitado para corrigir
    {
      $('saved').classList.add('show');
      clearTimeout(savedTimer);
      savedTimer = setTimeout(() => $('saved').classList.remove('show'), 1400);
    }
    await load(); // valores já validados (ex.: número fora da faixa)
  }

  function control(it) {
    const v = get(it.k);
    if (it.type === 'bool') return `<label class="switch"><input type="checkbox" data-k="${it.k}" ${v ? 'checked' : ''}><i></i></label>`;
    if (it.type === 'select') {
      return `<select data-k="${it.k}">${it.options.map(([val, lab]) => `<option value="${esc(val)}" ${String(val) === String(v) ? 'selected' : ''}>${esc(lab)}</option>`).join('')}</select>`;
    }
    if (it.type === 'theme') {
      return `<div class="themes">${THEMES.map(([id, name, c1, c2]) => `<button class="sw ${id === (v || 'black') ? 'sel' : ''}" data-theme-pick="${id}" title="${esc(name)}" style="--c1:${c1};--c2:${c2}"></button>`).join('')}</div>`;
    }
    if (it.type === 'display') {
      const opts = (data.displays || []).map((d) => `<option value="${esc(d.id)}" ${String(d.id) === String(v) ? 'selected' : ''}>${esc(d.label)}</option>`).join('');
      return `<select data-k="${it.k}">${opts}</select>`;
    }
    if (it.type === 'sound') {
      const opts = (window.MONITOR_SOUNDS || []).map(([val, lab]) => `<option value="${val}" ${val === v ? 'selected' : ''}>${esc(lab)}</option>`).join('');
      return `<div class="num"><select data-k="${it.k}">${opts}</select><button class="btn" data-act="play" title="Ouvir">▶</button></div>`;
    }
    if (it.type === 'text') return `<input type="text" class="txt" data-k="${it.k}" value="${esc(v ?? '')}" spellcheck="false">`;
    if (it.type === 'number') return `<div class="num"><input type="number" data-k="${it.k}" value="${esc(v)}" min="${it.min}" max="${it.max}"><span>${esc(it.unit || '')}</span></div>`;
    return '';
  }

  function row(it) {
    const dis = it.disabledIf?.(data.cfg) ? ' disabled' : '';
    const help = it.help ? `<small>${esc(it.help)}</small>` : '';
    if (it.type === 'lines') {
      return `<div class="row col"><div class="lbl"><b>${esc(it.label)}</b>${help}</div>
        <textarea data-k="${it.k}" spellcheck="false">${esc((get(it.k) || []).join('\n'))}</textarea>
        <div class="err" data-err="${it.k}"></div></div>`;
    }
    return `<div class="row${dis}"><div class="lbl"><b>${esc(it.label)}</b>${help}</div>${control(it)}</div>`;
  }

  function updateSection() {
    const u = data.update || {};
    const txt = {
      dev: 'Rodando pelo código-fonte: atualização só no app instalado.',
      idle: 'Ainda não procurou.',
      checking: 'Procurando…',
      none: 'Você está na versão mais nova.',
      downloading: `Baixando a versão ${u.version || ''}… ${u.percent || 0}%`,
      ready: `Versão ${u.version} pronta${data.cfg.autoUpdate ? ': instala sozinha quando o painel não estiver em uso' : ' para instalar'}.`,
      error: `Não deu para procurar: ${u.error || ''}`,
    }[u.status] || '';
    const btn = u.status === 'ready'
      ? '<button class="btn" data-act="update-install">Atualizar e reiniciar</button>'
      : u.status === 'dev' ? '' : `<button class="btn" data-act="update-check" ${u.status === 'checking' || u.status === 'downloading' ? 'disabled' : ''}>Procurar atualizações</button>`;
    return `<section class="sec"><h2>Atualizações</h2><div class="box">
      <div class="row"><div class="lbl"><b>Atualizar sozinho</b><small>Versão nova no GitHub é baixada e instalada automaticamente, num momento em que você não está mexendo no painel.</small></div><label class="switch"><input type="checkbox" data-k="autoUpdate" ${data.cfg.autoUpdate !== false ? 'checked' : ''}><i></i></label></div>
      <div class="row"><div class="lbl"><b>Versão ${esc(data.version || '')}</b><small>${esc(txt)} As versões novas vêm das releases do GitHub (procura a cada hora).</small></div>${btn}</div>
    </div></section>`;
  }

  // Contas: a principal (~/.claude) e outras pastas de configuração do Claude Code
  function accountsSection() {
    const accs = data.accounts || [];
    const schemes = data.schemes || [['vscode', 'VS Code'], ['vscodium', 'VSCodium']];
    const hooksTag = (st) => (st === 'ok' ? '<span class="tag ok">hooks ok</span>' : st === 'other' ? '<span class="tag warn">hooks em outra pasta</span>' : '<span class="tag warn">sem hooks</span>');
    const rows = accs.map((a) => `<div class="row acc">
      <div class="lbl">
        <input type="text" class="acc-name" data-acc-name="${esc(a.id)}" value="${esc(a.name)}" maxlength="40" title="Nome que aparece no painel">
        <small title="${esc(a.dir)}">${esc(a.dir)}${a.main ? ' · principal' : ''}${a.login ? '' : ' · <span style="color:var(--warn)">sem login</span>'}</small>
      </div>
      <select data-acc-scheme="${esc(a.id)}" title="Onde as sessões desta conta abrem (clique no card, /compact, /clear, retomar)">${schemes.map(([v, l]) => `<option value="${v}" ${v === a.scheme ? 'selected' : ''}>${esc(l)}</option>`).join('')}</select>
      ${hooksTag(a.hooks)}
      <button class="btn" data-act="acc-hooks" data-id="${esc(a.id)}" title="Instala os hooks e a statusline no settings.json desta conta">${a.hooks === 'ok' ? 'Reinstalar' : 'Instalar'}</button>
      ${a.main ? '' : `<button class="btn danger" data-act="acc-remove" data-id="${esc(a.id)}" title="Para de monitorar esta conta (não mexe na pasta)">×</button>`}
    </div>`).join('');
    const det = (data.detected || []).map((d) => `<button class="btn" data-act="acc-add-dir" data-dir="${esc(d)}">+ ${esc(d)}</button>`).join('');
    return `<section class="sec"><h2>Contas do Claude</h2><div class="box">
      <div class="row"><div class="lbl"><b>Mais de uma conta</b><small>Cada conta do Claude Code usa a sua pasta de configuração (variável CLAUDE_CONFIG_DIR, ex.: o VSCodium com outra conta). O monitor mostra os limites de cada uma e marca as sessões com o nome da conta.</small></div></div>
      ${rows}
      <div class="row col"><div class="btns">
        <button class="btn" data-act="acc-add">Adicionar conta…</button>${det}
      </div><div class="err" data-err="accounts"></div></div>
    </div></section>`;
  }
  function extraAccounts(change) {
    return (data.accounts || []).filter((a) => !a.main).map((a) => ({ name: a.name, dir: a.dir, scheme: a.scheme, ...(change?.[a.id] || {}) }));
  }
  async function addAccountDir(dir) {
    if (!dir) return;
    const name = dir.split(/[\\/]/).pop().replace(/^\.claude-?/i, '') || 'Outra conta';
    await save('accounts', [...extraAccounts(), { name, dir, scheme: /codium/i.test(dir) ? 'vscodium' : 'vscode' }]);
  }

  function hooksSection() {
    const st = data.hooks;
    const tag = st === 'ok' ? '<span class="tag ok">instalados</span>'
      : st === 'other' ? '<span class="tag warn">apontam para outra pasta</span>'
        : '<span class="tag warn">não instalados</span>';
    return `<section class="sec"><h2>Hooks e dados</h2><div class="box">
      <div class="row"><div class="lbl"><b>Hooks do Claude Code</b><small>Status das sessões, autoaprovação e perguntas no monitor. Mexe no ~/.claude/settings.json, com backup. ${data.nativeHook ? 'Rodam como executável nativo (sem Node.js).' : 'Rodam com o Node.js.'}</small></div>${tag}</div>
      <div class="row"><div class="btns">
        <button class="btn" data-act="install">${st === 'ok' ? 'Reinstalar' : 'Instalar'} hooks</button>
        ${st === 'none' ? '' : '<button class="btn danger" data-act="uninstall">Remover hooks…</button>'}
        <button class="btn" data-act="data">Abrir pasta de dados</button>
      </div></div>
    </div></section>`;
  }

  function render() {
    const scroll = $('form').scrollTop;
    const focused = document.activeElement?.dataset?.k;
    $('form').innerHTML = SECTIONS.map((s) => `<section class="sec"><h2>${esc(s.title)}</h2><div class="box">${s.items.map(row).join('')}</div></section>`).join('') + accountsSection() + updateSection() + hooksSection();
    $('form').scrollTop = scroll;
    if (focused) document.querySelector(`[data-k="${focused}"]`)?.focus();
    $('version').textContent = `Claude Monitor ${data.version || ''}`;
  }

  async function load() {
    data = await api.getSettings();
    document.body.dataset.theme = data.cfg.theme || 'black';
    // não redesenha por cima de um campo que está sendo digitado
    const a = document.activeElement;
    if (a && (a.tagName === 'TEXTAREA' || a.type === 'number' || a.type === 'text')) return;
    render();
  }

  document.addEventListener('change', (e) => {
    const nm = e.target.dataset.accName;
    const sc = e.target.dataset.accScheme;
    if (nm || sc) {
      const id = nm || sc;
      const field = nm ? { name: e.target.value } : { scheme: e.target.value };
      if (nm) e.target.blur();
      if (id === 'main') save('mainAccount', field);
      else save('accounts', extraAccounts({ [id]: field }));
      return;
    }
    const k = e.target.dataset.k;
    if (!k) return;
    if (e.target.type === 'checkbox') save(k, e.target.checked);
    else if (e.target.tagName === 'SELECT') {
      save(k, k === 'contextWindow' || (k === 'displayId' && /^\d+$/.test(e.target.value)) ? Number(e.target.value) : e.target.value);
      if (k === 'soundOnDone') window.playMonitorSound?.(e.target.value, data.cfg.soundVolume);
    }
    else if (e.target.type === 'number') { e.target.blur(); save(k, Number(e.target.value)); }
    else if (e.target.type === 'text') { e.target.blur(); save(k, e.target.value); }
    else if (e.target.tagName === 'TEXTAREA') save(k, e.target.value.split('\n'));
  });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && (e.target.type === 'number' || e.target.type === 'text')) e.target.blur();
  });
  document.addEventListener('click', async (e) => {
    const act = e.target.closest('[data-act]')?.dataset.act;
    if (act === 'install') { await api.installHooks(); load(); }
    if (act === 'uninstall') { await api.uninstallHooks(); load(); }
    if (act === 'data') api.openDataDir();
    const accId = e.target.closest('[data-id]')?.dataset.id;
    if (act === 'acc-add') addAccountDir(await api.pickAccountDir?.());
    if (act === 'acc-add-dir') addAccountDir(e.target.closest('[data-dir]').dataset.dir);
    if (act === 'acc-remove') save('accounts', extraAccounts().filter((a) => (data.accounts.find((x) => x.id === accId) || {}).dir !== a.dir));
    if (act === 'acc-hooks') { await api.installHooks(accId); load(); }
    const pick = e.target.closest('[data-theme-pick]')?.dataset.themePick;
    if (pick) { document.body.dataset.theme = pick; save('theme', pick); }
    if (act === 'update-check') { await api.checkUpdate?.(); load(); }
    if (act === 'update-install') api.installUpdate?.();
    if (act === 'play') window.playMonitorSound?.(data.cfg.soundOnDone, data.cfg.soundVolume);
  });
  api.onSettingsChanged?.(load);
  api.onTheme?.((t) => { document.body.dataset.theme = t || 'black'; });
  load();

  // Pré-visualização no navegador (sem Electron)
  function mockApi() {
    const cfg = {
      alwaysOnTop: true, side: 'right', collapsed: false, autoHide: false, snapEdges: true,
      autoApprove: true, autoContinue: false, autoContinueDelaySec: 60, contextWindow: 400000, activeWindowMin: 240,
      questionsInMonitor: true, permissionsInMonitor: true, questionTimeoutSec: 600, permissionTimeoutSec: 300,
      usageApi: true, usageApiIntervalSec: 60, autoUpdate: true, soundOnDone: 'chime', soundVolume: 60,
      alerts: { notify: true, limitWarnPct: 80, contextWarnPct: 60, contextCritPct: 80, burnTokensPerMin: 60000 },
      autoApproveExclude: ['rm\\s+-[a-z]*r[a-z]*f', 'git\\s+push\\b[^"]*(--force|-f\\b)', 'RDB\\d'],
    };
    cfg.theme = 'black'; cfg.displayId = 1; cfg.cards = { activity: true, context: true, stats: true, spark: true, buttons: true, footer: true };
    const st = { cfg, startup: true, hooks: 'ok', version: 'dev',
      accounts: [{ id: 'main', main: true, name: 'Principal', dir: 'C:\\Users\\voce\\.claude', scheme: 'vscode', hooks: 'ok', login: true },
        { id: 'abc', name: 'VSCodium', dir: 'C:\\Users\\voce\\.claude-codium', scheme: 'vscodium', hooks: 'none', login: true }],
      detected: ['C:\\Users\\voce\\.claude-teste'], schemes: [['vscode', 'VS Code'], ['vscodium', 'VSCodium']], displays: [{ id: 1, label: 'Monitor 1 (principal) · 1920×1080' }, { id: 2, label: 'Monitor 2 · 2560×1440' }] };
    return {
      getSettings: async () => JSON.parse(JSON.stringify(st)),
      saveSettings: async (p) => {
        for (const [k, v] of Object.entries(p)) {
          if (k === 'startup') st.startup = v;
          else if (k === 'alerts') Object.assign(cfg.alerts, v);
          else if (k === 'cards') Object.assign(cfg.cards, v);
          else if (k === 'autoApproveExclude') {
            const bad = v.filter((x) => { try { new RegExp(x); return false; } catch { return true; } });
            if (bad.length) return { ok: false, errors: { autoApproveExclude: `Expressão inválida: ${bad.join(' · ')}` } };
            cfg[k] = v.filter(Boolean);
          } else cfg[k] = v;
        }
        return { ok: true, errors: {} };
      },
      installHooks: async () => 'ok', uninstallHooks: async () => 'none', openDataDir: async () => true,
    };
  }
})();
