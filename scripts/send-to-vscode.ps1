<#
  Digita um comando (/compact, /clear ou continue) na caixa do Claude no VS Code e aperta Enter.
  -TextB64: texto opcional depois do /compact (os assuntos da fase), em Base64 UTF-8
  para não se perder entre aspas e acentos na linha de comando.
  O monitor abre antes o link da sessão, que foca a caixa de texto dela.
  Trava: só digita se a janela da frente for o VS Code (ou o VSCodium, com -Process VSCodium). Caso contrário sai com código 2
  e o monitor copia o comando para a área de transferência.
#>
param(
  [Parameter(Mandatory = $true)][ValidateSet('/compact', '/clear', 'continue')][string]$Command,
  [string]$TextB64 = '',
  [int]$SettleMs = 900,
  [ValidateSet('Code', 'VSCodium', 'Code - Insiders')][string]$Process = 'Code',   # processo da janela (VS Code ou VSCodium)
  [switch]$DryRun   # só informa a janela da frente, sem digitar
)

Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class CmFg {
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
}
"@

function Get-ForegroundProcess {
  $h = [CmFg]::GetForegroundWindow()
  $fgPid = 0
  [void][CmFg]::GetWindowThreadProcessId($h, [ref]$fgPid)
  (Get-Process -Id $fgPid -ErrorAction SilentlyContinue).ProcessName
}

$Line = $Command
if ($TextB64 -and $Command -eq '/compact') {
  $text = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($TextB64))
  $text = ($text -replace '\s+', ' ').Trim()
  if ($text.Length -gt 900) { $text = $text.Substring(0, 900) }
  if ($text) { $Line = "$Command $text" }
}
# SendKeys trata + ^ % ~ ( ) { } [ ] como teclas especiais: vão entre chaves
$Keys = [regex]::Replace($Line, '[+^%~(){}\[\]]', { param($m) '{' + $m.Value + '}' })

Add-Type -AssemblyName System.Windows.Forms

# espera o VS Code vir para a frente (até 5 s)
$deadline = (Get-Date).AddSeconds(5)
do {
  Start-Sleep -Milliseconds 150
  $name = Get-ForegroundProcess
} until ($name -eq $Process -or (Get-Date) -gt $deadline)
if ($name -ne $Process) { if ($DryRun) { Write-Output "ensaio: janela da frente = $name, nada seria digitado" }; exit 2 }

# tempo para o painel do Claude focar a caixa de texto
Start-Sleep -Milliseconds $SettleMs
if ((Get-ForegroundProcess) -ne $Process) { exit 2 }

if ($DryRun) { Write-Output "ensaio: digitaria [$Keys] no VS Code"; exit 0 }
[System.Windows.Forms.SendKeys]::SendWait($Keys)   # SendWait aceita acentos
Start-Sleep -Milliseconds 300   # menu de comandos do Claude aparece
if ((Get-ForegroundProcess) -ne $Process) { exit 3 }
[System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
exit 0
