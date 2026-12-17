; Hooks of the Windows installer (bundle.windows.nsis.installerHooks in tauri.conf.json).

; Removes the Python folder of an earlier install before the new files are copied, so packages of two versions never mix.
; The app is closed first, as the install step itself does, since a running app holds files of that folder open.
!macro NSIS_HOOK_PREINSTALL
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  RMDir /r "$INSTDIR\repo\host\py\python"
  ; An app the installer closed leaves its run marker, which the next start reports as an unexpected exit (app/src-tauri/src/report.rs).
  Delete "$LOCALAPPDATA\${BUNDLEID}\logs\running-*.txt"
!macroend
