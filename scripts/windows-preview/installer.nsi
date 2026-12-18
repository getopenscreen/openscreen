; OpenScreen V3 Native Windows NSIS Installer
; Parity with v2.5.0 electron-builder NSIS:
; - Supports interactive wizard (per-user vs all-users + directory choice) AND
;   silent self-updater mode (`/S /CURRENTUSER` or `/S /ALLUSERS --updated --force-run`).
; - Writes the canonical v2.5.0 registry key (`Software\5b412b41-8d8b-5faf-b557-de4fe681e5fc`)
;   in 64-bit HKCU or HKLM so side-by-side per-user & per-machine updates stay isolated.
; - Preserves user projects/recordings in %APPDATA%\OpenScreen across install & uninstall.

Unicode true
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"

!ifndef APP_VERSION
  !define APP_VERSION "3.0.0-rc.1"
!endif
!ifndef STAGE_DIR
  !error "STAGE_DIR must be defined via /DSTAGE_DIR=..."
!endif
!ifndef OUT_FILE
  !error "OUT_FILE must be defined via /DOUT_FILE=..."
!endif
!ifndef ICON_FILE
  !define ICON_FILE "..\..\icons\icons\win\icon.ico"
!endif

!define APP_NAME "OpenScreen"
!define APP_PUBLISHER "OpenScreen contributors"
!define APP_EXE "openscreen-win.exe"
!define APP_INSTALL_KEY "Software\5b412b41-8d8b-5faf-b557-de4fe681e5fc"
!define APP_UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\5b412b41-8d8b-5faf-b557-de4fe681e5fc"

Name "${APP_NAME} ${APP_VERSION}"
OutFile "${OUT_FILE}"
RequestExecutionLevel user
SetCompressor /SOLID lzma
ShowInstDetails show
ShowUnInstDetails show

!define MUI_ICON "${ICON_FILE}"
!define MUI_UNICON "${ICON_FILE}"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "Launch ${APP_NAME}"

Var InstallAllUsers
Var ForceRunAfter
Var IsSilentUpdate

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "French"

Function .onInit
  SetRegView 64
  StrCpy $InstallAllUsers "0"
  StrCpy $ForceRunAfter "0"
  StrCpy $IsSilentUpdate "0"

  ${GetParameters} $R0

  ClearErrors
  ${GetOptions} $R0 "/allusers" $R1
  ${IfNot} ${Errors}
    StrCpy $InstallAllUsers "1"
  ${EndIf}

  ClearErrors
  ${GetOptions} $R0 "/currentuser" $R1
  ${IfNot} ${Errors}
    StrCpy $InstallAllUsers "0"
  ${EndIf}

  ClearErrors
  ${GetOptions} $R0 "--force-run" $R1
  ${IfNot} ${Errors}
    StrCpy $ForceRunAfter "1"
  ${EndIf}

  ClearErrors
  ${GetOptions} $R0 "--updated" $R1
  ${IfNot} ${Errors}
    StrCpy $IsSilentUpdate "1"
  ${EndIf}

  ; Default destination per scope (unless explicitly overridden via /D=...),
  ; honoring any previously recorded InstallLocation.
  ${If} $InstallAllUsers == "1"
    SetShellVarContext all
    ${If} $INSTDIR == ""
      ReadRegStr $R2 HKLM "${APP_INSTALL_KEY}" "InstallLocation"
      ${If} $R2 != ""
        StrCpy $INSTDIR $R2
      ${Else}
        StrCpy $INSTDIR "$PROGRAMFILES64\${APP_NAME}"
      ${EndIf}
    ${EndIf}
  ${Else}
    SetShellVarContext current
    ${If} $INSTDIR == ""
      ReadRegStr $R2 HKCU "${APP_INSTALL_KEY}" "InstallLocation"
      ${If} $R2 != ""
        StrCpy $INSTDIR $R2
      ${Else}
        StrCpy $INSTDIR "$LOCALAPPDATA\Programs\${APP_NAME}"
      ${EndIf}
    ${EndIf}
  ${EndIf}
FunctionEnd

Function WaitForProcessExit
  ; Wait up to ~15s for the launching OpenScreen instance to close cleanly during self-update.
  StrCpy $R9 0
  ${DoWhile} $R9 < 30
    ClearErrors
    FileOpen $R8 "$INSTDIR\${APP_EXE}" a
    ${IfNot} ${Errors}
      FileClose $R8
      ${ExitDo}
    ${EndIf}
    ${IfNot} ${FileExists} "$INSTDIR\${APP_EXE}"
      ${ExitDo}
    ${EndIf}
    Sleep 500
    IntOp $R9 $R9 + 1
  ${Loop}
FunctionEnd

Section "Install"
  SetRegView 64
  ${If} $InstallAllUsers == "1"
    SetShellVarContext all
  ${Else}
    SetShellVarContext current
  ${EndIf}

  ; Give the exiting app time to release openscreen-win.exe during silent self-updates.
  Call WaitForProcessExit

  SetOutPath "$INSTDIR"
  File /r "${STAGE_DIR}\*.*"

  WriteUninstaller "$INSTDIR\Uninstall ${APP_NAME}.exe"

  ; Start Menu shortcut
  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk" "$INSTDIR\Uninstall ${APP_NAME}.exe"

  ; Record install location & version in the canonical v2.5.0 registry hive.
  ${If} $InstallAllUsers == "1"
    WriteRegStr HKLM "${APP_INSTALL_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKLM "${APP_INSTALL_KEY}" "DisplayVersion" "${APP_VERSION}"
    WriteRegStr HKLM "${APP_UNINST_KEY}" "DisplayName" "${APP_NAME}"
    WriteRegStr HKLM "${APP_UNINST_KEY}" "DisplayVersion" "${APP_VERSION}"
    WriteRegStr HKLM "${APP_UNINST_KEY}" "Publisher" "${APP_PUBLISHER}"
    WriteRegStr HKLM "${APP_UNINST_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKLM "${APP_UNINST_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE},0"
    WriteRegStr HKLM "${APP_UNINST_KEY}" "UninstallString" '"$INSTDIR\Uninstall ${APP_NAME}.exe"'
    WriteRegDWORD HKLM "${APP_UNINST_KEY}" "NoModify" 1
    WriteRegDWORD HKLM "${APP_UNINST_KEY}" "NoRepair" 1
  ${Else}
    WriteRegStr HKCU "${APP_INSTALL_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${APP_INSTALL_KEY}" "DisplayVersion" "${APP_VERSION}"
    WriteRegStr HKCU "${APP_UNINST_KEY}" "DisplayName" "${APP_NAME}"
    WriteRegStr HKCU "${APP_UNINST_KEY}" "DisplayVersion" "${APP_VERSION}"
    WriteRegStr HKCU "${APP_UNINST_KEY}" "Publisher" "${APP_PUBLISHER}"
    WriteRegStr HKCU "${APP_UNINST_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${APP_UNINST_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE},0"
    WriteRegStr HKCU "${APP_UNINST_KEY}" "UninstallString" '"$INSTDIR\Uninstall ${APP_NAME}.exe"'
    WriteRegDWORD HKCU "${APP_UNINST_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${APP_UNINST_KEY}" "NoRepair" 1
  ${EndIf}

  ; Relaunch OpenScreen after silent self-update.
  ${If} $ForceRunAfter == "1"
    ${If} $InstallAllUsers == "1"
      ; Launch through Explorer so the relaunched app runs at normal user integrity.
      Exec '"$WINDIR\explorer.exe" "$INSTDIR\${APP_EXE}"'
    ${Else}
      Exec '"$INSTDIR\${APP_EXE}"'
    ${EndIf}
  ${EndIf}
SectionEnd

Section "Uninstall"
  SetRegView 64
  ; Detect whether this uninstaller belongs to HKLM or HKCU.
  ReadRegStr $R0 HKLM "${APP_INSTALL_KEY}" "InstallLocation"
  ${If} $R0 == $INSTDIR
    SetShellVarContext all
    DeleteRegKey HKLM "${APP_INSTALL_KEY}"
    DeleteRegKey HKLM "${APP_UNINST_KEY}"
  ${Else}
    SetShellVarContext current
    DeleteRegKey HKCU "${APP_INSTALL_KEY}"
    DeleteRegKey HKCU "${APP_UNINST_KEY}"
  ${EndIf}

  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk"
  RMDir "$SMPROGRAMS\${APP_NAME}"

  ; Remove installed binaries & assets only — NEVER delete %APPDATA%\OpenScreen user data.
  RMDir /r "$INSTDIR"
SectionEnd
