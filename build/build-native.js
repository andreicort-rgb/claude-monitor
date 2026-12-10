#!/usr/bin/env node
// Compila o hook nativo (native/, Rust) antes de gerar o instalador.
// Usa o cargo do PATH ou o do rustup em %USERPROFILE%\.cargo\bin.
const { execFileSync } = require('child_process');
const fs = require('fs');
const path = require('path');
const os = require('os');

const root = path.resolve(__dirname, '..');
const exe = path.join(root, 'native', 'target', 'release', 'claude-monitor-hook.exe');
const local = path.join(os.homedir(), '.cargo', 'bin', process.platform === 'win32' ? 'cargo.exe' : 'cargo');
const cargo = fs.existsSync(local) ? local : 'cargo';
try {
  execFileSync(cargo, ['build', '--release', '--locked'], { cwd: path.join(root, 'native'), stdio: 'inherit' });
} catch (e) {
  console.error('\nNão deu para compilar o hook nativo (precisa do Rust: https://rustup.rs).');
  process.exit(1);
}
if (!fs.existsSync(exe)) { console.error(`Executável não encontrado: ${exe}`); process.exit(1); }
console.log(`hook nativo: ${exe} (${Math.round(fs.statSync(exe).size / 1024)} KB)`);
