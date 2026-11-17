; The game mode's administrator half (see gamemode.rs): two tasks with highest privileges that
; the app starts on demand, so turning the mode on never shows a UAC prompt.
!macro NAVI_GAME_MODE_TASK NAME ARG
  nsExec::Exec `powershell -NoProfile -ExecutionPolicy Bypass -Command "$$a = New-ScheduledTaskAction -Execute '$INSTDIR\${MAINBINARYNAME}.exe' -Argument '--game-mode-admin ${ARG}'; $$s = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit (New-TimeSpan -Minutes 5); Register-ScheduledTask -TaskPath '\Navi\' -TaskName '${NAME}' -Action $$a -Settings $$s -RunLevel Highest -Force"`
  Pop $0
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro NAVI_GAME_MODE_TASK ModoJogoOn on
  !insertmacro NAVI_GAME_MODE_TASK ModoJogoOff off
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::Exec 'schtasks /Delete /TN "Navi\ModoJogoOn" /F'
  Pop $0
  nsExec::Exec 'schtasks /Delete /TN "Navi\ModoJogoOff" /F'
  Pop $0
!macroend
