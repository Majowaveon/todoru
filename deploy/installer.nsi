Unicode true

!include "MUI2.nsh"

!ifndef PRODUCT_VERSION
  !define PRODUCT_VERSION "dev"
!endif
!ifndef DESKTOP_BIN
  !define DESKTOP_BIN "..\target\release\todoru-desktop.exe"
!endif
!ifndef CLI_BIN
  !define CLI_BIN "..\target\release\todoru.exe"
!endif
!ifndef APP_ICON
  !define APP_ICON "..\target\todoru.ico"
!endif
!ifndef OUTFILE
  !define OUTFILE "..\dist\todoru-setup-windows-x86_64-${PRODUCT_VERSION}.exe"
!endif

!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\todoru"
!define AUTOSTART_KEY "Software\Microsoft\Windows\CurrentVersion\Run"

Name "todoru ${PRODUCT_VERSION}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\todoru"
InstallDirRegKey HKCU "${UNINST_KEY}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma
ShowInstDetails nevershow
ShowUninstDetails nevershow

!define MUI_ICON "${APP_ICON}"
!define MUI_UNICON "${APP_ICON}"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\todoru-desktop.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Launch todoru"

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"

Section "Install"
  ; Gracefully stop any running todoru-desktop instance before overwriting binaries
  nsExec::ExecToStack 'taskkill /IM todoru-desktop.exe /F'
  Pop $0
  Sleep 350

  SetOutPath "$INSTDIR"
  File "/oname=todoru-desktop.exe" "${DESKTOP_BIN}"
  File "/oname=todoru.exe" "${CLI_BIN}"

  WriteUninstaller "$INSTDIR\Uninstall.exe"

  ; Start Menu shortcuts
  CreateDirectory "$SMPROGRAMS\todoru"
  CreateShortCut "$SMPROGRAMS\todoru\todoru.lnk" "$INSTDIR\todoru-desktop.exe" "" "$INSTDIR\todoru-desktop.exe" 0
  CreateShortCut "$SMPROGRAMS\todoru\Uninstall todoru.lnk" "$INSTDIR\Uninstall.exe" "" "$INSTDIR\Uninstall.exe" 0

  ; Register per-user Uninstall entry in Windows Apps & Features
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "todoru"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${PRODUCT_VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "todoru"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\todoru-desktop.exe,0"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" "$\"$INSTDIR\Uninstall.exe$\""
  WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" "$\"$INSTDIR\Uninstall.exe$\" /S"
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1

  ; Notify Windows Shell to refresh Start Menu / Explorer icon cache immediately
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, i 0, i 0)'
SectionEnd

Section "Uninstall"
  nsExec::ExecToStack 'taskkill /IM todoru-desktop.exe /F'
  Pop $0
  Sleep 350

  Delete "$INSTDIR\todoru-desktop.exe"
  Delete "$INSTDIR\todoru-desktop.exe.old"
  Delete "$INSTDIR\todoru-desktop.exe.new"
  Delete "$INSTDIR\todoru.exe"
  Delete "$INSTDIR\todoru.exe.old"
  Delete "$INSTDIR\todoru.exe.new"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"

  Delete "$SMPROGRAMS\todoru\todoru.lnk"
  Delete "$SMPROGRAMS\todoru\Uninstall todoru.lnk"
  RMDir "$SMPROGRAMS\todoru"

  ; Clean up autostart & uninstall registry entries (user data in %APPDATA%\todoru is preserved)
  DeleteRegValue HKCU "${AUTOSTART_KEY}" "todoru"
  DeleteRegKey HKCU "${UNINST_KEY}"
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, i 0, i 0)'
SectionEnd
