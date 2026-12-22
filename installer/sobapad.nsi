; SobaPad installer (NSIS, Unicode). Build with scripts/build-installer.ps1.
; Per-user install (no administrator rights). Same install folder / uninstall key as the 0.x installer,
; so installing this version upgrades an existing installation in place.
; Defines expected from the command line: VERSION, EXE_PATH, ICON_PATH, DOC_DIR (LICENSE files), OUTFILE

Unicode true
!include "MUI2.nsh"

!define APP "SobaPad"
!define EXE "sobapad.exe"
!define PUBLISHER "SobaPad"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP}"
!define WND_CLASS "SobaPadNative"

Name "${APP}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\${APP}"
InstallDirRegKey HKCU "Software\${PUBLISHER}\${APP}" ""
RequestExecutionLevel user
SetCompressor /SOLID lzma
BrandingText "${APP} ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=1041 "ProductName" "${APP}"
VIAddVersionKey /LANG=1041 "FileDescription" "${APP} Setup"
VIAddVersionKey /LANG=1041 "CompanyName" "${PUBLISHER}"
VIAddVersionKey /LANG=1041 "LegalCopyright" "GPL-3.0-or-later"
VIAddVersionKey /LANG=1041 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1041 "ProductVersion" "${VERSION}"

!define MUI_ICON "${ICON_PATH}"
!define MUI_UNICON "${ICON_PATH}"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"

; Tell the user, before installing, what is registered in Windows (SignPath: warn about system changes)
!define MUI_DIRECTORYPAGE_TEXT_TOP "${APP} を Windows の「プログラムから開く」と「既定のアプリ」の候補に登録します(既定のアプリは変えません)。登録はアンインストールで解除します。"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Japanese"

; Do not overwrite a running copy: ask the user to close it first.
Function CheckRunning
  retry:
  FindWindow $0 "${WND_CLASS}"
  IntCmp $0 0 done
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "${APP} が起動しています。終了してから「再試行」を押してください。" IDRETRY retry
  Abort
  done:
FunctionEnd

Function .onInit
  Call CheckRunning
FunctionEnd

Function un.onInit
  Call un.CheckRunning
FunctionEnd

Function un.CheckRunning
  retry:
  FindWindow $0 "${WND_CLASS}"
  IntCmp $0 0 done
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "${APP} が起動しています。終了してから「再試行」を押してください。" IDRETRY retry
  Abort
  done:
FunctionEnd

Section "Install"
  SetOutPath "$INSTDIR"
  File "/oname=${EXE}" "${EXE_PATH}"
  File "/oname=LICENSE.txt" "${DOC_DIR}\LICENSE"
  File "${DOC_DIR}\THIRD_PARTY_LICENSES.txt"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; Add SobaPad to "Default apps" / "Open with" (does not change any default; the user chooses in Windows).
  nsExec::Exec '"$INSTDIR\${EXE}" --register-association'

  CreateShortcut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\${EXE}" "" "$INSTDIR\${EXE}" 0

  WriteRegStr HKCU "Software\${PUBLISHER}\${APP}" "" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
SectionEnd

; User data (settings, session, history) lives in %APPDATA%\SobaPad and is kept.
Section "Uninstall"
  nsExec::Exec '"$INSTDIR\${EXE}" --unregister-association'
  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\THIRD_PARTY_LICENSES.txt"
  Delete "$INSTDIR\uninstall.exe"
  Delete "$SMPROGRAMS\${APP}.lnk"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${UNINST_KEY}"
  DeleteRegKey HKCU "Software\${PUBLISHER}\${APP}"
  DeleteRegKey /ifempty HKCU "Software\${PUBLISHER}"
SectionEnd
