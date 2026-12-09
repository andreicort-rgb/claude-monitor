; Ajustes do instalador do Claude Monitor

!macro customInstall
  ; atalho antigo de inicialização criado pelo setup.ps1 (versão de desenvolvimento)
  Delete "$SMSTARTUP\Claude Monitor.lnk"
  ; instalação nova: já inicia com o Windows (o mesmo valor que o app liga/desliga)
  ${ifNot} ${isUpdated}
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "local.claude-monitor" '"$INSTDIR\Claude Monitor.exe"'
  ${endIf}
!macroend

!macro customUnInstall
  ${ifNot} ${isUpdated}
    ; tira a inicialização com o Windows
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "local.claude-monitor"
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Claude Monitor"
    ; remove os hooks do Claude Code (senão eles apontariam para arquivos apagados)
    System::Call 'Kernel32::SetEnvironmentVariable(t "ELECTRON_RUN_AS_NODE", t "1")'
    nsExec::Exec '"$INSTDIR\Claude Monitor.exe" "$INSTDIR\resources\app.asar.unpacked\scripts\uninstall-hooks.js"'
  ${endIf}
!macroend
