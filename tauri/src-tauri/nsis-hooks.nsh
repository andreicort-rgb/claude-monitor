; Ganchos do instalador do Claude Monitor (Tauri)

!include "FileFunc.nsh"

!macro NSIS_HOOK_PREINSTALL
  ; Versão anterior (Electron, em %LOCALAPPDATA%\Programs\claude-monitor): fecha e desinstala em
  ; silêncio. Com --updated o desinstalador dela NÃO tira os hooks: o app novo os troca sozinho
  ; pelo executável nativo (de todas as contas) ao abrir.
  IfFileExists "$LOCALAPPDATA\Programs\claude-monitor\Uninstall Claude Monitor.exe" 0 cm_no_electron
    nsExec::Exec `powershell -NoProfile -NonInteractive -Command "Get-Process | Where-Object { $$_.Path -like '*\Programs\claude-monitor\*' } | Stop-Process -Force"`
    ExecWait `"$LOCALAPPDATA\Programs\claude-monitor\Uninstall Claude Monitor.exe" /S --updated _?=$LOCALAPPDATA\Programs\claude-monitor`
    Delete "$LOCALAPPDATA\Programs\claude-monitor\Uninstall Claude Monitor.exe"
    RMDir /r "$LOCALAPPDATA\Programs\claude-monitor"
    ; inicialização com o Windows da versão Electron (a nova registra a sua)
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "local.claude-monitor"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Claude Monitor"
  cm_no_electron:
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Veio da atualização automática da versão Electron (ela passa --updated): abre o monitor novo
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "--updated" $R1
  IfErrors cm_no_run
    Exec `"$INSTDIR\${MAINBINARYNAME}.exe"`
  cm_no_run:
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; Desinstalação feita pelo usuário (não silenciosa, como numa atualização): tira os hooks do
  ; Claude Code de todas as contas, senão eles apontariam para um executável apagado
  IfSilent cm_keep_hooks
    nsExec::Exec `"$INSTDIR\native\claude-monitor-hook.exe" uninstall-hooks`
  cm_keep_hooks:
!macroend
