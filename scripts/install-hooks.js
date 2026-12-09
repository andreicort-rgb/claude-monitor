#!/usr/bin/env node
// Registra os hooks e a statusline do Claude Monitor no ~/.claude/settings.json.
// Uso: node scripts/install-hooks.js [--statusline-force]
const path = require('path');
const H = require('../lib/hooks-installer');

const log = H.install({
  hooksDir: path.resolve(__dirname, '..', 'hooks'),
  node: process.execPath,
  forceStatusline: process.argv.includes('--statusline-force'),
});
console.log(log.join('\n'));
