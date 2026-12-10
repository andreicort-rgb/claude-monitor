// Junta tudo o que o monitor mostra: limites (5h/semana), sessões abertas,
// pedidos pendentes e alertas. Sem dependência do Electron (dá para testar com node).
const fs = require('fs');
const path = require('path');
const S = require('./shared');
const { TranscriptTracker } = require('./transcript');

const tracker = new TranscriptTracker();
const USAGE_CACHE = require('path').join(S.STATE_DIR, 'usage-cache.json');
// Último resultado bom e o "espere até" ficam em disco: reabrir o monitor não perde
// o valor nem volta a martelar a API quando ela está limitando (HTTP 429).
// Um cache por conta: { v: 2, accounts: { <chave da conta>: { updated, five_hour, seven_day, error, backoffUntil, failures } } }
const MAIN_KEY = S.accountKey(S.CLAUDE_DIR);
const apiCaches = (() => {
  const raw = S.readJSON(USAGE_CACHE, null);
  if (raw?.v === 2) return raw.accounts || {};
  return raw ? { [MAIN_KEY]: raw } : {}; // formato antigo: era só a conta principal
})();
const apiLastTry = new Map();

function saveApiCache() {
  try { S.ensureDirs(); S.writeJSON(USAGE_CACHE, { v: 2, accounts: apiCaches }); } catch {}
}

// Visão do tracker só com os transcripts de uma conta
function trackerFor(acc) {
  return {
    weightedSince: (since) => tracker.weightedSince(since, acc?.prefix),
    limitHits: (since) => tracker.limitHits(since, acc?.prefix),
  };
}

function toMs(v) {
  if (v == null) return null;
  if (typeof v === 'number') return v < 1e12 ? v * 1000 : v;
  const t = Date.parse(v);
  return Number.isNaN(t) ? null : t;
}

function normWindow(w) {
  if (!w) return null;
  const pct = Number(w.pct ?? w.used_percentage ?? w.utilization ?? 0);
  return { pct: Math.max(0, Math.min(100, pct)), resetsAt: toMs(w.resets_at ?? w.resetsAt) };
}

// Se a janela já resetou depois da leitura, o uso voltou a zero.
function ageWindow(w) {
  if (!w) return null;
  if (w.resetsAt && w.resetsAt < Date.now()) return { pct: 0, resetsAt: null };
  return w;
}

const fmtMin = (ms) => `${Math.max(1, Math.round(ms / 60000))} min`;

// Quanto cada token "pesado" move o %: entre duas leituras da mesma janela, ou,
// na falta, o % atual sobre o que foi gasto desde o início da janela de 5 h.
function calibrate(T, oldRate, prevAt, prevW, curW, windowMs) {
  let r = null;
  if (prevAt && prevW && curW && Math.abs((prevW.resetsAt || 0) - (curW.resetsAt || 0)) < 5 * 60e3) {
    const d = curW.pct - prevW.pct;
    const w = T.weightedSince(prevAt);
    if (d >= 1 && w > 30000) r = d / w;
  }
  if (r == null && windowMs === 5 * 3600e3 && curW?.resetsAt && curW.pct >= 3) {
    const w = T.weightedSince(curW.resetsAt - windowMs);
    if (w > 100000) r = curW.pct / w;
  }
  if (r == null) return oldRate || null;
  return oldRate ? oldRate * 0.6 + r * 0.4 : r;
}

// Quanto a semana sobe para cada ponto da janela de 5 h (aprendido entre leituras)
function ratio(old, p5, c5, p7, c7) {
  if (!p5 || !c5 || !p7 || !c7) return old || null;
  if (Math.abs((p5.resetsAt || 0) - (c5.resetsAt || 0)) > 5 * 60e3) return old || null;
  const d5 = c5.pct - p5.pct, d7 = c7.pct - p7.pct;
  if (d5 < 2 || d7 < 0.5) return old || null;
  const k = d7 / d5;
  return old ? old * 0.6 + k * 0.4 : k;
}

// Sem leitura nova (API em pausa): parte da última leitura e soma o gasto dos
// transcripts desde então. Se o Claude Code registrou "limite atingido", é 100%.
function estimateWindow(T, base, baseAt, rate, type, windowMs, now) {
  if (!base) return null;
  const hit = T.limitHits(baseAt).filter((h) => h.type === type && (!h.resetsAt || h.resetsAt > now)).pop();
  if (hit) return { pct: 100, resetsAt: hit.resetsAt || base.resetsAt, estimated: true };
  if (!rate && windowMs === 5 * 3600e3 && base.resetsAt && base.pct >= 3) {
    // sem calibração guardada: % da leitura sobre o que foi gasto na janela até ela
    const w0 = T.weightedSince(base.resetsAt - windowMs) - T.weightedSince(baseAt);
    if (w0 > 100000) rate = base.pct / w0;
  }
  if (!rate) return ageWindow(base);
  if (base.resetsAt && base.resetsAt < now) {
    // a janela virou depois da leitura: conta só o que veio depois do reset
    const pct = rate * T.weightedSince(base.resetsAt);
    return { pct: Math.min(100, pct), resetsAt: windowMs ? base.resetsAt + windowMs : null, estimated: true };
  }
  const pct = base.pct + rate * T.weightedSince(baseAt);
  return { pct: Math.min(100, pct), resetsAt: base.resetsAt, estimated: true };
}

// Taxa da semana a partir da de 5 h: proporção aprendida ou, na falta, 1 ponto da
// semana a cada ~9 da janela de 5 h (ordem de grandeza dos planos Max).
function weeklyFromFive(T, c, at, now) {
  let r5 = c.rate5;
  if (!r5 && c.five_hour?.resetsAt && c.five_hour.pct >= 3) {
    const w0 = T.weightedSince(c.five_hour.resetsAt - 5 * 3600e3) - T.weightedSince(at);
    if (w0 > 100000) r5 = c.five_hour.pct / w0;
  }
  return r5 ? r5 * (c.k7 || 0.11) : null;
}

// Uso do plano pelo mesmo endpoint que o /usage do Claude Code consulta,
// com o token local de cada conta. Não renova token: se expirou, espera o Claude Code renovar.
async function refreshUsageApi(cfg, force = false) {
  if (!cfg.usageApi) return;
  await Promise.all(S.accountList(cfg).map((acc) => refreshAccount(acc, cfg, force)));
}

async function refreshAccount(acc, cfg, force) {
  const key = acc.key;
  const now = Date.now();
  let apiCache = apiCaches[key];
  const set = (c) => { apiCache = c; apiCaches[key] = c; };
  if (apiCache?.backoffUntil && now < apiCache.backoffUntil) return; // nem o "atualizar" fura a espera
  if (!force && now - (apiLastTry.get(key) || 0) < cfg.usageApiIntervalSec * 1000) return;
  apiLastTry.set(key, now);
  const cred = S.readJSON(path.join(acc.dir, '.credentials.json'), null)?.claudeAiOauth;
  if (!cred?.accessToken) {
    set({ ...(apiCache || {}), error: acc.main ? 'Sem login do Claude Code CLI neste usuário' : `Sem login do Claude Code em ${acc.dir}` });
    return;
  }
  if (cred.expiresAt && cred.expiresAt < now) {
    set({ ...(apiCache || {}), error: 'Token expirado: abra o Claude Code para renovar' });
    return;
  }
  const T = trackerFor(acc);
  try {
    const ctrl = new AbortController();
    const to = setTimeout(() => ctrl.abort(), 10000);
    const res = await fetch('https://api.anthropic.com/api/oauth/usage', {
      headers: {
        Authorization: `Bearer ${cred.accessToken}`,
        'anthropic-beta': 'oauth-2025-04-20',
        'User-Agent': 'claude-monitor',
      },
      signal: ctrl.signal,
    });
    clearTimeout(to);
    if (res.status === 429) {
      const failures = (apiCache?.failures || 0) + 1;
      const retryAfter = Number(res.headers.get('retry-after'));
      const wait = retryAfter > 0 ? retryAfter * 1000 : Math.min(30, 2 * 2 ** (failures - 1)) * 60000;
      set({
        ...(apiCache || {}), failures, backoffUntil: now + wait,
        error: `API de uso pediu pausa (429): tento de novo em ${fmtMin(wait)}`,
      });
      saveApiCache();
      return;
    }
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const j = await res.json();
    const five = normWindow(j.five_hour);
    const seven = normWindow(j.seven_day);
    const prev = apiCache || {};
    set({
      source: 'api', updated: Date.now(),
      five_hour: five, seven_day: seven,
      seven_day_opus: normWindow(j.seven_day_opus), error: null, failures: 0, backoffUntil: null,
      rate5: calibrate(T, prev.rate5, prev.updated, prev.five_hour, five, 5 * 3600e3),
      rate7: calibrate(T, prev.rate7, prev.updated, prev.seven_day, seven, 0),
      k7: ratio(prev.k7, prev.five_hour, five, prev.seven_day, seven),
    });
    saveApiCache();
  } catch (e) {
    set({ ...(apiCache || {}), error: `API de uso: ${e.message}` });
  }
}

// Usa a leitura mais recente entre statusline e API, mesmo que antiga (com aviso de idade).
function getLimits(cfg, acc) {
  // statusline: arquivo da conta; na principal, o arquivo antigo (versões anteriores) vale de reserva
  let sl = S.readJSON(S.ratelimitsFile(acc.dir), null);
  if (acc.main) {
    const old = S.readJSON(S.FILES.ratelimits, null);
    if ((old?.updated || 0) > (sl?.updated || 0)) sl = old;
  }
  const apiCache = apiCaches[acc.key];
  const T = trackerFor(acc);
  const slAt = sl?.updated || 0;
  const apiAt = apiCache?.updated || 0;
  const error = apiCache?.error || null;
  if (slAt && slAt >= apiAt) {
    return { source: 'statusline', updated: slAt, fiveHour: ageWindow(normWindow(sl.five_hour)), sevenDay: ageWindow(normWindow(sl.seven_day)), error: Date.now() - slAt > 10 * 60000 ? error : null };
  }
  if (apiAt) {
    const now = Date.now();
    const stale = now - apiAt > Math.max(3 * 60e3, 2.5 * (cfg?.usageApiIntervalSec || 60) * 1000);
    if (stale) {
      return {
        source: 'estimate', updated: apiAt, error,
        fiveHour: estimateWindow(T, apiCache.five_hour, apiAt, apiCache.rate5, 'five_hour', 5 * 3600e3, now),
        sevenDay: estimateWindow(T, apiCache.seven_day, apiAt, apiCache.rate7 || weeklyFromFive(T, apiCache, apiAt, now), 'seven_day', 7 * 86400e3, now),
      };
    }
    return { source: 'api', updated: apiAt, fiveHour: ageWindow(apiCache.five_hour), sevenDay: ageWindow(apiCache.seven_day), error };
  }
  return { source: null, updated: null, fiveHour: null, sevenDay: null, error: error || 'Aguardando dados de uso' };
}

function listDir(dir) {
  try { return fs.readdirSync(dir).filter((f) => f.endsWith('.json')); } catch { return []; }
}

function pidAlive(pid) {
  try { process.kill(pid, 0); return true; } catch (e) { return e.code === 'EPERM'; }
}

function getPending() {
  const out = [];
  for (const f of listDir(S.DIRS.pending)) {
    const file = path.join(S.DIRS.pending, f);
    const p = S.readJSON(file, null);
    if (!p) continue;
    const expired = Date.now() - p.created > (p.timeoutSec || 600) * 1000 + 5000;
    if (expired || (p.pid && !pidAlive(p.pid))) { try { fs.unlinkSync(file); } catch {} continue; }
    out.push(p);
  }
  return out.sort((a, b) => a.created - b.created);
}

// Transcripts tocados recentemente (cobre sessões sem hook instalado)
function recentTranscripts(maxAgeMs, accounts) {
  const found = new Map();
  for (const acc of accounts) scanProjects(path.join(acc.dir, 'projects'), maxAgeMs, found);
  return found;
}
function scanProjects(root, maxAgeMs, found) {
  let dirs = [];
  try { dirs = fs.readdirSync(root); } catch { return found; }
  const now = Date.now();
  for (const d of dirs) {
    const full = path.join(root, d);
    let files = [];
    try { files = fs.readdirSync(full); } catch { continue; }
    for (const f of files) {
      if (!f.endsWith('.jsonl')) continue;
      const fp = path.join(full, f);
      try {
        const m = fs.statSync(fp).mtimeMs;
        if (now - m < maxAgeMs) found.set(f.slice(0, -6), fp);
      } catch {}
    }
  }
  return found;
}

// Status e atividade: vale o sinal mais recente entre o hook e o transcript.
// O transcript é gravado em tempo real pelo Claude (ferramenta, resultado, fim da resposta),
// então corrige hooks atrasados ou que não dispararam (ex.: app desktop).
function deriveState(hook, tr, pend, now) {
  if (pend.length) {
    const p = pend[0];
    return { status: 'needs_input', activity: p.kind === 'question' ? 'Pergunta esperando sua resposta' : `Aprovação: ${p.summary}` };
  }
  let status = hook?.status || null;
  let activity = hook?.activity || null;
  const hookAt = hook?.updated || 0;
  const ev = tr?.ev;
  const hookFinal = status === 'ended' || status === 'error';
  // o hook marcou "precisa de você" depois do último evento do transcript: mantém
  const hookWaiting = status === 'needs_input' && hookAt >= (ev?.ts || 0);
  if (ev && ev.ts > hookAt + 300 && !hookWaiting && !(hookFinal && hookAt >= ev.ts)) {
    const open = tr.openTool;
    switch (ev.kind) {
      case 'tool':
        if (ev.name === 'AskUserQuestion') { status = 'needs_input'; activity = 'Pergunta esperando sua resposta'; }
        else { status = 'working'; activity = ev.desc; }
        break;
      case 'result':
        status = 'working';
        activity = open ? open.desc : 'Pensando no próximo passo…';
        break;
      case 'thinking':
        status = 'working';
        activity = open ? open.desc : 'Pensando…';
        break;
      case 'prompt':
        status = 'working'; activity = 'Processando seu pedido…';
        break;
      case 'end':
        status = 'done'; activity = 'Pronto: esperando seu próximo pedido';
        break;
      case 'interrupted':
        status = 'done'; activity = 'Interrompido por você';
        break;
      case 'error':
        status = 'error'; activity = 'A resposta parou com erro';
        break;
    }
  }
  // Parou por falta de limite: vale até um prompt novo (o Stop do hook vem depois e não apaga)
  if (tr?.limitHit) {
    const lh = tr.limitHit;
    const kind = lh.type === 'seven_day' ? 'semanal' : lh.type === 'five_hour' ? 'de 5 horas' : 'de uso';
    const when = lh.resetsAt ? new Date(lh.resetsAt) : null;
    const fmt = when
      ? (when.toDateString() === new Date(now).toDateString()
        ? when.toLocaleTimeString('pt-BR', { hour: '2-digit', minute: '2-digit' })
        : when.toLocaleString('pt-BR', { weekday: 'short', hour: '2-digit', minute: '2-digit' }))
      : null;
    return { status: 'limited', activity: `Limite ${kind} atingido${fmt ? ` · volta às ${fmt}` : ''}` };
  }
  // Resposta terminou no transcript e o hook seguinte não indica trabalho novo
  // (ex.: SubagentStop de agente interno logo depois do Stop): vale o fim da resposta.
  if (status === 'working' && ev && (ev.kind === 'end' || ev.kind === 'interrupted')
      && ['SubagentStop', 'Notification', 'Stop'].includes(hook?.lastEvent) && !tr.openTool) {
    status = 'done';
    activity = ev.kind === 'end' ? 'Pronto: esperando seu próximo pedido' : 'Interrompido por você';
  }
  if (!status) status = tr ? (tr.lastType === 'assistant' ? 'done' : 'idle') : 'idle';
  const lastAct = Math.max(hookAt, ev?.ts || 0, tr?.mtime || 0);
  if (status === 'working' && now - lastAct > 15 * 60000) status = 'stalled';
  if (!activity) activity = status === 'done' ? 'Pronto: esperando seu próximo pedido' : '—';
  return { status, activity };
}

const transcriptById = new Map();
// prompts desde o último /compact da sessão (para identificar os assuntos)
function phasePrompts(id) {
  const fp = transcriptById.get(id);
  return fp ? (tracker.read(fp)?.phase || []) : [];
}

function getSessions(cfg, pending, accounts) {
  const now = Date.now();
  const windowMs = cfg.activeWindowMin * 60000;
  const byId = new Map();
  const closed = new Set();
  for (const f of listDir(S.DIRS.sessions)) {
    const h = S.readJSON(path.join(S.DIRS.sessions, f), null);
    if (!h?.session_id) continue;
    const last = Math.max(h.updated || 0, h.sl?.updated || 0);
    if (h.status === 'ended' || now - last > windowMs) continue;
    // Aba/terminal fechado sem SessionEnd: o processo do Claude sumiu.
    // No app desktop o processo pode dormir com a sessão aberta, então lá não vale.
    if (h.pid && h.pidStable && !/desktop/i.test(h.entrypoint || '') && !pidAlive(h.pid)) {
      closed.add(h.session_id);
      continue;
    }
    byId.set(h.session_id, { hook: h, transcript: h.transcript_path });
  }
  for (const [id, fp] of recentTranscripts(Math.min(windowMs, 60 * 60000), accounts)) {
    if (closed.has(id)) continue;
    if (!byId.has(id)) {
      const ended = S.readJSON(path.join(S.DIRS.sessions, `${S.safeId(id)}.json`), null);
      if (ended?.status === 'ended') continue;
      byId.set(id, { hook: null, transcript: fp });
    } else if (!byId.get(id).transcript) byId.get(id).transcript = fp;
  }

  const sessions = [];
  transcriptById.clear();
  for (const [id, { hook, transcript }] of byId) {
    if (transcript) transcriptById.set(id, transcript);
    const tr = transcript ? tracker.stats(transcript, now) : null;
    if (!tr && !hook) continue;
    const pend = pending.filter((p) => p.session_id === id);
    const dis = cfg.dismissedSessions?.[id];
    if (dis) {
      const back = (hook?.promptAt || 0) > dis || (tr?.lastTs || 0) > dis || pend.some((p) => p.created > dis);
      if (!back) continue;
    }
    const ctx = { ...(tr?.context || { used: 0, size: 200000, pct: 0 }) };
    if (cfg.contextWindow > 0) {
      // tamanho fixo da janela (padrão 1M): a barra não muda de escala no meio da sessão
      ctx.size = cfg.contextWindow;
      ctx.pct = (ctx.used / ctx.size) * 100;
    } else if (hook?.sl?.contextPct != null && now - hook.sl.updated < 5 * 60000) {
      ctx.pct = hook.sl.contextPct;
      if (hook.sl.contextSize) ctx.size = hook.sl.contextSize;
    }
    const cwd = hook?.cwd || '';
    const { status, activity } = deriveState(hook, tr, pend, now);
    const acc = S.accountOfPath(accounts, transcript);
    sessions.push({
      id,
      account: accounts.length > 1 ? acc.name : null,
      accountId: acc.id,
      scheme: acc.scheme || 'vscode',
      title: tr?.title || path.basename(cwd) || id.slice(0, 8),
      project: cwd ? path.basename(cwd) : '',
      cwd,
      version: hook?.sl?.version || tr?.version || null,
      model: hook?.sl?.model || tr?.model || null,
      effort: tr?.effort || null,
      entrypoint: hook?.entrypoint || tr?.entrypoint || null,
      status,
      activity,
      lastPrompt: hook?.lastPrompt || null,
      updated: Math.max(hook?.updated || 0, tr?.mtime || 0),
      hooked: !!hook,
      pid: hook?.pid || null, // processo do Claude: o pai dele diz o editor (VS Code, VSCodium)
      autoApprove: cfg.sessionAutoApprove[id] ?? cfg.autoApprove,
      autoContinue: cfg.sessionAutoContinue[id] ?? cfg.autoContinue,
      limitHit: tr?.limitHit || null,
      autoApproved: hook?.autoApproved || 0,
      tokens: tr?.tokens || null,
      burnPerMin: tr?.burnPerMin || 0,
      sparkline: tr?.sparkline || [],
      compactions: tr?.compactions || 0,
      context: ctx,
      pending: pend.length,
    });
  }
  const order = { needs_input: 0, working: 1, limited: 2, error: 2, done: 3, stalled: 4, idle: 5 };
  return sessions.sort((a, b) => (order[a.status] ?? 9) - (order[b.status] ?? 9) || b.updated - a.updated);
}

// Dicas e alertas por sessão
// Assuntos pelos prompts, sem IA: reserva para quando o claude -p não responder
function shortTopic(text, max = 70) {
  let t = String(text || '').replace(/\s+/g, ' ').trim();
  const cut = t.search(/[.?!;\n](\s|$)/);
  if (cut > 15) t = t.slice(0, cut);
  if (t.length > max) t = t.slice(0, max).replace(/\s+\S*$/, '') + '…';
  return t;
}
function topicHints(prompts, title) {
  const seen = new Set();
  const opts = [];
  const add = (t) => { const s = shortTopic(t); const k = s.toLowerCase(); if (s.length >= 3 && !seen.has(k)) { seen.add(k); opts.push(s); } };
  if (prompts.length) add(prompts[0].text);
  for (let i = prompts.length - 1; i > 0 && opts.length < 5; i--) add(prompts[i].text);
  if (title && opts.length < 6) add(title);
  return { suggestion: opts[0] || '', options: opts, prompts: prompts.length };
}

function adviceFor(s, cfg) {
  const a = cfg.alerts;
  const out = [];
  if (s.context.pct >= a.contextCritPct) {
    out.push({ level: 'crit', key: 'ctx', text: `Contexto em ${Math.round(s.context.pct)}%: cada mensagem reenvia tudo isso. Feche a fase com /compact <assunto> ou abra uma sessão nova (/clear).` });
  } else if (s.context.pct >= a.contextWarnPct) {
    out.push({ level: 'warn', key: 'ctx', text: `Contexto em ${Math.round(s.context.pct)}%: se mudou de assunto, um /clear economiza tokens.` });
  }
  if (s.burnPerMin >= a.burnTokensPerMin) {
    out.push({ level: 'crit', key: 'burn', text: `Consumo alto: ${fmtK(s.burnPerMin)} tokens/min nos últimos 5 min. Avalie um /clear ou dividir a tarefa.` });
  }
  // Opus com effort alto gasta bem mais tokens por resposta
  if (/opus/i.test(s.model || '') && s.status !== 'done' && s.status !== 'idle') {
    if (s.effort === 'xhigh' || s.effort === 'max') {
      out.push({ level: 'crit', key: 'effort', text: `Opus em effort ${s.effort.toUpperCase()}: cada resposta pensa muito e consome muito. Se a tarefa não é difícil, baixe o effort (medium).` });
    } else if (s.effort === 'high') {
      out.push({ level: 'warn', key: 'effort', text: 'Opus em effort HIGH: confira se a tarefa precisa disso.' });
    }
  }
  if (s.compactions >= 2) {
    out.push({ level: 'warn', key: 'compact', text: `Já compactou ${s.compactions}x: sessão longa demais, vale começar outra.` });
  }
  return out;
}

function fmtK(n) {
  if (n >= 1e6) return (n / 1e6).toFixed(1).replace('.', ',') + 'M';
  if (n >= 1e3) return Math.round(n / 1e3) + 'k';
  return String(n);
}

async function collect() {
  const cfg = S.loadConfig();
  await refreshUsageApi(cfg);
  const pending = getPending();
  const accounts = S.accountList(cfg);
  const sessions = getSessions(cfg, pending, accounts).map((s) => ({ ...s, advice: adviceFor(s, cfg) }));
  const perAccount = accounts.map((a) => ({ id: a.id, name: a.name, limits: getLimits(cfg, a) }));
  const limits = perAccount[0].limits;
  return {
    now: Date.now(),
    limits,
    // mais de uma conta: medidores de cada uma (a primeira é a principal)
    accounts: perAccount.length > 1 ? perAccount : null,
    sessions,
    pending,
    hooksInstalled: listDir(S.DIRS.sessions).length > 0,
    config: {
      alwaysOnTop: cfg.alwaysOnTop, side: cfg.side, collapsed: cfg.collapsed,
      autoHide: cfg.autoHide && cfg.snapEdges, miniStyle: cfg.miniStyle, snapEdges: cfg.snapEdges, theme: cfg.theme, cards: cfg.cards,
      autoApprove: cfg.autoApprove, autoContinue: cfg.autoContinue, alerts: cfg.alerts, usageApi: cfg.usageApi,
    },
  };
}

function answer(id, payload) {
  S.ensureDirs();
  S.writeJSON(path.join(S.DIRS.answers, `${id}.json`), { ...payload, at: Date.now() });
}

function cancelPending(id) {
  try { fs.unlinkSync(path.join(S.DIRS.pending, `${id}.json`)); } catch {}
}

module.exports = { phasePrompts, topicHints, collect, answer, cancelPending, refreshUsageApi, fmtK };
