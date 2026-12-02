!define PLUGIN_EXTENSION "Software\Classes\.m18plugin"
!define PLUGIN_PROGID "DesktopAlchemy.PluginPackage"
!define PLUGIN_CLASS "Software\Classes\${PLUGIN_PROGID}"
!define UPDATE_INSTALL_KEY "Software\dev.masterain.desktopalchemy"
!define LOGIN_STARTUP_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define LOGIN_STARTUP_NAME "Desktop Alchemy"

!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr SHCTX "${UPDATE_INSTALL_KEY}" "InstallExecutable" "$INSTDIR\${MAINBINARYNAME}.exe"
  WriteRegStr SHCTX "${PLUGIN_CLASS}" "" "Desktop Alchemy Plugin Package"
  WriteRegStr SHCTX "${PLUGIN_CLASS}\DefaultIcon" "" "$\"$INSTDIR\icons\m18plugin.ico$\",0"
  WriteRegStr SHCTX "${PLUGIN_CLASS}\shell" "" "open"
  WriteRegStr SHCTX "${PLUGIN_CLASS}\shell\open\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
  WriteRegStr SHCTX "${PLUGIN_EXTENSION}\OpenWithProgids" "${PLUGIN_PROGID}" ""
  ReadRegStr $R0 HKCR ".m18plugin" ""
  ${If} $R0 == ""
    WriteRegStr SHCTX "${PLUGIN_EXTENSION}" "" "${PLUGIN_PROGID}"
  ${EndIf}
  !insertmacro UPDATEFILEASSOC
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    ReadRegStr $R0 HKCU "${LOGIN_STARTUP_KEY}" "${LOGIN_STARTUP_NAME}"
    ${If} $R0 == "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" --login-startup"
      DeleteRegValue HKCU "${LOGIN_STARTUP_KEY}" "${LOGIN_STARTUP_NAME}"
    ${EndIf}
  ${EndIf}
  ReadRegStr $R0 SHCTX "${UPDATE_INSTALL_KEY}" "InstallExecutable"
  ${If} $R0 == "$INSTDIR\${MAINBINARYNAME}.exe"
    DeleteRegValue SHCTX "${UPDATE_INSTALL_KEY}" "InstallExecutable"
    DeleteRegKey /ifempty SHCTX "${UPDATE_INSTALL_KEY}"
  ${EndIf}
  ReadRegStr $R0 SHCTX "${PLUGIN_CLASS}\shell\open\command" ""
  ${If} $R0 == "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
    ReadRegStr $R0 SHCTX "${PLUGIN_EXTENSION}" ""
    ${If} $R0 == "${PLUGIN_PROGID}"
      DeleteRegValue SHCTX "${PLUGIN_EXTENSION}" ""
    ${EndIf}
    DeleteRegValue SHCTX "${PLUGIN_EXTENSION}\OpenWithProgids" "${PLUGIN_PROGID}"
    DeleteRegKey /ifempty SHCTX "${PLUGIN_EXTENSION}\OpenWithProgids"
    DeleteRegKey /ifempty SHCTX "${PLUGIN_EXTENSION}"
    DeleteRegKey SHCTX "${PLUGIN_CLASS}"
    !insertmacro UPDATEFILEASSOC
  ${EndIf}
!macroend
