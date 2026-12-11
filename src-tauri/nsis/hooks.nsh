!macro TDM_ENSURE_PLUGINS_GUARD
  ; Bundle tdm-process-guard.exe at NSIS compile time for BOTH installer and uninstaller.
  ; Never fall back to unguarded basename termination or assume an installed helper on disk exists.
  !if "$%TDM_PROCESS_GUARD_BIN%" == ""
    !error "TDM_PROCESS_GUARD_BIN environment variable must point to built tdm-process-guard.exe before compiling NSIS installer."
  !endif
  !if /FILEEXISTS "$%TDM_PROCESS_GUARD_BIN%"
    InitPluginsDir
    ${IfNot} ${FileExists} "$PLUGINSDIR\tdm-process-guard.exe"
      File "/oname=$PLUGINSDIR\tdm-process-guard.exe" "$%TDM_PROCESS_GUARD_BIN%"
    ${EndIf}
    ${IfNot} ${FileExists} "$PLUGINSDIR\tdm-process-guard.exe"
      Abort "Failed to extract embedded tdm-process-guard.exe into $PLUGINSDIR; failing closed."
    ${EndIf}
  !else
    !error "TDM_PROCESS_GUARD_BIN points to nonexistent binary: $%TDM_PROCESS_GUARD_BIN%"
  !endif
!macroend

!macro TDM_GUARD_INSTALL_DIR TARGET_DIR GUARD_MODE
  ${If} "${TARGET_DIR}" == ""
  ${OrIf} "${TARGET_DIR}" == "${PLACEHOLDER_INSTALL_DIR}"
    Abort "Refusing process guard invocation on unvalidated or placeholder target directory (${TARGET_DIR})."
  ${EndIf}
  !insertmacro TDM_ENSURE_PLUGINS_GUARD
  ExecWait '"$PLUGINSDIR\tdm-process-guard.exe" --install-dir "${TARGET_DIR}" --mode ${GUARD_MODE} --guard-upstream-basename tori-download-manager.exe --allow-force-after-graceful' $R0
  ${If} $R0 != 0
    Abort "TORI process identity guard blocked ${GUARD_MODE} for ${TARGET_DIR} (code $R0) to protect unrelated processes or unsafe paths."
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; Explicit destination semantics only: never silently redirect _qa or \temp\ destinations
  ; to live production %LOCALAPPDATA%\TORI Download Manager.
  !insertmacro TDM_GUARD_INSTALL_DIR "$INSTDIR" "preinstall"
!macroend

!macro NSIS_HOOK_LEGACY_PREINSTALL_CLEANUP
  ; Remove obsolete pre-V2 standalone Native Host / CLI placements strictly inside validated $INSTDIR
  ; after TDM_GUARD_INSTALL_DIR has verified ownership and stopped any in-dir processes.
  Delete "$INSTDIR\tdm-native-host.exe"
  Delete "$INSTDIR\tdm-cli.exe"
  Delete "$INSTDIR\resources\tdm-native-host.exe"
  Delete "$INSTDIR\resources\tdm-cli.exe"
  Delete "$INSTDIR\resources\bin\tdm-native-host.exe"
  Delete "$INSTDIR\resources\bin\tdm-cli.exe"
  RMDir "$INSTDIR\resources\bin"
  RMDir "$INSTDIR\resources"
!macroend

!macro NSIS_HOOK_LEGACY_POSTINSTALL_CLEANUP
  ; When PageLeaveReinstall safely bypassed an unguarded legacy (< 2.0.0-rc.1) uninstaller
  ; and the user selected a different destination directory, clean only known legacy files inside
  ; $LegacyUpgradePrevDir after guarding it explicitly. Never touch AppData SQLite/settings/Downloads.
  ${If} $LegacyUninstallBypassed = 1
  ${AndIf} $LegacyUpgradePrevDir != ""
  ${AndIf} $LegacyUpgradePrevDir != "$INSTDIR"
    !insertmacro TDM_GUARD_INSTALL_DIR "$LegacyUpgradePrevDir" "preuninstall"

    Delete "$LegacyUpgradePrevDir\${MAINBINARYNAME}.exe"
    Delete "$LegacyUpgradePrevDir\tdm-native-host.exe"
    Delete "$LegacyUpgradePrevDir\tdm-cli.exe"
    Delete "$LegacyUpgradePrevDir\bin\tdm-native-host.exe"
    Delete "$LegacyUpgradePrevDir\bin\tdm-cli.exe"
    Delete "$LegacyUpgradePrevDir\bin\tdm-process-guard.exe"
    Delete "$LegacyUpgradePrevDir\bin\ffmpeg.exe"
    Delete "$LegacyUpgradePrevDir\bin\ffprobe.exe"
    Delete "$LegacyUpgradePrevDir\bin\yt-dlp.exe"
    Delete "$LegacyUpgradePrevDir\LICENSE-THIRD-PARTY.txt"
    Delete "$LegacyUpgradePrevDir\uninstall.exe"
    RMDir "$LegacyUpgradePrevDir\bin"
    RMDir "$LegacyUpgradePrevDir"

    !insertmacro MUI_STARTMENU_GETFOLDER Application $AppStartMenuFolder
    !insertmacro IsShortcutTarget "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk" "$LegacyUpgradePrevDir\${MAINBINARYNAME}.exe"
    Pop $0
    ${If} $0 = 1
      !insertmacro UnpinShortcut "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
      Delete "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
      RMDir "$SMPROGRAMS\$AppStartMenuFolder"
    ${EndIf}
    !insertmacro IsShortcutTarget "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$LegacyUpgradePrevDir\${MAINBINARYNAME}.exe"
    Pop $0
    ${If} $0 = 1
      !insertmacro UnpinShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk"
      Delete "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    ${EndIf}
    !insertmacro IsShortcutTarget "$DESKTOP\${PRODUCTNAME}.lnk" "$LegacyUpgradePrevDir\${MAINBINARYNAME}.exe"
    Pop $0
    ${If} $0 = 1
      !insertmacro UnpinShortcut "$DESKTOP\${PRODUCTNAME}.lnk"
      Delete "$DESKTOP\${PRODUCTNAME}.lnk"
    ${EndIf}
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Register matching V2 Native Messaging Host strictly from $INSTDIR\bin\tdm-native-host.exe.
  ${IfNot} ${FileExists} "$INSTDIR\bin\tdm-native-host.exe"
    Abort "Matching V2 Native Host missing at $INSTDIR\bin\tdm-native-host.exe; failing closed."
  ${EndIf}
  ExecWait '"$INSTDIR\bin\tdm-native-host.exe" --register' $R0
  ${If} $R0 != 0
    Abort "Failed to register Native Messaging Host from $INSTDIR\bin\tdm-native-host.exe (code $R0)."
  ${EndIf}

  ; Safely verify and stop any browser-respawned TORI Desktop strictly inside $INSTDIR
  ; using bundled $PLUGINSDIR\tdm-process-guard.exe.
  !insertmacro TDM_GUARD_INSTALL_DIR "$INSTDIR" "postinstall"
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  ; Verify and gracefully stop ONLY processes owned by canonical $INSTDIR using the
  ; uninstaller-bundled $PLUGINSDIR\tdm-process-guard.exe (resilient if $INSTDIR\bin\ is incomplete).
  !insertmacro TDM_GUARD_INSTALL_DIR "$INSTDIR" "preuninstall"

  ; Unregister Native Messaging Host cleanly before removing binaries
  ${If} ${FileExists} "$INSTDIR\bin\tdm-native-host.exe"
    ExecWait '"$INSTDIR\bin\tdm-native-host.exe" --unregister'
  ${ElseIf} ${FileExists} "$INSTDIR\tdm-native-host.exe"
    ExecWait '"$INSTDIR\tdm-native-host.exe" --unregister'
  ${ElseIf} ${FileExists} "$INSTDIR\resources\bin\tdm-native-host.exe"
    ExecWait '"$INSTDIR\resources\bin\tdm-native-host.exe" --unregister'
  ${ElseIf} ${FileExists} "$INSTDIR\resources\tdm-native-host.exe"
    ExecWait '"$INSTDIR\resources\tdm-native-host.exe" --unregister'
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  ; Clean up browser registry registrations and host manifests while preserving
  ; %APPDATA%\tori-download-manager\tdm_storage.sqlite*, settings, and user downloads.
  DeleteRegKey HKCU "Software\Google\Chrome\NativeMessagingHosts\com.tori.download_manager"
  DeleteRegKey HKCU "Software\Microsoft\Edge\NativeMessagingHosts\com.tori.download_manager"
  DeleteRegKey HKCU "Software\Mozilla\NativeMessagingHosts\com.tori.download_manager"

  Delete "$APPDATA\tori-download-manager\com.tori.download_manager.json"
  Delete "$APPDATA\tori-download-manager\com.tori.download_manager.firefox.json"
!macroend
