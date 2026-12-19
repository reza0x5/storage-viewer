; Storage Viewer — installer per-user untuk Windows 10/11 64-bit.
; Build di Windows/Linux dengan NSIS:  makensis installer/StorageViewer.nsi

Unicode true
SetCompressor /SOLID lzma
RequestExecutionLevel user

!include "MUI2.nsh"
!include "x64.nsh"

!define APP_NAME "Storage Viewer"
!define APP_VERSION "0.1.0"
!define APP_EXE "StorageViewer.exe"
!define APP_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Storage Viewer"

Name "${APP_NAME}"
OutFile "../dist/StorageViewer-Setup.exe"
InstallDir "$LOCALAPPDATA\Programs\Storage Viewer"
InstallDirRegKey HKCU "Software\Storage Viewer" "InstallDir"

VIProductVersion "0.1.0.0"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "FileDescription" "Installer ${APP_NAME}"
VIAddVersionKey "FileVersion" "${APP_VERSION}"
VIAddVersionKey "ProductVersion" "${APP_VERSION}"
VIAddVersionKey "LegalCopyright" ""

!define MUI_ICON "../assets/StorageViewer.ico"
!define MUI_UNICON "../assets/StorageViewer.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Jalankan ${APP_NAME}"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "Indonesian"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "Aplikasi ini hanya bisa dipasang di Windows 64-bit."
    Abort
  ${EndIf}
FunctionEnd

Section "Storage Viewer" SecMain
  SetShellVarContext current
  SetOutPath "$INSTDIR"
  File "../dist/${APP_EXE}"
  File "../assets/StorageViewer.ico"
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  CreateShortcut "$DESKTOP\Storage Viewer.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\StorageViewer.ico" 0
  CreateDirectory "$SMPROGRAMS\Storage Viewer"
  CreateShortcut "$SMPROGRAMS\Storage Viewer\Storage Viewer.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\StorageViewer.ico" 0
  CreateShortcut "$SMPROGRAMS\Storage Viewer\Uninstall Storage Viewer.lnk" "$INSTDIR\Uninstall.exe"

  WriteRegStr HKCU "Software\Storage Viewer" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "${APP_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${APP_KEY}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${APP_KEY}" "DisplayIcon" "$INSTDIR\StorageViewer.ico"
  WriteRegStr HKCU "${APP_KEY}" "Publisher" ""
  WriteRegStr HKCU "${APP_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${APP_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${APP_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${APP_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${APP_KEY}" "NoRepair" 1
  WriteRegDWORD HKCU "${APP_KEY}" "EstimatedSize" 12000
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  Delete "$DESKTOP\Storage Viewer.lnk"
  Delete "$SMPROGRAMS\Storage Viewer\Storage Viewer.lnk"
  Delete "$SMPROGRAMS\Storage Viewer\Uninstall Storage Viewer.lnk"
  RMDir "$SMPROGRAMS\Storage Viewer"
  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\StorageViewer.ico"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKCU "${APP_KEY}"
  DeleteRegKey HKCU "Software\Storage Viewer"
SectionEnd
