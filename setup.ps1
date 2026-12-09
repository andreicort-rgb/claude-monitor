<#
  Setup do Claude Monitor
  - instala as dependências (Electron) se faltarem
  - gera o ícone
  - cria o atalho na área de trabalho e no menu Iniciar
  - coloca o monitor para iniciar com o Windows

  Uso:
    .\setup.ps1                 setup completo
    .\setup.ps1 -NoStartup      sem iniciar com o Windows
    .\setup.ps1 -Hooks          também registra os hooks no ~/.claude/settings.json
    .\setup.ps1 -Start          abre o monitor no fim
    .\setup.ps1 -Uninstall      remove atalhos e inicialização (não mexe nos hooks)
#>
param(
  [switch]$NoStartup,
  [switch]$Hooks,
  [switch]$Start,
  [switch]$Uninstall
)

$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$electron = Join-Path $root 'node_modules\electron\dist\electron.exe'
$icon = Join-Path $root 'assets\icon.ico'
$name = 'Claude Monitor'

$desktopLnk = Join-Path ([Environment]::GetFolderPath('Desktop')) "$name.lnk"
$startMenuLnk = Join-Path ([Environment]::GetFolderPath('Programs')) "$name.lnk"
$startupLnk = Join-Path ([Environment]::GetFolderPath('Startup')) "$name.lnk"

function Step($msg) { Write-Host "-> $msg" -ForegroundColor Cyan }

if ($Uninstall) {
  foreach ($l in @($desktopLnk, $startMenuLnk, $startupLnk)) {
    if (Test-Path $l) { Remove-Item $l -Force; Write-Host "Removido: $l" }
  }
  Write-Host 'Atalhos removidos. Para tirar os hooks: npm run uninstall-hooks' -ForegroundColor Green
  return
}

Step 'Conferindo o Node.js'
if (-not (Get-Command node -ErrorAction SilentlyContinue)) {
  throw 'Node.js não encontrado. Instale o Node 18+ e rode de novo.'
}

if (-not (Test-Path $electron)) {
  Step 'Instalando dependências (Electron)'
  Push-Location $root
  try { npm install; if ($LASTEXITCODE -ne 0) { throw 'npm install falhou' } } finally { Pop-Location }
}
if (-not (Test-Path $electron)) { throw "Electron não encontrado em $electron" }

Step 'Gerando ícone'
node (Join-Path $root 'lib\icon.js') | Out-Null

function New-Shortcut($path) {
  $dir = Split-Path $path
  if (-not (Test-Path $dir)) { New-Item -ItemType Directory -Force $dir | Out-Null }
  $sh = New-Object -ComObject WScript.Shell
  $lnk = $sh.CreateShortcut($path)
  $lnk.TargetPath = $electron
  $lnk.Arguments = "`"$root`""
  $lnk.WorkingDirectory = $root
  $lnk.IconLocation = "$icon,0"
  $lnk.Description = $name
  $lnk.Save()
  Write-Host "   $path"
}

Step 'Criando atalhos'
New-Shortcut $desktopLnk
New-Shortcut $startMenuLnk

if ($NoStartup) {
  if (Test-Path $startupLnk) { Remove-Item $startupLnk -Force }
  Step 'Inicialização com o Windows: desligada'
} else {
  Step 'Inicialização com o Windows: ligada'
  New-Shortcut $startupLnk
}

if ($Hooks) {
  Step 'Registrando hooks no Claude Code'
  Push-Location $root
  try { npm run install-hooks } finally { Pop-Location }
}

if ($Start) {
  Step 'Abrindo o monitor'
  Start-Process -FilePath $electron -ArgumentList "`"$root`"" -WorkingDirectory $root
}

Write-Host ''
Write-Host 'Pronto. Dá para ligar/desligar a inicialização pelo menu do ícone na bandeja.' -ForegroundColor Green
