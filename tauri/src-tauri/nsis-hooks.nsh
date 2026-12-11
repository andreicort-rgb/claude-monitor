; Ganchos do instalador do Claude Monitor (Tauri)

!include "FileFunc.nsh"

!macro NSIS_HOOK_PREINSTALL
  ; Versão anterior (Electron, em %LOCALAPPDATA%\Programs\Claude Monitor): fecha e apaga.
  ; Não roda o desinstalador dela, que tiraria os hooks do Claude Code: o app novo os troca
  ; sozinho pelo executável nativo (de todas as contas) ao abrir.
  StrCpy $R9 "$LOCALAPPDATA\Programs\Claude Monitor"
  IfFileExists "$R9\resources\app.asar" cm_electron 0
  StrCpy $R9 "$LOCALAPPDATA\Programs\claude-monitor"
  IfFileExists "$R9\resources\app.asar" cm_electron cm_no_electron
  cm_electron:
    nsExec::Exec `powershell -NoProfile -NonInteractive -Command "Get-Process | Where-Object { $$_.Path -like '$R9\*' } | Stop-Process -Force"`
    Sleep 1500 ; os processos fechados ainda soltam os arquivos
    RMDir /r "$R9"
    IfFileExists "$R9\*.*" 0 +3
      Sleep 2000
      RMDir /r "$R9"
    ; entrada em "Aplicativos instalados" (UUID que o electron-builder gera do appId local.claude-monitor)
    DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\1bdb5d1d-e965-5534-8dca-179c668dc89e"
    ; inicialização com o Windows da versão Electron (a nova registra a sua ao abrir)
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "local.claude-monitor"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "electron.app.Claude Monitor"
    ; atalhos antigos (o instalador novo cria os seus logo depois)
    Delete "$DESKTOP\Claude Monitor.lnk"
    Delete "$SMPROGRAMS\Claude Monitor.lnk"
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
  ; Só numa desinstalação feita pelo usuário tira os hooks do Claude Code (de todas as contas).
  ; Atualização e reinstalação rodam este desinstalador em modo silencioso (/S), passivo (/P)
  ; ou com /UPDATE: aí os hooks ficam (o app novo os usa).
  IfSilent cm_keep_hooks
  ${un.GetParameters} $R0
  ClearErrors
  ${un.GetOptions} $R0 "/P" $R1
  IfErrors 0 cm_keep_hooks
  ClearErrors
  ${un.GetOptions} $R0 "/UPDATE" $R1
  IfErrors 0 cm_keep_hooks
    nsExec::Exec `"$INSTDIR\native\claude-monitor-hook.exe" uninstall-hooks`
  cm_keep_hooks:
!macroend
