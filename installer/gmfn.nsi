Unicode true
RequestExecutionLevel user

!include "MUI2.nsh"
!include "x64.nsh"
!include "LogicLib.nsh"

!define APP "GMFN Launcher"
!define UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\GMFNLauncher"
!define WEBVIEW_KEY "SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

Name "${APP}"
OutFile "${OUTPUT}"
InstallDir "$LOCALAPPDATA\Programs\"
SetCompressor /SOLID lzma
VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=1049 "ProductName" "${APP}"
VIAddVersionKey /LANG=1049 "FileDescription" "Установщик GMFN Launcher"
VIAddVersionKey /LANG=1049 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=1049 "LegalCopyright" "GMFN Launcher"

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_WELCOME
!define MUI_DIRECTORYPAGE_TEXT_TOP "Выберите родительский каталог. Установщик создаст в нём папку GMFN Launcher."
!define MUI_DIRECTORYPAGE_TEXT_DESTINATION "Родительский каталог"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\GMFN-Launcher.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Запустить GMFN Launcher"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Russian"

!macro OpenInstallLocks
  CreateDirectory "$INSTDIR\.gmfn-update"
  ; Only open locks in a real directory, without following a junction.
  System::Call 'kernel32::GetFileAttributesW(w "$INSTDIR\.gmfn-update") i .r8'
  IntOp $8 $8 & 0x410
  ${If} $8 <> 0x10
    MessageBox MB_OK|MB_ICONSTOP "Не удалось открыть папку обновлений GMFN Launcher." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
  System::Call 'kernel32::CreateFileW(w "$INSTDIR\.gmfn-update\update.lock", i 0xC0000000, i 0, p 0, i 4, i 0x80, p 0) p .r8'
  ${If} $8 == -1
    MessageBox MB_OK|MB_ICONSTOP "Закройте GMFN Launcher или выберите другую папку с правом записи." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
  System::Call 'kernel32::CreateFileW(w "$INSTDIR\.gmfn-update\sessions.lock", i 0xC0000000, i 0, p 0, i 4, i 0x80, p 0) p .r9'
  ${If} $9 == -1
    System::Call 'kernel32::CloseHandle(p r8)'
    MessageBox MB_OK|MB_ICONSTOP "Закройте GMFN Launcher и повторите попытку." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
!macroend

!macro CloseInstallLocks
  System::Call 'kernel32::CloseHandle(p r9)'
  System::Call 'kernel32::CloseHandle(p r8)'
!macroend

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "Для GMFN Launcher нужна 64-разрядная Windows."
    Abort
  ${EndIf}
FunctionEnd

Section "GMFN Launcher"
  SetShellVarContext current
  SetRegView 32
  ReadRegStr $0 HKLM "${WEBVIEW_KEY}" "pv"
  ${If} $0 == ""
  ${OrIf} $0 == "0.0.0.0"
    ReadRegStr $0 HKCU "${WEBVIEW_KEY}" "pv"
  ${EndIf}
  ${If} $0 == ""
  ${OrIf} $0 == "0.0.0.0"
    InitPluginsDir
    SetOutPath "$PLUGINSDIR"
    File "/oname=MicrosoftEdgeWebview2Setup.exe" "${WEBVIEW_BOOTSTRAPPER}"
    ExecWait '"$PLUGINSDIR\MicrosoftEdgeWebview2Setup.exe" /silent /install' $0
    ${If} $0 != 0
      MessageBox MB_OK|MB_ICONSTOP "Не удалось установить Microsoft Edge WebView2. Проверьте подключение к интернету и повторите установку."
      Abort
    ${EndIf}
  ${EndIf}

  StrCpy $INSTDIR "$INSTDIR\${APP}"
  !insertmacro OpenInstallLocks
  ${If} ${FileExists} "$INSTDIR\.gmfn-update\pending\*.*"
    !insertmacro CloseInstallLocks
    MessageBox MB_OK|MB_ICONSTOP "Откройте установленный лаунчер, чтобы завершить отложенное обновление." /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
  SetOutPath "$INSTDIR"
  File "${ASSETS}\gmfn-desktop.exe"
  File "${ASSETS}\WebView2Loader.dll"
  File "${ASSETS}\GMFN-Launcher.exe"
  File "${ASSETS}\update-win-x64.json"
  WriteUninstaller "$INSTDIR\GMFN-Uninstall.exe"
  CreateShortCut "$SMPROGRAMS\${APP}.lnk" "$INSTDIR\GMFN-Launcher.exe" "" "$INSTDIR\gmfn-desktop.exe" 0
  CreateShortCut "$DESKTOP\${APP}.lnk" "$INSTDIR\GMFN-Launcher.exe" "" "$INSTDIR\gmfn-desktop.exe" 0

  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\gmfn-desktop.exe"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\GMFN-Uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  !insertmacro CloseInstallLocks
SectionEnd

Section "Uninstall"
  SetShellVarContext current
  SetRegView 32
  !insertmacro OpenInstallLocks
  ReadRegStr $0 HKCU "${UNINSTALL_KEY}" "InstallLocation"
  ${If} $0 == $INSTDIR
    Delete "$DESKTOP\${APP}.lnk"
    Delete "$SMPROGRAMS\${APP}.lnk"
    DeleteRegKey HKCU "${UNINSTALL_KEY}"
  ${EndIf}
  ReadRegStr $0 HKCU "Software\Classes\gmfn\shell\open\command" ""
  ${If} $0 == '"$INSTDIR\GMFN-Launcher.exe" "%1"'
    DeleteRegKey HKCU "Software\Classes\gmfn"
  ${EndIf}
  Delete "$INSTDIR\gmfn-desktop.exe"
  Delete "$INSTDIR\WebView2Loader.dll"
  Delete "$INSTDIR\GMFN-Launcher.exe"
  Delete "$INSTDIR\update-win-x64.json"
  Delete "$INSTDIR\GMFN-Uninstall.exe"

  ; A restart after applying an update can leave a copy of the helper.
  FindFirst $0 $1 "$INSTDIR\.gmfn-update\apply-*"
  ${If} $1 != ""
    ${DoWhile} $1 != ""
      System::Call 'kernel32::GetFileAttributesW(w "$INSTDIR\.gmfn-update\$1") i .r2'
      IntOp $2 $2 & 0x410
      ${If} $2 = 0x10
        Delete "$INSTDIR\.gmfn-update\$1\GMFN-Launcher.exe"
        RMDir "$INSTDIR\.gmfn-update\$1"
      ${EndIf}
      FindNext $0 $1
    ${Loop}
    FindClose $0
  ${EndIf}
  !insertmacro CloseInstallLocks
  Delete "$INSTDIR\.gmfn-update\sessions.lock"
  Delete "$INSTDIR\.gmfn-update\update.lock"
  RMDir "$INSTDIR\.gmfn-update"
  RMDir "$INSTDIR"
SectionEnd
