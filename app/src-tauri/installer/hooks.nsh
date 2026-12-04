; Installer hooks for Sluice (deployment plan windows-installer, W4), included by Tauri's NSIS
; template. They register Sluice's browser host for the current user: Chrome and Edge read the
; Chromium manifest, Firefox its own. Both manifests are installed next to sluice-host.exe and
; name it by a path relative to themselves, so only these keys hold the install folder.

!define SLUICE_HOST_NAME "local.sluice.host"
!define SLUICE_CHROME_KEY "Software\Google\Chrome\NativeMessagingHosts\${SLUICE_HOST_NAME}"
!define SLUICE_EDGE_KEY "Software\Microsoft\Edge\NativeMessagingHosts\${SLUICE_HOST_NAME}"
!define SLUICE_FIREFOX_KEY "Software\Mozilla\NativeMessagingHosts\${SLUICE_HOST_NAME}"

!macro NSIS_HOOK_POSTINSTALL
  WriteRegStr HKCU "${SLUICE_CHROME_KEY}" "" "$INSTDIR\sluice-host.chromium.json"
  WriteRegStr HKCU "${SLUICE_EDGE_KEY}" "" "$INSTDIR\sluice-host.chromium.json"
  WriteRegStr HKCU "${SLUICE_FIREFOX_KEY}" "" "$INSTDIR\sluice-host.firefox.json"
!macroend

; Deletes a browser's registration only while it still points at this install, so that another
; install or a development registration (scripts\register-dev-host.ps1) stays.
!macro SLUICE_UNREGISTER KEY MANIFEST
  Push $0
  ReadRegStr $0 HKCU "${KEY}" ""
  ${If} $0 == "$INSTDIR\${MANIFEST}"
    DeleteRegKey HKCU "${KEY}"
  ${EndIf}
  Pop $0
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro SLUICE_UNREGISTER "${SLUICE_CHROME_KEY}" "sluice-host.chromium.json"
  !insertmacro SLUICE_UNREGISTER "${SLUICE_EDGE_KEY}" "sluice-host.chromium.json"
  !insertmacro SLUICE_UNREGISTER "${SLUICE_FIREFOX_KEY}" "sluice-host.firefox.json"
!macroend
