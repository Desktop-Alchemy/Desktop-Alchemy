!define PLUGIN_EXTENSION "Software\Classes\.m18plugin"
!define PLUGIN_PROGID "DesktopAlchemy.PluginPackage"
!define PLUGIN_CLASS "Software\Classes\${PLUGIN_PROGID}"

!macro NSIS_HOOK_POSTINSTALL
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
