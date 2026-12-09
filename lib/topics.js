// Identifica com IA os assuntos tratados numa fase da sessão (prompts desde o
// último /compact), para o /compact guardar todos eles no resumo.
// Usa o próprio Claude Code em modo headless (claude -p, Haiku): mesma conta do
// usuário, sem ferramentas, sem MCP, sem gravar sessão e sem disparar hooks
// (senão o monitor mostraria um card dessa consulta).
const fs = require('fs');
const os = require('os');
const path = require('path');
const { execFile, execFileSync } = require('child_process');

let claudeBin;
function findClaude() {
  if (claudeBin !== undefined) return claudeBin;
  const local = path.join(os.homedir(), '.local', 'bin', process.platform === 'win32' ? 'claude.exe' : 'claude');
  if (fs.existsSync(local)) return (claudeBin = local);
  try {
    const out = execFileSync(process.platform === 'win32' ? 'where' : 'which', ['claude'], { encoding: 'utf8', windowsHide: true });
    const lines = out.split(/\r?\n/).filter(Boolean);
    claudeBin = lines.find((l) => /\.exe$/i.test(l)) || lines.find((l) => /\.cmd$/i.test(l)) || lines[0] || null;
  } catch { claudeBin = null; }
  return claudeBin;
}

function buildPrompt(prompts) {
  // os mais recentes cabem inteiros; os antigos são encurtados
  const items = prompts.map((p, i) => `${i + 1}. ${p.text.slice(0, 600)}`);
  let body = items.join('\n');
  while (body.length > 12000 && items.length > 1) { items.shift(); body = items.join('\n'); }
  return [
    'Abaixo estão, em ordem, os pedidos que um usuário fez numa sessão de programação com o Claude Code.',
    'Identifique TODOS os assuntos (tarefas ou temas) distintos tratados. Junte pedidos sobre a mesma coisa;',
    'confirmações curtas ("sim", "instala", "ok") pertencem ao assunto anterior e não viram assunto.',
    'Responda SOMENTE com um array JSON de strings em português, cada uma com até 10 palavras,',
    'na ordem em que surgiram, no máximo 8 itens. Nada antes nem depois do array.',
    '',
    '<pedidos>',
    body,
    '</pedidos>',
  ].join('\n');
}

function parseTopics(out) {
  const m = String(out || '').match(/\[[\s\S]*\]/);
  if (!m) return null;
  try {
    const arr = JSON.parse(m[0]);
    const list = arr.filter((x) => typeof x === 'string').map((x) => x.replace(/\s+/g, ' ').trim()).filter(Boolean);
    return list.length ? list.slice(0, 8) : null;
  } catch { return null; }
}

const cache = new Map(); // sessão -> { n, topics }

function identifyTopics(sessionId, prompts, { timeoutMs = 60000 } = {}) {
  return new Promise((resolve) => {
    if (!prompts?.length) return resolve({ topics: null, error: 'sem prompts nesta fase' });
    const hit = cache.get(sessionId);
    if (hit && hit.n === prompts.length) return resolve({ topics: hit.topics, cached: true });
    const bin = findClaude();
    if (!bin) return resolve({ topics: null, error: 'claude CLI não encontrado' });
    const settings = path.join(os.tmpdir(), 'claude-monitor-topics-settings.json');
    try { fs.writeFileSync(settings, JSON.stringify({ disableAllHooks: true })); } catch {}
    const args = [
      '-p', '--model', 'haiku', '--output-format', 'text',
      '--tools', '', '--strict-mcp-config', '--no-session-persistence',
      '--settings', settings,
    ];
    const child = execFile(bin, args, {
      cwd: os.tmpdir(),
      windowsHide: true,
      timeout: timeoutMs,
      maxBuffer: 1 << 20,
      shell: /\.cmd$/i.test(bin),
      env: { ...process.env, CLAUDE_MONITOR_SKIP: '1' },
    }, (err, stdout, stderr) => {
      const topics = parseTopics(stdout);
      if (topics) cache.set(sessionId, { n: prompts.length, topics });
      resolve({ topics, error: topics ? null : (err?.message || String(stderr || stdout || '').slice(0, 200) || 'resposta sem lista') });
    });
    child.stdin.end(buildPrompt(prompts), 'utf8');
  });
}

module.exports = { identifyTopics, parseTopics, buildPrompt, findClaude };
