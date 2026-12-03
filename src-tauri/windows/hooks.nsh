; NSIS installer hooks (Tauri 2)

; The finish-page desktop shortcut is opt-in.
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED

Var RestoreStartMenuShortcut

; Silent and passive installs skip the finish page.
!macro NSIS_HOOK_PREINSTALL
  ${If} ${Silent}
  ${OrIf} $PassiveMode = 1
    ${If} $NoShortcutMode != 1
    ${AndIf} $UpdateMode != 1
    ${AndIf} $WixMode != 1
    ${AndIfNot} ${FileExists} "$DESKTOP\${PRODUCTNAME}.lnk"
      StrCpy $NoShortcutMode 1
      StrCpy $RestoreStartMenuShortcut 1
    ${EndIf}
  ${EndIf}
!macroend

; Tauri's no-shortcut flag also skips Start menu shortcut creation.
!macro NSIS_HOOK_POSTINSTALL
  ${If} $RestoreStartMenuShortcut = 1
    StrCpy $NoShortcutMode 0
    !insertmacro MUI_STARTMENU_WRITE_BEGIN Application
      Call CreateOrUpdateStartMenuShortcut
    !insertmacro MUI_STARTMENU_WRITE_END
  ${EndIf}
!macroend

; Remove the optional daily auto-update task when the app is uninstalled.
!macro NSIS_HOOK_PREUNINSTALL
  nsExec::Exec 'schtasks.exe /Delete /TN "ChatGPT Installer AutoUpdate" /F'
!macroend
