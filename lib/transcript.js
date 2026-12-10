// Lê os transcripts (.jsonl) do Claude Code de forma incremental e calcula
// tokens da sessão, contexto atual, ritmo de consumo, versão, modelo e título.
const fs = require('fs');
const { describeTool } = require('./describe');

class TranscriptTracker {
  constructor() {
    this.files = new Map();
  }

  _blank() {
    return {
      offset: 0, partial: '', msgs: new Map(),
      version: null, model: null, title: null, lastPrompt: null, firstPrompt: null,
      lastContext: 0, lastTool: null, lastTs: null, lastType: null, compactions: 0,
      ev: null, openTools: new Map(), // último evento da conversa e ferramentas sem resultado ainda
      phase: [], // prompts desde o último /compact (o /clear já abre outro transcript)
      limitHit: null, // { ts, resetsAt, type }: a resposta parou por falta de limite
    };
  }

  read(file) {
    let st = this.files.get(file);
    let stat;
    try { stat = fs.statSync(file); } catch { return st || null; }
    if (!st || stat.size < st.offset) { st = this._blank(); this.files.set(file, st); }
    if (stat.size > st.offset) {
      const fd = fs.openSync(file, 'r');
      try {
        const len = stat.size - st.offset;
        const buf = Buffer.alloc(len);
        fs.readSync(fd, buf, 0, len, st.offset);
        st.offset = stat.size;
        const text = st.partial + buf.toString('utf8');
        const lines = text.split('\n');
        st.partial = lines.pop();
        for (const l of lines) this._line(st, l);
      } finally { fs.closeSync(fd); }
    }
    st.mtime = stat.mtimeMs;
    return st;
  }

  _line(st, l) {
    if (!l.trim()) return;
    let o;
    try { o = JSON.parse(l); } catch { return; }
    if (o.version) st.version = o.version;
    if (o.entrypoint) st.entrypoint = o.entrypoint;
    switch (o.type) {
      case 'custom-title': st.title = o.customTitle || st.title; return;
      case 'summary': if (!st.title) st.title = o.summary; return;
      case 'last-prompt': st.lastPrompt = o.lastPrompt; return;
      case 'system': if (o.subtype === 'compact_boundary') st.phase = []; return;
      case 'user': {
        if (o.isSidechain) return;
        if (o.isCompactSummary) st.compactions++;
        const c = o.message?.content;
        const txt = typeof c === 'string' ? c : Array.isArray(c) ? c.find((p) => p.type === 'text')?.text : null;
        if (txt && !txt.startsWith('<') && !st.firstPrompt) st.firstPrompt = txt.slice(0, 120);
        st.lastType = 'user';
        const ts = Date.parse(o.timestamp) || Date.now();
        const results = Array.isArray(c) ? c.filter((p) => p.type === 'tool_result') : [];
        if (results.length) {
          for (const r of results) st.openTools.delete(r.tool_use_id);
          st.ev = { kind: 'result', ts };
        } else if (txt && txt.includes('[Request interrupted by user')) {
          st.openTools.clear();
          st.ev = { kind: 'interrupted', ts };
        } else if (txt && !o.isMeta && !o.isCompactSummary) {
          st.ev = { kind: 'prompt', ts };
          st.limitHit = null;
          // texto colado vem embrulhado em <pasted_content>: fica o conteúdo
          const clean = txt.replace(/<\/?pasted_content[^>]*>/g, ' ').replace(/\s+/g, ' ').trim();
          if (clean && !clean.startsWith('<')) {
            st.phase.push({ t: ts, text: clean.slice(0, 400) });
            if (st.phase.length > 40) st.phase.shift();
          }
        }
        return;
      }
      case 'assistant': {
        const m = o.message || {};
        const u = m.usage;
        if (u) {
          const id = m.id || o.uuid;
          const e = {
            t: Date.parse(o.timestamp) || Date.now(),
            in: u.input_tokens || 0,
            cr: u.cache_read_input_tokens || 0,
            cc: u.cache_creation_input_tokens || 0,
            out: u.output_tokens || 0,
          };
          const prev = st.msgs.get(id);
          if (prev) e.t = prev.t;
          st.msgs.set(id, e);
          if (!o.isSidechain) st.lastContext = e.in + e.cr + e.cc + e.out;
        }
        if (!o.isSidechain && (o.error === 'rate_limit' || o.apiError === 'usage_limit_reached')) {
          // "You've hit your 5-hour limit · resets 9:10pm": guarda quando volta
          const q = o.quotaLimits || o.apiErrorParams?.rate_limit_info || {};
          const ts = Date.parse(o.timestamp) || Date.now();
          st.limitHit = { ts, resetsAt: q.resetsAt ? q.resetsAt * 1000 : null, type: q.rateLimitType || null };
          st.openTools.clear();
          st.ev = { kind: 'limit', ts };
          st.lastType = 'assistant';
          st.lastTs = ts;
          return;
        }
        if (!o.isSidechain && m.model && !m.model.startsWith('<')) st.limitHit = null;
        if (!o.isSidechain) {
          if (m.model && !m.model.startsWith('<')) st.model = m.model;
          const eff = o.perTurnEffort || o.effort;
          if (typeof eff === 'string') st.effort = eff;
          const tool = Array.isArray(m.content) ? m.content.filter((p) => p.type === 'tool_use').pop() : null;
          if (tool) st.lastTool = tool.name;
          st.lastTs = Date.parse(o.timestamp) || st.lastTs;
          st.lastType = 'assistant';
          const ts = st.lastTs;
          if (tool) {
            const desc = describeTool(tool.name, tool.input || {});
            st.openTools.set(tool.id, { name: tool.name, desc, ts });
            st.ev = { kind: 'tool', ts, name: tool.name, desc };
          } else if (m.stop_reason === 'end_turn' || m.stop_reason === 'stop_sequence') {
            st.openTools.clear();
            st.ev = { kind: 'end', ts };
          } else if (m.stop_reason === 'max_tokens' || m.stop_reason === 'refusal') {
            st.ev = { kind: 'error', ts };
          } else {
            st.ev = { kind: 'thinking', ts };
          }
        }
        return;
      }
    }
  }

  // Tokens "pesados" desde um instante, somando todos os transcripts lidos.
  // Pesos aproximam o custo relativo: saída pesa mais, leitura de cache quase nada.
  // prefix (opcional): só os transcripts de uma conta (pasta projects/ dela, normalizada)
  _inAccount(file, prefix) {
    if (!prefix) return true;
    return file.replace(/\\/g, '/').toLowerCase().startsWith(prefix);
  }

  weightedSince(since, prefix) {
    let w = 0;
    for (const [file, st] of this.files) {
      if (!this._inAccount(file, prefix)) continue;
      for (const e of st.msgs.values()) if (e.t > since) w += e.in + 1.25 * e.cc + 0.1 * e.cr + 5 * e.out;
    }
    return w;
  }

  // Limites que o próprio Claude Code registrou ao parar ("You've hit your limit")
  limitHits(since, prefix) {
    const out = [];
    for (const [file, st] of this.files) if (this._inAccount(file, prefix) && st.limitHit && st.limitHit.ts > since) out.push(st.limitHit);
    return out;
  }

  stats(file, now = Date.now()) {
    const st = this.read(file);
    if (!st) return null;
    let input = 0, cacheRead = 0, cacheCreate = 0, output = 0, recent = 0;
    const buckets = new Array(30).fill(0); // tokens por minuto, últimos 30 min
    for (const e of st.msgs.values()) {
      input += e.in; cacheRead += e.cr; cacheCreate += e.cc; output += e.out;
      const age = now - e.t;
      const fresh = e.in + e.cc + e.out; // cache read custa bem menos; fica fora do ritmo
      if (age < 5 * 60000) recent += fresh;
      const b = Math.floor(age / 60000);
      if (b >= 0 && b < 30) buckets[29 - b] += fresh;
    }
    const model = st.model || '';
    const ctxSize = /\[1m\]|-1m\b/i.test(model) || st.lastContext > 200000 ? 1000000 : 200000;
    return {
      version: st.version,
      model,
      effort: st.effort || null,
      entrypoint: st.entrypoint || null,
      ev: st.ev,
      openTool: [...st.openTools.values()].pop() || null,
      title: st.title || st.lastPrompt || st.firstPrompt,
      lastTool: st.lastTool,
      lastTs: st.lastTs,
      lastType: st.lastType,
      mtime: st.mtime,
      messages: st.msgs.size,
      compactions: st.compactions,
      phasePrompts: st.phase,
      limitHit: st.limitHit,
      tokens: { input, cacheRead, cacheCreate, output, total: input + cacheRead + cacheCreate + output },
      context: { used: st.lastContext, size: ctxSize, pct: (st.lastContext / ctxSize) * 100 },
      burnPerMin: Math.round(recent / 5),
      sparkline: buckets,
    };
  }
}

module.exports = { TranscriptTracker };
