#!/usr/bin/env node
// Hook do Claude Code para o Claude Monitor.
// Registra o status de cada sessão e, no PermissionRequest, faz a autoaprovação
// e leva perguntas (AskUserQuestion) e aprovações para o modal do monitor.
// Nunca derruba o Claude: qualquer erro termina com exit 0 e sem saída (fluxo normal).
const fs = require('fs');
const path = require('path');
const S = require('../lib/shared');

const STATUS = {
  working: 'working',     // Trabalhando
  done: 'done',           // Pronto: terminou e espera o próximo pedido
  needsInput: 'needs_input', // Precisa de você: pergunta ou aprovação
  idle: 'idle',           // Ociosa: sessão aberta sem pedido ainda
  error: 'error',         // Parou com erro
  ended: 'ended',
};

function readStdin() {
  return new Promise((resolve) => {
    let data = '';
    process.stdin.setEncoding('utf8');
    process.stdin.on('data', (c) => (data += c));
    process.stdin.on('end', () => resolve(data));
    setTimeout(() => resolve(data), 3000).unref();
  });
}

const trunc = (s, n = 70) => {
  s = String(s ?? '').replace(/\s+/g, ' ').trim();
  return s.length > n ? s.slice(0, n - 1) + '…' : s;
};
const base = (p) => (p ? path.basename(String(p)) : '');

function describeTool(name, t = {}) {
  switch (name) {
    case 'Bash':
    case 'PowerShell':
      return `${name}: ${trunc(t.description || t.command, 60)}`;
    case 'Read': return `Lendo ${base(t.file_path)}`;
    case 'Edit':
    case 'MultiEdit': return `Editando ${base(t.file_path)}`;
    case 'Write': return `Escrevendo ${base(t.file_path)}`;
    case 'NotebookEdit': return `Editando notebook ${base(t.notebook_path)}`;
    case 'Grep': return `Buscando "${trunc(t.pattern, 40)}"`;
    case 'Glob': return `Procurando arquivos ${trunc(t.pattern, 40)}`;
    case 'WebFetch': return `Lendo página web`;
    case 'WebSearch': return `Pesquisando: ${trunc(t.query, 50)}`;
    case 'Task':
    case 'Agent': return `Subagente: ${trunc(t.description || t.subagent_type, 50)}`;
    case 'AskUserQuestion': return 'Fazendo uma pergunta para você';
    case 'Skill': return `Skill ${trunc(t.skill, 40)}`;
    default:
      if (name && name.startsWith('mcp__')) {
        const parts = name.split('__');
        return `MCP ${trunc(parts[1], 25)} › ${parts.slice(2).join('__')}`;
      }
      return `Usando ${name}`;
  }
}

function updateSession(input, patch) {
  const file = path.join(S.DIRS.sessions, `${S.safeId(input.session_id)}.json`);
  const cur = S.readJSON(file, {});
  // Processo do Claude que chamou o hook: se ele morrer (aba do VS Code fechada),
  // o monitor tira a sessão. "pidStable" confirma que não é um shell intermediário.
  const ppid = process.ppid;
  const next = {
    ...cur,
    pid: ppid,
    pidStable: cur.pid === ppid || (cur.pidStable && cur.pid === ppid),
    entrypoint: process.env.CLAUDE_CODE_ENTRYPOINT || cur.entrypoint || null,
    session_id: input.session_id,
    cwd: input.cwd || cur.cwd,
    transcript_path: input.transcript_path || cur.transcript_path,
    updated: Date.now(),
    lastEvent: input.hook_event_name,
    ...patch,
  };
  if (!next.started) next.started = Date.now();
  S.writeJSON(file, next);
  return next;
}

function out(obj) {
  process.stdout.write(JSON.stringify(obj));
}

function decision(behavior, extra = {}) {
  return { hookSpecificOutput: { hookEventName: 'PermissionRequest', decision: { behavior, ...extra } } };
}

// Grava o pedido em pending/ e espera a resposta do monitor em answers/.
async function waitForAnswer(input, kind, payload, timeoutSec) {
  const id = `${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
  const pFile = path.join(S.DIRS.pending, `${id}.json`);
  const aFile = path.join(S.DIRS.answers, `${id}.json`);
  S.writeJSON(pFile, {
    id, kind, session_id: input.session_id, cwd: input.cwd,
    created: Date.now(), timeoutSec, pid: process.pid, ...payload,
  });
  const deadline = Date.now() + timeoutSec * 1000;
  try {
    while (Date.now() < deadline) {
      await new Promise((r) => setTimeout(r, 300));
      const ans = S.readJSON(aFile, null);
      if (ans) return ans;
      if (!fs.existsSync(pFile)) return null; // cancelado pelo monitor
    }
    return null;
  } finally {
    for (const f of [pFile, aFile]) try { fs.unlinkSync(f); } catch {}
  }
}

function isExcluded(cfg, toolName, toolInput) {
  const hay = `${toolName} ${JSON.stringify(toolInput || {})}`;
  for (const pat of cfg.autoApproveExclude || []) {
    try {
      if (new RegExp(pat, 'i').test(hay)) return pat;
    } catch {}
  }
  return null;
}

async function handlePermission(input) {
  const cfg = S.loadConfig();
  const tool = input.tool_name;
  const toolInput = input.tool_input || {};
  const sid = input.session_id;

  if (tool === 'AskUserQuestion') {
    if (!cfg.questionsInMonitor || !S.monitorAlive()) return;
    updateSession(input, { status: STATUS.needsInput, activity: 'Pergunta esperando sua resposta' });
    const ans = await waitForAnswer(input, 'question', { questions: toolInput.questions || [] }, cfg.questionTimeoutSec);
    if (ans && ans.action === 'answer' && ans.answers) {
      updateSession(input, { status: STATUS.working, activity: 'Resposta enviada pelo monitor' });
      out(decision('allow', { updatedInput: { ...toolInput, answers: ans.answers } }));
    }
    return; // sem resposta: o Claude mostra a pergunta normalmente
  }

  const auto = cfg.sessionAutoApprove[sid] ?? cfg.autoApprove;
  const excluded = isExcluded(cfg, tool, toolInput);
  if (auto && !excluded) {
    const cur = S.readJSON(path.join(S.DIRS.sessions, `${S.safeId(sid)}.json`), {});
    updateSession(input, { autoApproved: (cur.autoApproved || 0) + 1, lastAutoApproved: describeTool(tool, toolInput) });
    out(decision('allow'));
    return;
  }

  if (!cfg.permissionsInMonitor || !S.monitorAlive()) {
    updateSession(input, { status: STATUS.needsInput, activity: `Aprovação: ${describeTool(tool, toolInput)}` });
    return;
  }
  updateSession(input, { status: STATUS.needsInput, activity: `Aprovação: ${describeTool(tool, toolInput)}` });
  const ans = await waitForAnswer(input, 'permission', {
    tool_name: tool, tool_input: toolInput, summary: describeTool(tool, toolInput), excludedBy: excluded,
  }, cfg.permissionTimeoutSec);
  if (!ans) return;
  if (ans.action === 'allow') {
    updateSession(input, { status: STATUS.working, activity: describeTool(tool, toolInput) });
    out(decision('allow'));
  } else if (ans.action === 'deny') {
    updateSession(input, { status: STATUS.working, activity: 'Ação negada pelo monitor' });
    out(decision('deny', { message: ans.message || 'Negado pelo usuário no Claude Monitor.' }));
  }
}

async function main() {
  const raw = await readStdin();
  if (!raw.trim()) return;
  const input = JSON.parse(raw);
  S.ensureDirs();
  const ev = input.hook_event_name;

  switch (ev) {
    case 'SessionStart':
      updateSession(input, { status: STATUS.idle, activity: 'Sessão aberta', source: input.source, ended: null });
      break;
    case 'UserPromptSubmit':
      updateSession(input, {
        status: STATUS.working, activity: 'Processando seu pedido…',
        lastPrompt: String(input.prompt || '').slice(0, 140), promptAt: Date.now(), ended: null,
      });
      break;
    case 'PreToolUse':
      updateSession(input, { status: STATUS.working, activity: describeTool(input.tool_name, input.tool_input) });
      break;
    case 'PostToolUse':
    case 'PostToolUseFailure':
      updateSession(input, { status: STATUS.working, activity: `Analisando: ${describeTool(input.tool_name, input.tool_input)}` });
      break;
    case 'SubagentStop':
      updateSession(input, { status: STATUS.working, activity: 'Subagente terminou, retomando' });
      break;
    case 'PreCompact':
      updateSession(input, { status: STATUS.working, activity: 'Compactando o contexto…' });
      break;
    case 'Notification': {
      const type = input.notification_type || '';
      const msg = String(input.message || '');
      if (type === 'permission_prompt' || /permission|permiss/i.test(msg)) {
        updateSession(input, { status: STATUS.needsInput, activity: trunc(msg || 'Esperando sua aprovação') });
      } else if (type === 'idle_prompt') {
        updateSession(input, {}); // continua "Pronto"
      } else if (type === 'elicitation_dialog') {
        updateSession(input, { status: STATUS.needsInput, activity: trunc(msg || 'Esperando sua resposta') });
      }
      break;
    }
    case 'Stop':
      updateSession(input, { status: STATUS.done, activity: 'Pronto: esperando seu próximo pedido', doneAt: Date.now() });
      break;
    case 'StopFailure':
      updateSession(input, { status: STATUS.error, activity: trunc(input.error || 'Parou com erro') });
      break;
    case 'SessionEnd':
      updateSession(input, { status: STATUS.ended, activity: 'Sessão encerrada', ended: Date.now() });
      break;
    case 'PermissionRequest':
      await handlePermission(input);
      break;
    default:
      updateSession(input, {});
  }
}

// Sai sem process.exit para não cortar o stdout no Windows.
main().catch(() => {}).finally(() => { process.exitCode = 0; process.stdin.destroy(); });
