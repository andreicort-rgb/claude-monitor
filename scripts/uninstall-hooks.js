#!/usr/bin/env node
// Remove os hooks e a statusline do Claude Monitor do ~/.claude/settings.json.
console.log(require('../lib/hooks-installer').uninstall().join('\n'));
