// Descrição curta do que o Claude está fazendo, a partir da ferramenta e da entrada.
// Usada pelo hook e pela leitura do transcript.
const path = require('path');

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

module.exports = { describeTool, trunc };
