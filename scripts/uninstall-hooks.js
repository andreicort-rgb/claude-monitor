#!/usr/bin/env node
// Remove os hooks e a statusline do Claude Monitor de todas as contas configuradas
// (~/.claude e as pastas extras). Roda também no desinstalador.
const S = require('../lib/shared');
const H = require('../lib/hooks-installer');

for (const acc of S.accountList(S.loadConfig())) {
  try { console.log(`${acc.name} (${acc.dir}): ${H.uninstall(acc.dir).join(' ')}`); }
  catch (e) { console.log(`${acc.name} (${acc.dir}): ${e.message}`); }
}
