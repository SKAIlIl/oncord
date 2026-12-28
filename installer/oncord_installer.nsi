; Oncord Windows 10/11 (x64) Production NSIS Installer
; Automatically bootstraps Microsoft Edge WebView2 Runtime if missing,
; installs Oncord Desktop + Companion Local Server/SFU + Shortcuts + Uninstaller,
; and supports Tauri v2 Updater silent upgrades (/S).

Unicode True
!include "MUI2.nsh"
!include "nsDialogs.nsh"
!include "FileFunc.nsh"

!ifndef APP_VERSION
  !define APP_VERSION "0.1.0"
!endif

!define APP_NAME "Oncord"
!define APP_PUBLISHER "Oncord Engineering"
!define APP_EXE "oncord-desktop.exe"
!define SERVER_EXE "oncord-server.exe"
!define UNINSTALL_REG "Software\Microsoft\Windows\CurrentVersion\Uninstall\Oncord"
!define WEBVIEW2_CLIENT_GUID "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

Name "${APP_NAME} ${APP_VERSION}"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\Oncord"
InstallDirRegKey HKCU "Software\Oncord" "Install_Dir"
RequestExecutionLevel user
SetCompressor /SOLID lzma

!define MUI_ICON "${ICON_PATH}"
!define MUI_UNICON "${ICON_PATH}"
!define MUI_ABORTWARNING

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Khởi chạy Oncord ngay sau khi hoàn tất"
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "Vietnamese"
!insertmacro MUI_LANGUAGE "English"

Section "Oncord Core & Auto-Dependencies" SecCore
  SectionIn RO

  ; Stop running instances cleanly during an auto-update
  nsExec::ExecToLog 'taskkill /F /IM ${APP_EXE}'
  nsExec::ExecToLog 'taskkill /F /IM ${SERVER_EXE}'

  ; 1. Check & Auto-Download Microsoft Edge WebView2 Evergreen Runtime if missing on target PC
  ReadRegStr $0 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\${WEBVIEW2_CLIENT_GUID}" "pv"
  StrCmp $0 "" 0 WebView2Present
  ReadRegStr $0 HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\${WEBVIEW2_CLIENT_GUID}" "pv"
  StrCmp $0 "" 0 WebView2Present
  ReadRegStr $0 HKCU "Software\Microsoft\EdgeUpdate\Clients\${WEBVIEW2_CLIENT_GUID}" "pv"
  StrCmp $0 "" 0 WebView2Present

  DetailPrint "Đang tải tự động Microsoft Edge WebView2 Runtime cho hệ thống..."
  nsExec::ExecToLog 'powershell -NoProfile -ExecutionPolicy Bypass -Command "Invoke-WebRequest -Uri \"https://go.microsoft.com/fwlink/p/?LinkId=2124703\" -OutFile \"$TEMP\MicrosoftEdgeWebview2Setup.exe\" -UseBasicParsing; Start-Process -FilePath \"$TEMP\MicrosoftEdgeWebview2Setup.exe\" -ArgumentList \"/silent\",\"/install\" -Wait"'

WebView2Present:
  DetailPrint "WebView2 Runtime đã sẵn sàng ($0)."

  ; 2. Copy Release Binaries & Assets
  SetOutPath "$INSTDIR"
  File "${DESKTOP_BIN}"
  File "${SERVER_BIN}"
  File "${ICON_PATH}"
  !ifdef WEBVIEW2_LOADER_DLL
    File /nonfatal "${WEBVIEW2_LOADER_DLL}"
  !endif

  ; Prepare Local Data & Message Vault Directories
  CreateDirectory "$LOCALAPPDATA\Oncord\server"
  CreateDirectory "$LOCALAPPDATA\Oncord\client"

  ; 3. Shortcuts & Windows Installed Apps Registry Metadata
  CreateDirectory "$SMPROGRAMS\Oncord"
  CreateShortCut "$SMPROGRAMS\Oncord\Oncord.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\icon.ico"
  CreateShortCut "$SMPROGRAMS\Oncord\Gỡ cài đặt Oncord.lnk" "$INSTDIR\Uninstall.exe"
  CreateShortCut "$DESKTOP\Oncord.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\icon.ico"

  WriteRegStr HKCU "Software\Oncord" "Install_Dir" "$INSTDIR"
  WriteUninstaller "$INSTDIR\Uninstall.exe"

  WriteRegStr HKCU "${UNINSTALL_REG}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_REG}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${UNINSTALL_REG}" "Publisher" "${APP_PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_REG}" "DisplayIcon" "$INSTDIR\icon.ico"
  WriteRegStr HKCU "${UNINSTALL_REG}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_REG}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNINSTALL_REG}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_REG}" "NoRepair" 1

  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTALL_REG}" "EstimatedSize" "$0"
SectionEnd

Section "Uninstall"
  nsExec::ExecToLog 'taskkill /F /IM ${APP_EXE}'
  nsExec::ExecToLog 'taskkill /F /IM ${SERVER_EXE}'

  ; Remove Windows Autostart entry if set
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "Oncord"

  Delete "$DESKTOP\Oncord.lnk"
  RMDir /r "$SMPROGRAMS\Oncord"
  Delete "$INSTDIR\${APP_EXE}"
  Delete "$INSTDIR\${SERVER_EXE}"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\icon.ico"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"

  DeleteRegKey HKCU "${UNINSTALL_REG}"
  DeleteRegKey HKCU "Software\Oncord"

  IfSilent SkipDataPrompt
  MessageBox MB_YESNO|MB_ICONQUESTION "Bạn có muốn xóa luôn dữ liệu tin nhắn lưu cục bộ tại $LOCALAPPDATA\Oncord không?" IDNO SkipDataPrompt
  RMDir /r "$LOCALAPPDATA\Oncord"
SkipDataPrompt:
SectionEnd
