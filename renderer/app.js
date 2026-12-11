/* Claude Monitor: interface do painel lateral. */
(function () {
  const $ = (id) => document.getElementById(id);
  const api = window.monitor || createMock();

  let state = null;
  let modalId = null;
  let lastSig = '';          // pedido aberto no modal
  const dismissed = new Set(); // pedidos que o usuário fechou ("responder no Claude")

  // ---------- utilitários ----------
  const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const clamp = (v, a, b) => Math.max(a, Math.min(b, v));
  // verde (0%) → amarelo (50%) → vermelho (100%)
  const heat = (pct) => `hsl(${Math.round(130 * (1 - clamp(pct, 0, 100) / 100))}, 68%, 52%)`;
  const fmtK = (n) => {
    if (n == null) return '—';
    if (n >= 1e6) return (n / 1e6).toFixed(1).replace('.', ',') + 'M';
    if (n >= 1e3) return (n / 1e3).toFixed(n >= 1e4 ? 0 : 1).replace('.', ',') + 'k';
    return String(Math.round(n));
  };
  const DIAS = ['dom', 'seg', 'ter', 'qua', 'qui', 'sex', 'sáb'];
  const hhmm = (d) => d.toLocaleTimeString('pt-BR', { hour: '2-digit', minute: '2-digit' });
  function until(ms) {
    if (ms <= 0) return 'agora';
    const m = Math.round(ms / 60000);
    const d = Math.floor(m / 1440), h = Math.floor((m % 1440) / 60), mm = m % 60;
    if (d) return `${d}d ${h}h`;
    if (h) return `${h}h${String(mm).padStart(2, '0')}`;
    return `${mm} min`;
  }
  function ago(ts) {
    if (!ts) return '';
    const s = Math.round((Date.now() - ts) / 1000);
    if (s < 60) return `${s}s atrás`;
    if (s < 3600) return `${Math.round(s / 60)} min atrás`;
    return `${Math.round(s / 3600)}h atrás`;
  }
  const shortModel = (m) => (m || '').replace(/^claude-/, '').replace(/-\d{8}$/, '').replace(/-(\d+)-(\d+)/, ' $1.$2');

  // ---------- gauges ----------
  function arcPath(cx, cy, r, a0, a1) {
    const p = (a) => [cx + r * Math.cos(a), cy + r * Math.sin(a)];
    const [x0, y0] = p(a0), [x1, y1] = p(a1);
    const large = a1 - a0 > Math.PI ? 1 : 0;
    return `M${x0.toFixed(2)},${y0.toFixed(2)} A${r},${r} 0 ${large} 1 ${x1.toFixed(2)},${y1.toFixed(2)}`;
  }
  function gaugeSVG(pct, { size = 120, stroke = 9, label = '', mini = false, est = false } = {}) {
    const has = pct != null;
    const v = has ? clamp(pct, 0, 100) : 0;
    const cx = size / 2, cy = size / 2 + (mini ? 2 : 8), r = size / 2 - stroke - 2;
    const start = Math.PI * 0.75, span = Math.PI * 1.5; // 270°
    const end = start + span * (v / 100);
    let ticks = '';
    if (!mini) {
      for (let i = 0; i <= 10; i++) {
        const a = start + span * (i / 10);
        const r1 = r + stroke / 2 + 2, r2 = r1 + (i % 5 === 0 ? 5 : 3);
        ticks += `<line class="g-tick" x1="${cx + r1 * Math.cos(a)}" y1="${cy + r1 * Math.sin(a)}" x2="${cx + r2 * Math.cos(a)}" y2="${cy + r2 * Math.sin(a)}" stroke-opacity="${i % 5 === 0 ? 1 : 0.5}" stroke-width="1"/>`;
      }
    }
    const col = has ? heat(v) : '#555';
    const needleA = end;
    const nx = cx + (r - stroke - 4) * Math.cos(needleA), ny = cy + (r - stroke - 4) * Math.sin(needleA);
    return `<svg viewBox="0 0 ${size} ${size - (mini ? 4 : 10)}">
      ${ticks}
      <path class="g-track" d="${arcPath(cx, cy, r, start, start + span)}" stroke-width="${stroke}" fill="none" stroke-linecap="round"/>
      ${has && v > 0.5 ? `<path d="${arcPath(cx, cy, r, start, end)}" stroke="${col}" stroke-width="${stroke}" fill="none" stroke-linecap="round" style="filter:drop-shadow(0 0 4px ${col})"/>` : ''}
      ${!mini && has ? `<line class="g-needle" x1="${cx}" y1="${cy}" x2="${nx}" y2="${ny}" stroke-width="1.5" stroke-linecap="round"/><circle class="g-hub" cx="${cx}" cy="${cy}" r="3"/>` : ''}
      <text class="g-val${has ? '' : ' none'}" x="${cx}" y="${mini ? cy + 5 : cy + 26}" text-anchor="middle" font-size="${mini ? 14 : 20}" font-weight="600" font-family="Segoe UI, sans-serif">${has ? (est ? '≈' : '') + Math.round(v) + '%' : '—'}</text>
      ${label ? `<text class="g-lbl" x="${cx}" y="${cy + 40}" text-anchor="middle" font-size="9" letter-spacing="1">${label}</text>` : ''}
    </svg>`;
  }

  function renderGauge(el, w, label, weekly) {
    let reset = '<small>sem dados</small>';
    if (w && w.resetsAt) {
      const d = new Date(w.resetsAt);
      const when = weekly ? `${DIAS[d.getDay()]} ${hhmm(d)}` : hhmm(d);
      reset = `reseta ${when}<small>em ${until(w.resetsAt - Date.now())}</small>`;
    } else if (w) reset = '<small>reset desconhecido</small>';
    const has = w && w.pct != null;
    const v = has ? clamp(w.pct, 0, 100) : 0;
    const col = has ? heat(v) : 'var(--faint)';
    el.style.setProperty('--lim', col);
    el.classList.toggle('nodata', !has);
    el.innerHTML = `<div class="gauge-label">${label}</div>
      <div class="lim-num">${has ? `${w.estimated ? '<em>≈</em>' : ''}${Math.round(v)}<span>%</span>` : '—'}</div>
      <div class="lim-bar"><i style="width:${v}%"></i></div>
      <div class="gauge-reset">${reset}</div>`;
  }

  function sparkSVG(data) {
    if (!data || !data.length) return '';
    const w = 120, h = 26, max = Math.max(...data, 1);
    const pts = data.map((v, i) => `${(i / (data.length - 1)) * w},${h - 2 - (v / max) * (h - 4)}`).join(' ');
    return `<svg class="spark" viewBox="0 0 ${w} ${h}" preserveAspectRatio="none">
      <polyline points="0,${h} ${pts} ${w},${h}" fill="rgba(217,119,87,.14)" stroke="none"/>
      <polyline points="${pts}" fill="none" stroke="#d97757" stroke-width="1.3" vector-effect="non-scaling-stroke"/>
    </svg>`;
  }

  // ---------- sessões ----------
  const STATUS = {
    working: 'Trabalhando',
    done: 'Pronto',
    needs_input: 'Precisa de você',
    idle: 'Ociosa',
    stalled: 'Parada?',
    error: 'Erro',
    limited: 'Sem limite',
  };
  const STATUS_COLOR = { working: 'var(--ok)', done: 'var(--info)', needs_input: 'var(--warn)', idle: 'var(--faint)', stalled: 'var(--faint)', error: 'var(--crit)', limited: 'var(--warn)' };

  // Opus com effort alto: selo amarelo piscando (xhigh/max pisca mais rápido)
  function effortFlag(s) {
    const e = (s.effort || '').toLowerCase();
    if (!/opus/i.test(s.model || '') || !['high', 'xhigh', 'max'].includes(e)) return null;
    return e === 'high' ? 'high' : 'ultra';
  }

  // Botões /compact e /clear (no VS Code abrem a sessão com o comando digitado; nos outros, copiam)
  function cmdButtons(s) {
    const vs = /vscode/i.test(s.entrypoint || '');
    const app = s.appLabel || 'VS Code';
    const how = vs ? `Foca a sessão no ${app} e envia o comando` : 'Copia o comando para colar na sessão';
    const hot = (s.context?.pct || 0) >= 60 ? ' hot' : '';
    return `<div class="cmd-row">
      <button class="cmd${hot}" data-cmd="/compact" data-sid="${esc(s.id)}" data-ep="${esc(s.entrypoint || '')}" title="/compact: a IA lista os assuntos tratados desde o último /compact e todos vão na instrução do resumo. ${how}">⇣ /compact</button>
      <button class="cmd${hot}" data-cmd="/clear" data-sid="${esc(s.id)}" data-ep="${esc(s.entrypoint || '')}" title="/clear: começa do zero nesta sessão (o histórico some do contexto). ${how}">⟲ /clear</button>
      <span class="cmd-where">${vs ? esc(app) : 'copiar'}</span>
    </div>`;
  }

  // Retomar: digita "continue" no VS Code depois do reset, se a resposta parou por falta de limite
  function continueTip(s) {
    const vs = /vscode/i.test(s.entrypoint || '');
    const base = 'Retomar sozinho: se a resposta parar por falta de limite, digita "continue" nesta sessão do VS Code assim que o limite renovar.';
    const when = s.limitHit?.resetsAt ? ` Limite volta às ${new Date(s.limitHit.resetsAt).toLocaleTimeString('pt-BR', { hour: '2-digit', minute: '2-digit' })}.` : '';
    return base + when + (vs ? '' : ' Fora do VS Code só avisa.');
  }

  let toastTimer = null;
  function toast(msg, ms = 3500) {
    let el = document.getElementById('toast');
    if (!el) { el = document.createElement('div'); el.id = 'toast'; document.body.appendChild(el); }
    el.textContent = msg;
    el.classList.add('show');
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => el.classList.remove('show'), ms);
  }

  function sessionCard(s) {
    const ctxPct = s.context?.pct ?? 0;
    const ctxCol = ctxPct >= 80 ? 'var(--crit)' : ctxPct >= 60 ? 'var(--warn)' : heat(ctxPct * 0.6);
    const show = { activity: true, context: true, stats: true, spark: true, buttons: true, footer: true, ...(state?.config?.cards || {}) };
    const infoTip = [
      s.version ? `<b>Claude Code</b> v${esc(s.version)}` : '',
      s.model ? `<b>Modelo</b> ${esc(shortModel(s.model))}` : '',
      s.effort ? `<b>Esforço</b> ${esc(s.effort)}` : '',
      s.project ? `<b>Projeto</b> ${esc(s.project)}` : '',
      s.account ? `<b>Conta</b> ${esc(s.account)}` : '',
      s.entrypoint ? `<b>Onde</b> ${esc(/vscode/i.test(s.entrypoint) ? (s.appLabel || 'VS Code') : /desktop/i.test(s.entrypoint) ? 'app desktop' : s.entrypoint)}` : '',
      s.lastPrompt ? `<b>Último pedido</b> ${esc(String(s.lastPrompt).slice(0, 140))}` : '',
    ].filter(Boolean).join('\n');
    const flag = effortFlag(s);
    const flagHtml = flag ? `<span class="effort-flag ${flag}" title="Opus com effort ${esc(s.effort)}: consumo alto por resposta">⚡ ${esc(s.effort.toUpperCase())}</span>` : '';
    const tip = s.lastPrompt ? `Último pedido: ${s.lastPrompt}` : s.title;
    const accHtml = s.account ? `<span class="acc-chip" title="Conta do Claude: ${esc(s.account)}">${esc(s.account)}</span>` : '';
    return `<div class="card ${s.status}" data-id="${esc(s.id)}">
      <div class="card-top">
        <span class="title" title="${esc(tip)}">${esc(s.title)}</span>
        ${accHtml}
        ${flagHtml}
        <span class="info" data-tip="${esc(infoTip)}">?</span>
        <span class="status ${s.status}"><span class="dot"></span>${STATUS[s.status] || s.status}</span>
        <button class="card-close" data-close="${esc(s.id)}" title="Fechar este card (volta se a sessão receber um pedido novo)">×</button>
      </div>
      ${show.activity ? `<div class="activity" title="${esc(s.activity)}"><b>Agora:</b> ${esc(s.activity)}</div>` : ''}
      ${s.pending ? `<button class="answer-btn" data-answer="${esc(s.id)}">Responder (${s.pending})</button>` : ''}
      ${show.context ? `<div class="meter">
        <div class="meter-row"><span>Contexto</span><span><b>${fmtK(s.context?.used)}</b> / ${fmtK(s.context?.size)} · ${Math.round(ctxPct)}%</span></div>
        <div class="bar"><i style="width:${clamp(ctxPct, 0, 100)}%;background:${ctxCol}"></i><span class="mark" style="left:60%"></span><span class="mark" style="left:80%"></span></div>
      </div>` : ''}
      ${show.stats || show.spark ? `<div class="stats">
        ${show.stats ? `<div class="stat"><b>${fmtK(s.burnPerMin)}</b>tok/min</div>
        <div class="stat"><b>${fmtK(s.tokens?.output)}</b>saída</div>
        <div class="stat"><b>${fmtK(s.tokens?.total)}</b>total</div>` : ''}
        ${show.spark ? sparkSVG(s.sparkline) : ''}
      </div>` : ''}
      ${show.buttons ? cmdButtons(s) : ''}
      ${show.footer ? `<div class="card-foot">
        <span class="foot-info">${s.hooked ? (s.autoApproved ? `${s.autoApproved} autoaprovadas · ` : '') + ago(s.updated) : 'sem hook · ' + ago(s.updated)}</span>
        <div class="foot-switches">
          <label class="switch small" title="${esc(continueTip(s))}">
            <span>retomar</span>
            <input type="checkbox" data-continue="${esc(s.id)}" ${s.autoContinue ? 'checked' : ''}><i></i>
          </label>
          <label class="switch small" title="Autoaprovar permissões desta sessão">
            <span>autoaprovar</span>
            <input type="checkbox" data-auto="${esc(s.id)}" ${s.autoApprove ? 'checked' : ''}><i></i>
          </label>
        </div>
      </div>` : ''}
    </div>`;
  }

  function render() {
    if (!state) return;
    const { limits, sessions, config } = state;
    const horiz = config.side === 'top' || config.side === 'bottom';
    document.body.classList.toggle('collapsed', !!config.collapsed);
    document.body.classList.toggle('left', config.side === 'left');
    document.body.classList.toggle('top', horiz); // layout horizontal (topo e inferior)
    document.body.classList.toggle('bottom', config.side === 'bottom');
    // modo mini "escondido na borda": só uma tira fina
    document.body.classList.toggle('edge', !!config.edge && !!config.collapsed);
    document.body.classList.toggle('free', config.snapEdges === false);
    document.body.dataset.theme = config.theme || 'black';
    $('btnDock').classList.toggle('on', config.snapEdges !== false);
    $('btnDock').title = config.snapEdges !== false ? 'Grudado na borda: clique para soltar' : 'Solto: clique para grudar na borda';
    $('btnAutoHide').classList.toggle('on', !!config.autoHide || !!config.edge);
    $('btnAutoHide').classList.toggle('off', config.snapEdges === false);
    $('btnAutoHide').title = config.snapEdges === false ? 'Ocultar automaticamente: só com a janela grudada na borda'
      : config.edge ? 'Escondido na borda (ligado): clique para voltar ao mini com medidores'
        : config.autoHide ? 'Ocultar automaticamente (ligado)' : 'Ocultar automaticamente (desligado)';
    $('btnPin').classList.toggle('on', !!config.alwaysOnTop);
    $('btnPin').title = config.alwaysOnTop ? 'Sempre visível (ligado)' : 'Sempre visível (desligado)';
    $('defaultAuto').checked = !!config.autoApprove;

    // uma linha de medidores por conta (com mais de uma conta configurada)
    const accs = state.accounts && state.accounts.length > 1 ? state.accounts : [{ id: 'main', name: '', limits }];
    const multi = accs.length > 1;
    $('gaugesWrap').innerHTML = accs.map((a, i) => {
      const err = multi && a.limits.error && !/429|pausa|Aguardando/i.test(a.limits.error) && a.limits.source !== 'estimate' && i > 0
        ? `<small title="${esc(a.limits.error)}">${esc(a.limits.error)}</small>` : '';
      return `${multi ? `<div class="acc-name"><span>${esc(a.name)}</span>${err}</div>` : ''}
        <div class="gauges"><div class="gauge-box" data-g="${i}-5"></div><div class="gauge-box" data-g="${i}-7"></div></div>`;
    }).join('');
    accs.forEach((a, i) => {
      renderGauge(document.querySelector(`[data-g="${i}-5"]`), a.limits.fiveHour, 'Sessão 5h', false);
      renderGauge(document.querySelector(`[data-g="${i}-7"]`), a.limits.sevenDay, 'Semana', true);
    });
    // sem aviso de pausa da API: o valor segue estimado pelos tokens (≈) até a próxima leitura
    const src = limits.source === 'statusline' ? 'statusline' : limits.source === 'api' ? 'API de uso' : limits.source === 'estimate' ? '≈ estimado pelos tokens' : 'sem fonte';
    const srcTxt = limits.updated ? `${limits.source === 'estimate' ? src : `fonte: ${src}`} · ${ago(limits.updated)}` : '';
    const realErr = limits.error && !/429|pausa/i.test(limits.error) && limits.source !== 'estimate';
    const errTxt = realErr ? `<span style="color:var(--warn)">${esc(limits.error)}</span>` : '';
    $('source').innerHTML = `<span>${[srcTxt && esc(srcTxt), errTxt].filter(Boolean).join('<br>')}</span><a id="refresh">atualizar</a>`;

    $('sessCount').textContent = sessions.length;
    $('sessions').innerHTML = sessions.length
      ? sessions.map(sessionCard).join('')
      : `<div class="empty">Nenhuma sessão aberta nas últimas horas.<br>Abra o Claude Code e ela aparece aqui.</div>`;
    $('hint').textContent = state.hooksInstalled ? '' : 'Hooks não instalados: status e perguntas ficam limitados. Rode "npm run install-hooks".';

    // recolhido
    const abbr = (n) => esc(String(n || '').slice(0, 4));
    $('miniGauges').innerHTML = accs.map((a) => {
      const l = a.limits;
      return `<div class="mini-acc" title="${esc(a.name || '')}">
        ${multi ? `<div class="mini-acc-name">${abbr(a.name)}</div>` : ''}
        <div class="mini-gauge">${gaugeSVG(l.fiveHour?.pct, { size: 54, stroke: 6, mini: true, est: !!l.fiveHour?.estimated })}5h</div>
        <div class="mini-gauge">${gaugeSVG(l.sevenDay?.pct, { size: 54, stroke: 6, mini: true, est: !!l.sevenDay?.estimated })}sem</div>
      </div>`;
    }).join('');
    $('miniSessions').innerHTML = sessions.map((s) =>
      `<div class="mini-dot ${s.status} ${effortFlag(s) ? 'eff-' + effortFlag(s) : ''}" title="${esc(s.title)} · ${STATUS[s.status] || ''}${s.effort ? ' · effort ' + esc(s.effort) : ''}" style="background:${STATUS_COLOR[s.status]}"></div>`).join('');

    renderUpdate(state.update);
    renderModal();
    // Topo: a janela fica com a altura do conteúdo (card mais alto ou coluna dos medidores)
    if (!horiz) { document.body.style.removeProperty('--gmax'); document.body.style.removeProperty('--gcol'); }
    if (!config.collapsed) requestAnimationFrame(() => measureFull(horiz));
    if (config.collapsed && !config.edge) requestAnimationFrame(() => {
      const r = $('panel').getBoundingClientRect();
      api.setMiniHeight?.({ w: Math.ceil(r.width), h: Math.ceil(r.height), top: horiz });
    });
  }

  // Tamanho do painel aberto (até o último card), mandado ao processo principal.
  // Também roda antes de abrir pelo mouse, com o painel ainda fora da vista, para a janela
  // já abrir no tamanho certo (antes abria grande e encolhia).
  function measureFull(horiz) {
    const top = $('panel').getBoundingClientRect().top;
    const box = $('sessions');
    const last = box.lastElementChild;
    if (horiz) {
      // Topo/Inferior: altura do card mais alto (ou da coluna dos medidores) e largura até o último card
      const cards = [...document.querySelectorAll('#sessions .card, #sessions .empty')];
      const tallest = Math.max(0, ...cards.map((c) => c.scrollHeight + 2));
      const bar = box.scrollWidth > box.clientWidth + 1 ? 10 : 0; // espaço da barra de rolagem
      const right = box.getBoundingClientRect().top - top + tallest + 14 + bar;
      const leftEl = $('hint').textContent ? $('hint') : $('source');
      const left = leftEl.getBoundingClientRect().bottom - top + 10;
      const pl = $('panel').getBoundingClientRect().left;
      const w = last ? last.getBoundingClientRect().right + box.scrollLeft - pl + 10 : 0;
      return api.setTopHeight?.({ h: Math.ceil(Math.max(left, right)), w: Math.ceil(w) });
    }
    const end = last ? last.getBoundingClientRect().bottom + box.scrollTop : box.getBoundingClientRect().top;
    const hint = $('hint').textContent ? $('hint').getBoundingClientRect().height : 0;
    return api.setSideHeight?.(Math.ceil(end - top + 10 + hint));
  }

  // ---------- atualização ----------
  function renderUpdate(u) {
    const bar = $('updateBar');
    const ready = u?.status === 'ready';
    const dl = u?.status === 'downloading';
    bar.classList.toggle('hidden', !ready && !dl);
    $('miniUpdate').classList.toggle('hidden', !ready);
    if (ready) bar.innerHTML = `<span>Versão <b>${esc(u.version)}</b> pronta</span><button class="update-btn" data-update>Atualizar</button>`;
    else if (dl) bar.innerHTML = `<span>Baixando a versão ${esc(u.version || '')}… ${u.percent || 0}%</span>`;
  }

  // ---------- modal ----------
  function nextPending() {
    return (state?.pending || []).find((p) => !dismissed.has(p.id));
  }

  function renderModal() {
    const p = nextPending();
    if (!p) { $('modal').classList.add('hidden'); modalId = null; return; }
    const sess = state.sessions.find((s) => s.id === p.session_id);
    const others = state.pending.filter((x) => x.id !== p.id && !dismissed.has(x.id)).length;
    $('modalQueue').textContent = others ? `+${others} pedido(s) na fila` : '';
    updateTimer(p);
    if (modalId === p.id) return; // já aberto: não perde o que foi digitado
    modalId = p.id;
    $('modalSession').textContent = sess ? sess.title : (p.cwd || '');
    $('modal').classList.remove('hidden');
    if (p.kind === 'question') renderQuestion(p); else renderPermission(p);
  }

  function updateTimer(p) {
    const left = p.created + (p.timeoutSec || 600) * 1000 - Date.now();
    $('modalTimer').textContent = left > 0 ? `${Math.floor(left / 60000)}:${String(Math.floor((left % 60000) / 1000)).padStart(2, '0')}` : '';
  }

  function renderQuestion(p) {
    $('modalKind').textContent = 'Pergunta';
    const qs = p.questions || [];
    const sel = qs.map(() => new Set());
    const other = qs.map(() => '');
    $('modalBody').innerHTML = qs.map((q, i) => `
      <div class="q" data-q="${i}">
        ${q.header ? `<div class="q-head">${esc(q.header)}</div>` : ''}
        <div class="q-text">${esc(q.question)}</div>
        ${(q.options || []).map((o, j) => `<button class="opt" data-q="${i}" data-o="${j}"><b>${esc(o.label)}</b>${o.description ? `<span>${esc(o.description)}</span>` : ''}</button>`).join('')}
        <input class="other" data-q="${i}" placeholder="Outra resposta…">
      </div>`).join('');
    $('modalActions').innerHTML = `
      <button class="btn primary" id="mSend" disabled>Enviar resposta</button>
      <button class="btn ghost" id="mRelease" title="Libera a pergunta para responder na janela do Claude">Responder no Claude</button>`;

    const refresh = () => {
      $('modalBody').querySelectorAll('.opt').forEach((b) => b.classList.toggle('sel', sel[b.dataset.q].has(+b.dataset.o)));
      const ok = qs.every((_, i) => sel[i].size || other[i].trim());
      $('mSend').disabled = !ok;
    };
    $('modalBody').querySelectorAll('.opt').forEach((b) => b.addEventListener('click', () => {
      const i = +b.dataset.q, j = +b.dataset.o;
      if (qs[i].multiSelect) { sel[i].has(j) ? sel[i].delete(j) : sel[i].add(j); }
      else { sel[i].clear(); sel[i].add(j); other[i] = ''; $('modalBody').querySelector(`.other[data-q="${i}"]`).value = ''; }
      refresh();
    }));
    $('modalBody').querySelectorAll('.other').forEach((inp) => inp.addEventListener('input', () => {
      const i = +inp.dataset.q;
      other[i] = inp.value;
      if (inp.value && !qs[i].multiSelect) sel[i].clear();
      refresh();
    }));
    $('mSend').addEventListener('click', () => {
      const answers = {};
      qs.forEach((q, i) => {
        const labels = [...sel[i]].sort().map((j) => q.options[j].label);
        if (other[i].trim()) labels.push(other[i].trim());
        answers[q.question] = labels.join(', ');
      });
      api.answer(p.id, { action: 'answer', answers });
      dismissed.add(p.id); modalId = null; renderModal();
    });
    $('mRelease').addEventListener('click', () => { api.release(p.id); dismissed.add(p.id); modalId = null; renderModal(); });
  }

  function renderPermission(p) {
    $('modalKind').textContent = 'Aprovação';
    const input = JSON.stringify(p.tool_input || {}, null, 2);
    $('modalBody').innerHTML = `
      <div class="perm-summary">${esc(p.summary || p.tool_name)}</div>
      <pre class="tool-input">${esc(input.length > 3000 ? input.slice(0, 3000) + '\n…' : input)}</pre>
      ${p.excludedBy ? `<div class="perm-note">Não foi autoaprovada: casou com a regra de proteção <code>${esc(p.excludedBy)}</code>.</div>` : ''}`;
    $('modalActions').innerHTML = `
      <button class="btn ok" id="mAllow">Aprovar</button>
      <button class="btn danger" id="mDeny">Negar</button>
      <button class="btn ghost" id="mRelease">Decidir no Claude</button>`;
    const done = () => { dismissed.add(p.id); modalId = null; renderModal(); };
    $('mAllow').addEventListener('click', () => { api.answer(p.id, { action: 'allow' }); done(); });
    $('mDeny').addEventListener('click', () => { api.answer(p.id, { action: 'deny' }); done(); });
    $('mRelease').addEventListener('click', () => { api.release(p.id); done(); });
  }

  // ---------- comandos na sessão ----------
  const busy = new Set();
  function runCommand(sid, command, ep) {
    if (busy.has(sid)) return;
    const app = state?.sessions?.find((x) => x.id === sid)?.appLabel || 'VS Code';
    busy.add(sid);
    if (command === '/compact') toast('Identificando com IA os assuntos desta fase…', 60000);
    api.sessionCommand(sid, command, ep).then((r) => {
      busy.delete(sid);
      const what = r?.topics?.length
        ? `/compact com ${r.topics.length} assunto(s)${r.source === 'ia' ? '' : ' (pelos prompts; a IA não respondeu)'}: ${r.topics.join('; ')}`
        : command;
      if (!r?.ok) toast('Não deu para enviar o comando');
      else if (r.mode === 'sent') toast(`${what}. Enviado na sessão do ${app}`, 7000);
      else if (r.mode === 'fallback') toast(`O ${app} não veio para a frente. ${what}. Copiado: cole na sessão`, 8000);
      else toast(`${what}. Copiado: cole na sessão e aperte Enter`, 8000);
    }, () => { busy.delete(sid); toast('Não deu para enviar o comando'); });
  }

  // ---------- eventos ----------
  document.addEventListener('click', (e) => {
    const t = e.target.closest('[data-answer]');
    if (t) {
      const p = state.pending.find((x) => x.session_id === t.dataset.answer);
      if (p) { dismissed.delete(p.id); modalId = null; renderModal(); }
    }
    if (e.target.id === 'refresh') api.refreshUsage();
    if (e.target.closest('[data-update]')) { e.target.textContent = 'Reiniciando…'; api.installUpdate?.(); }
    const cmd = e.target.closest('[data-cmd]');
    if (cmd) {
      const { cmd: command, sid, ep } = cmd.dataset;
      runCommand(sid, command, ep);
    }
    // clique no card (fora de botões e chaves): abre a sessão no VS Code
    const card = e.target.closest('.card');
    if (card && !e.target.closest('button, input, label, a, .info, [data-cmd], [data-close], [data-answer]')) {
      const s = state.sessions.find((x) => x.id === card.dataset.id);
      if (s) api.focusSession?.(s.id, s.entrypoint).then((r) => { if (r && !r.ok) toast(r.msg || 'Só sessões do VS Code abrem pelo card'); });
    }
    const c = e.target.closest('[data-close]');
    if (c) {
      c.closest('.card')?.remove(); // some na hora; o próximo estado já vem sem ela
      api.dismissSession(c.dataset.close);
    }
  });
  document.addEventListener('change', (e) => {
    if (e.target.dataset.auto) api.setAutoApprove(e.target.dataset.auto, e.target.checked);
    if (e.target.dataset.continue) api.setAutoContinue(e.target.dataset.continue, e.target.checked);
    if (e.target.id === 'defaultAuto') api.setAutoApprove(null, e.target.checked);
  });
  $('btnSettings').addEventListener('click', () => api.openSettings?.());
  $('miniUpdate').addEventListener('click', () => api.installUpdate?.());
  $('btnPin').addEventListener('click', () => api.setPref({ alwaysOnTop: !state.config.alwaysOnTop }));
  // direita -> esquerda -> topo -> inferior -> direita
  $('btnSide').addEventListener('click', () => api.setPref({ side: { right: 'left', left: 'top', top: 'bottom', bottom: 'right' }[state.config.side] || 'right' }));
  api.onPlaySound?.((p) => window.playMonitorSound?.(p.name, p.volume));

  function whenSmooth(cb, maxMs = 220) {
    const t0 = performance.now();
    let last = t0, ok = 0;
    requestAnimationFrame(function step(t) {
      ok = t - last < 24 ? ok + 1 : 0;
      last = t;
      if (ok >= 2 || t - t0 > maxMs) cb(); else requestAnimationFrame(step);
    });
  }
  // Abrir/esconder com o mouse: o conteúdo desliza pela borda (CSS, no ritmo da tela)
  api.onSlide?.(({ seq, phase, dir }) => {
    const b = document.body;
    const panel = $('panel');
    b.dataset.slideDir = dir;
    let acked = false;
    const ack = () => {
      if (acked) return;
      acked = true;
      if (phase === 'in' || phase === 'out') { slidingNow = false; if (renderLater && !pointerDown) { renderLater = false; setTimeout(render, 0); } }
      api.slideAck(seq);
    };
    if (phase === 'in' || phase === 'out') slidingNow = true;
    if (phase === 'prep') {
      // painel completo fora da vista; mede com a largura dele (a janela ainda é a do mini)
      b.classList.remove('slide-anim');
      b.classList.add('slid', 'measure');
      if (state) { state.config.collapsed = false; render(); }
      const horiz = ['top', 'bottom'].includes(state?.config?.side);
      requestAnimationFrame(() => {
        Promise.resolve(measureFull(horiz)).catch(() => {}).then(() => requestAnimationFrame(ack));
      });
      setTimeout(ack, 400); // reserva, se os quadros estiverem parados
      return;
    }
    if (phase === 'reset') {
      b.classList.remove('slide-anim', 'measure');
      b.classList.remove('slid');
      requestAnimationFrame(() => requestAnimationFrame(ack)); // já pintado assim
      setTimeout(ack, 60);
      return;
    }
    b.classList.remove('measure'); // a janela já está no tamanho do painel
    const onEnd = (e) => { if (e.target === panel && e.propertyName === 'transform') { panel.removeEventListener('transitionend', onEnd); ack(); } };
    panel.addEventListener('transitionend', onEnd);
    setTimeout(() => { panel.removeEventListener('transitionend', onEnd); ack(); }, phase === 'in' ? 560 : 480);
    // começa só com os quadros em ritmo normal: logo depois de redimensionar a janela
    // a interface refaz o layout e o primeiro quadro demora (o deslize pularia um pedaço)
    whenSmooth(() => {
      b.classList.add('slide-anim');
      requestAnimationFrame(() => b.classList.toggle('slid', phase === 'out'));
    });
  });
  $('btnCollapse').addEventListener('click', () => api.setPref({ collapsed: true }));
  $('btnExpand').addEventListener('click', () => api.setPref({ collapsed: false }));
  $('miniSessions').addEventListener('click', () => api.setPref({ collapsed: false }));
  $('btnHide').addEventListener('click', () => api.hide());

  api.onState((s) => {
    // pedidos que sumiram (respondidos no Claude ou expirados) saem da lista de dispensados
    const ids = new Set(s.pending.map((p) => p.id));
    for (const id of [...dismissed]) if (!ids.has(id)) dismissed.delete(id);
    // só redesenha se algo visível mudou (as idades "x s atrás" andam pelo ciclo de 2 s)
    const sig = JSON.stringify([s.sessions, s.pending, s.limits, s.accounts, s.config, Math.floor(s.now / 2000)]);
    state = s;
    if (sig === lastSig) return;
    lastSig = sig;
    if (pointerDown || slidingNow) { renderLater = true; return; } // não troca o card no meio de um clique nem do deslize
    render();
  });
  let pointerDown = false;
  let renderLater = false;
  let slidingNow = false;
  document.addEventListener('pointerdown', () => { pointerDown = true; }, true);
  document.addEventListener('pointerup', () => {
    pointerDown = false;
    if (renderLater) { renderLater = false; setTimeout(render, 0); }
  }, true);
  api.onPrefs?.((p) => { if (state) { state.config = { ...state.config, ...p }; render(); } });
  $('btnDock').addEventListener('click', () => api.setPref({ snapEdges: state.config.snapEdges === false }));
  $('btnAutoHide').addEventListener('click', () => {
    if (state.config.snapEdges === false) return;
    if (state.config.miniStyle === 'edge') api.setPref({ miniStyle: 'mini' });
    else api.setPref({ autoHide: !state.config.autoHide });
  });

  // Tooltip do "?": versão, modelo, esforço…
  document.addEventListener('mouseover', (e) => {
    const t = e.target.closest('[data-tip]');
    const tip = $('tip');
    if (!t) { tip.classList.add('hidden'); return; }
    tip.innerHTML = t.dataset.tip.split('\n').join('<br>');
    tip.classList.remove('hidden');
    const r = t.getBoundingClientRect();
    const w = tip.offsetWidth, h = tip.offsetHeight;
    let x = r.right - w, y = r.bottom + 6;
    if (y + h > innerHeight - 4) y = r.top - h - 6;
    tip.style.left = `${clamp(x, 4, innerWidth - w - 4)}px`;
    tip.style.top = `${clamp(y, 4, innerHeight - h - 4)}px`;
  });

  // Arrastar pelo título (painel) ou por qualquer parte do mini; o monitor move a janela
  let press = null;
  let dragged = false;
  document.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    const zone = e.target.closest('.brand, .head, #mini');
    if (!zone || e.target.closest('button, input, label, .mini-dot, a')) return;
    press = { x: e.clientX, y: e.clientY, id: e.pointerId, on: false };
    dragged = false;
  });
  document.addEventListener('pointermove', (e) => {
    if (!press || press.on) return;
    if (Math.abs(e.clientX - press.x) + Math.abs(e.clientY - press.y) < 4) return;
    press.on = true;
    dragged = true;
    try { document.body.setPointerCapture(press.id); } catch {}
    document.body.classList.add('dragging');
    api.dragStart?.(press.x, press.y);
  });
  const endDrag = () => {
    if (press?.on) { api.dragEnd?.(); document.body.classList.remove('dragging'); }
    press = null;
  };
  document.addEventListener('pointerup', endDrag);
  // auto-ocultar não fecha enquanto o botão do mouse estiver apertado no painel
  document.addEventListener('pointerdown', () => api.pointerHeld?.(true), true);
  window.addEventListener('pointerup', () => api.pointerHeld?.(false), true);
  window.addEventListener('blur', () => api.pointerHeld?.(false));
  // Topo: a roda do mouse rola os cards na horizontal
  $('sessions').addEventListener('wheel', (e) => {
    if (!['top', 'bottom'].includes(state?.config?.side) || Math.abs(e.deltaX) > Math.abs(e.deltaY)) return;
    const box = $('sessions');
    if (box.scrollWidth <= box.clientWidth) return;
    // dentro de um card que rola na vertical, deixa rolar o card
    const card = e.target.closest('.card');
    if (card && card.scrollHeight > card.clientHeight + 1) return;
    box.scrollLeft += e.deltaY;
    e.preventDefault();
  }, { passive: false });
  document.addEventListener('pointercancel', endDrag);
  // depois de arrastar, o clique que termina o arrasto não abre o painel
  document.addEventListener('click', (e) => { if (dragged) { dragged = false; e.stopPropagation(); e.preventDefault(); } }, true);
  api.getState().then((s) => { if (s && !state) { state = s; render(); } });
  setInterval(() => { const p = nextPending(); if (p) updateTimer(p); }, 1000);

  // ---------- simulação para abrir no navegador sem Electron ----------
  function createMock() {
    const listeners = [];
    const now = Date.now();
    const spark = (base) => Array.from({ length: 30 }, (_, i) => Math.max(0, Math.round(base * (0.4 + Math.sin(i / 3) * 0.3 + Math.random() * 0.5))));
    const mk = (o) => ({ hooked: true, autoApprove: true, autoApproved: 0, compactions: 0, advice: [], pending: 0, tokens: { output: 0, total: 0 }, sparkline: [], ...o });
    const s = {
      now,
      limits: {
        source: 'api', updated: now - 40000, error: null,
        fiveHour: { pct: 63, resetsAt: now + 2 * 3600000 + 12 * 60000 },
        sevenDay: { pct: 31, resetsAt: now + 3 * 86400000 + 5 * 3600000 },
      },
      hooksInstalled: true,
      config: { alwaysOnTop: true, side: 'right', collapsed: false, autoApprove: true, snapEdges: true },
      pending: [{
        id: 'p1', kind: 'question', session_id: 's2', created: now, timeoutSec: 600,
        questions: [{
          header: 'Ambiente', question: 'Em qual ambiente rodo os testes?', multiSelect: false,
          options: [
            { label: 'Local (Recomendado)', description: 'Banco de testes na sua máquina' },
            { label: 'Homologação', description: 'Ambiente compartilhado com o time' },
          ],
        }],
      }],
      sessions: [
        mk({ id: 's2', entrypoint: 'claude-vscode', title: 'Ajuste no cálculo de comissão', project: 'api-vendas', cwd: 'C:/projetos/api-vendas', version: '2.1.335', model: 'claude-opus-5-5', status: 'needs_input', effort: 'high', activity: 'Pergunta esperando sua resposta', pending: 1, updated: now - 5000, context: { used: 92000, size: 200000, pct: 46 }, burnPerMin: 8200, tokens: { output: 41000, total: 1850000 }, sparkline: spark(9000), autoApproved: 14 }),
        mk({ id: 's1', entrypoint: 'claude-desktop', title: 'Monitor discreto de consumo de tokens', project: 'scratch', cwd: 'C:/scratch', version: '2.1.335', model: 'claude-opus-5-5', status: 'working', effort: 'xhigh', activity: 'Escrevendo renderer/app.js', updated: now - 2000, context: { used: 151000, size: 200000, pct: 75.5 }, burnPerMin: 71000, tokens: { output: 98000, total: 4300000 }, sparkline: spark(60000), autoApproved: 37,
          advice: [
            { level: 'warn', text: 'Contexto em 76%: se mudou de assunto, um /clear economiza tokens.' },
            { level: 'crit', text: 'Consumo alto: 71k tokens/min nos últimos 5 min. Avalie um /clear ou dividir a tarefa.' },
          ] }),
        mk({ id: 's3', entrypoint: 'claude-vscode', title: 'Revisar documentação', project: 'docs', cwd: 'C:/docs', version: '2.1.330', model: 'claude-sonnet-5-5', status: 'limited', autoContinue: true, limitHit: { ts: now - 60000, resetsAt: now + 42 * 60000, type: 'five_hour' }, effort: 'medium', activity: 'Limite de 5 horas atingido · volta às 21:10', updated: now - 7 * 60000, context: { used: 38000, size: 200000, pct: 19 }, burnPerMin: 0, tokens: { output: 12000, total: 420000 }, sparkline: spark(2000).map((v, i) => (i > 22 ? 0 : v)), autoApprove: false }),
      ],
    };
    const emit = () => listeners.forEach((cb) => cb(JSON.parse(JSON.stringify(s))));
    setTimeout(emit, 50);
    setInterval(() => { s.now = Date.now(); emit(); }, 2000);
    return {
      onState: (cb) => listeners.push(cb),
      getState: async () => null,
      setPref: async (p) => { Object.assign(s.config, p); emit(); },
      sessionCommand: async (id, command, ep) => { await new Promise((r) => setTimeout(r, 800)); const topics = command === '/compact' ? ['Ajuste no cálculo de comissão', 'Testes da regra de comissão'] : []; return { ok: true, mode: /vscode/.test(ep) ? 'sent' : 'clipboard', source: 'ia', topics }; },
      dismissSession: async (id) => { s.sessions = s.sessions.filter((x) => x.id !== id); emit(); },
      setAutoContinue: async (id, v) => { s.sessions.find((x) => x.id === id).autoContinue = v; emit(); },
      setAutoApprove: async (id, v) => { if (id) s.sessions.find((x) => x.id === id).autoApprove = v; else s.config.autoApprove = v; emit(); },
      answer: async (id, payload) => {
        console.log('resposta', id, payload);
        s.pending = s.pending.filter((p) => p.id !== id);
        const x = s.sessions.find((y) => y.id === 's2'); x.status = 'working'; x.pending = 0; x.activity = 'Resposta enviada pelo monitor';
        emit();
      },
      release: async (id) => { s.pending = s.pending.filter((p) => p.id !== id); emit(); },
      refreshUsage: async () => {},
      openPath: async () => {},
      hide: async () => {},
    };
  }
})();
