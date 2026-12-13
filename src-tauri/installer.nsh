; Typing `rotae` in a terminal works after installing. The program changes the PATH itself: a PATH
; can be longer than any text NSIS holds, and would come back cut short.
!include WinMessages.nsh

!macro NSIS_HOOK_POSTINSTALL
  nsExec::Exec '"$INSTDIR\Rotae.exe" --path add'
  Pop $0
  SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  nsExec::Exec '"$INSTDIR\Rotae.exe" --path remove'
  Pop $0
  SendMessage ${HWND_BROADCAST} ${WM_SETTINGCHANGE} 0 "STR:Environment" /TIMEOUT=5000
!macroend

; The add-ons (about 1.5 GB) came with the install command or were downloaded in Settings; an update keeps them.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    RMDir /r "$LOCALAPPDATA\${PRODUCTNAME}\tools"
  ${EndIf}
!macroend
