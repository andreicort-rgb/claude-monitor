#!/usr/bin/env node
// Statusline do Claude Code (CLI): grava limites de uso e contexto para o monitor
// e imprime uma linha curta no terminal. No app desktop a statusline não roda;
// lá o monitor usa a API de uso e os transcripts.
const path = require('path');
const S = require('../lib/shared');

let raw = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', (c) => (raw += c));
process.stdin.on('end', () => {
  let line = 'Claude';
  try {
    const d = JSON.parse(raw);
    S.ensureDirs();
    const rl = d.rate_limits || {};
    const norm = (w) => w && {
      pct: Number(w.used_percentage ?? w.utilization ?? w.percent ?? 0),
      resets_at: w.resets_at ?? w.resetsAt ?? null,
    };
    if (rl.five_hour || rl.seven_day) {
      // cada conta (pasta de configuração) tem o seu arquivo: o transcript diz de qual pasta é
      const dir = S.configDirOfTranscript(d.transcript_path) || S.CLAUDE_DIR;
      S.writeJSON(S.ratelimitsFile(dir), {
        source: 'statusline', updated: Date.now(),
        five_hour: norm(rl.five_hour), seven_day: norm(rl.seven_day),
      });
    }
    const cw = d.context_window || {};
    if (d.session_id) {
      const file = path.join(S.DIRS.sessions, `${S.safeId(d.session_id)}.json`);
      const cur = S.readJSON(file, {});
      S.writeJSON(file, {
        ...cur,
        session_id: d.session_id,
        cwd: cur.cwd || d.cwd || d.workspace?.current_dir,
        transcript_path: cur.transcript_path || d.transcript_path,
        sl: {
          updated: Date.now(),
          version: d.version,
          model: d.model?.display_name || d.model?.id,
          contextPct: cw.used_percentage,
          contextSize: cw.context_window_size,
          costUsd: d.cost?.total_cost_usd,
        },
      });
    }
    const parts = [d.model?.display_name || 'Claude'];
    if (cw.used_percentage != null) parts.push(`ctx ${Math.round(cw.used_percentage)}%`);
    if (rl.five_hour) parts.push(`5h ${Math.round(norm(rl.five_hour).pct)}%`);
    if (rl.seven_day) parts.push(`7d ${Math.round(norm(rl.seven_day).pct)}%`);
    line = parts.join(' · ');
  } catch {}
  process.stdout.write(line);
});
