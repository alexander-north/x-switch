; x-switch per-user installer (NSIS 3, Modern UI 2).
;
; Build from the repository root after `cargo build --release`:
;   makensis /INPUTCHARSET UTF8 /DVERSION=0.1.7 installer\x-switch.nsi
; Output: target\release\x-switch_<VERSION>_x64-setup.exe
;
; Switches: /S silent install, /NORUN do not start x-switch afterwards.

Unicode true

!ifndef VERSION
  !error "VERSION is not defined. Pass /DVERSION=x.y.z to makensis."
!endif

!define APP_NAME "x-switch"
!define APP_EXE "x-switch.exe"
!define PUBLISHER "x-switch contributors"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\x-switch"
!define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
; makensis changes into this script's directory before compiling, so paths are relative to it.
!define ROOT ".."

!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "WinMessages.nsh"

Name "${APP_NAME}"
OutFile "${ROOT}\target\release\x-switch_${VERSION}_x64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\x-switch"
RequestExecutionLevel user
SetCompressor /SOLID lzma
ManifestDPIAware true
ShowInstDetails show
ShowUninstDetails show

Var NoRun      ; 1 when /NORUN was given
Var IsUpgrade  ; 1 when the uninstall key already exists (upgrade or reinstall)

; ---------------------------------------------------------------------------
; Modern UI

!define MUI_ICON "${ROOT}\assets\x-switch.ico"
!define MUI_UNICON "${ROOT}\assets\x-switch.ico"
!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_NODESC

!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_PARAMETERS "--window"
!define MUI_FINISHPAGE_RUN_TEXT "Run x-switch"

!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!define MUI_PAGE_CUSTOMFUNCTION_SHOW FinishPageShow
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"

; ---------------------------------------------------------------------------
; Version information

VIProductVersion "${VERSION}.0"
VIAddVersionKey /LANG=${LANG_ENGLISH} "ProductName" "${APP_NAME}"
VIAddVersionKey /LANG=${LANG_ENGLISH} "FileDescription" "x-switch installer"
VIAddVersionKey /LANG=${LANG_ENGLISH} "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=${LANG_ENGLISH} "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=${LANG_ENGLISH} "LegalCopyright" "Copyright 2026 Alexander North and x-switch contributors"
VIAddVersionKey /LANG=${LANG_ENGLISH} "CompanyName" "${PUBLISHER}"

; ---------------------------------------------------------------------------
; Helpers

; Stop a running x-switch so its exe can be replaced. The app keeps no state
; that a forced kill could corrupt. taskkill returns before the process has
; fully exited and released its image file, so retry opening the exe for
; writing for up to 10 seconds (40 x 250 ms) before giving up.
Function StopRunningApp
  nsExec::Exec 'taskkill /F /IM ${APP_EXE}'
  Pop $0 ; exit code ignored: non-zero just means no copy was running

  ${IfNot} ${FileExists} "$INSTDIR\${APP_EXE}"
    Return
  ${EndIf}

  StrCpy $1 0
  ${Do}
    ClearErrors
    FileOpen $0 "$INSTDIR\${APP_EXE}" a
    ${IfNot} ${Errors}
      FileClose $0
      Return
    ${EndIf}
    IntOp $1 $1 + 1
    ${If} $1 >= 40
      ${ExitDo}
    ${EndIf}
    Sleep 250
  ${Loop}

  ; Still locked.
  ${If} ${Silent}
    SetErrorLevel 2
    Abort
  ${Else}
    MessageBox MB_OK|MB_ICONSTOP "x-switch is still running and could not be replaced.$\r$\n$\r$\nQuit x-switch from its tray menu, then run this installer again."
    Abort
  ${EndIf}
FunctionEnd

; ---------------------------------------------------------------------------
; Sections

Section "x-switch" SecMain
  SectionIn RO

  Call StopRunningApp

  SetOutPath "$INSTDIR"
  File "${ROOT}\target\release\${APP_EXE}"
  File "${ROOT}\LICENSE"
  File "${ROOT}\NOTICE"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  CreateShortcut "$SMPROGRAMS\x-switch.lnk" "$INSTDIR\${APP_EXE}" "--window"

  WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "${PUBLISHER}"
  WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE}"
  WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegStr HKCU "${UNINST_KEY}" "URLInfoAbout" "https://github.com/alexander-north/x-switch"
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1

  ; Size of the installed files in KB (top-level files only; there are no subfolders).
  ${GetSize} "$INSTDIR" "/S=0K /G=0" $0 $1 $2
  WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize" $0
SectionEnd

; The value must be exactly "<full exe path>" in double quotes: the app's own
; "Start at login" toggle (src/win.rs) compares against that string.
Section "Start at login" SecAutostart
  ; Upgrade rule: an existing Run value is the user's choice; never rewrite it
  ; on an upgrade, even if this box was ticked again on the components page.
  ClearErrors
  ReadRegStr $0 HKCU "${RUN_KEY}" "${APP_NAME}"
  ${If} $IsUpgrade == 1
  ${AndIfNot} ${Errors}
    DetailPrint "Keeping the existing start-at-login setting."
  ${Else}
    WriteRegStr HKCU "${RUN_KEY}" "${APP_NAME}" '"$INSTDIR\${APP_EXE}"'
  ${EndIf}
SectionEnd

; ---------------------------------------------------------------------------
; Callbacks

Function .onInit
  SetShellVarContext current
  StrCpy $NoRun 0
  StrCpy $IsUpgrade 0

  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/NORUN" $R1
  ${IfNot} ${Errors}
    StrCpy $NoRun 1
  ${EndIf}

  ; Upgrade rule: silent in-app updates reinstall over an existing install.
  ; Leave "Start at login" unselected then, so an upgrade never changes the
  ; user's existing start-at-login choice (made from the tray menu).
  ClearErrors
  ReadRegStr $R2 HKCU "${UNINST_KEY}" "DisplayName"
  ${IfNot} ${Errors}
    StrCpy $IsUpgrade 1
    SectionSetFlags ${SecAutostart} 0
  ${EndIf}
FunctionEnd

; Silent relaunch: silent mode is how in-app updates reinstall, and the app
; was stopped for the upgrade, so start it again unless /NORUN was given.
; Interactive installs start it from the finish-page checkbox instead.
Function .onInstSuccess
  ${If} ${Silent}
  ${AndIf} $NoRun != 1
    Exec '"$INSTDIR\${APP_EXE}"'
  ${EndIf}
FunctionEnd

; Honour /NORUN in interactive mode by unticking the finish-page Run box.
Function FinishPageShow
  ${If} $NoRun == 1
    SendMessage $mui.FinishPage.Run ${BM_SETCHECK} 0 0
  ${EndIf}
FunctionEnd

; ---------------------------------------------------------------------------
; Uninstaller
;
; NSIS runs the uninstaller from a copy in %TEMP% (unless started with _?=),
; so it can delete uninstall.exe and the install folder itself. $INSTDIR is
; the folder uninstall.exe was started from. The user's config
; (%APPDATA%\x-switch) and logs/updates (%LOCALAPPDATA%\x-switch, a different
; folder from the install dir) are deliberately left alone.

Function un.onInit
  SetShellVarContext current
FunctionEnd

Section "Uninstall"
  nsExec::Exec 'taskkill /F /IM ${APP_EXE}'
  Pop $0 ; ignored
  Sleep 500

  ; The exe stays locked until the killed process has fully exited.
  StrCpy $1 0
  ${Do}
    Delete "$INSTDIR\${APP_EXE}"
    ${IfNot} ${FileExists} "$INSTDIR\${APP_EXE}"
      ${ExitDo}
    ${EndIf}
    IntOp $1 $1 + 1
    ${If} $1 >= 40
      DetailPrint "Could not delete $INSTDIR\${APP_EXE}."
      SetErrorLevel 2
      ${ExitDo}
    ${EndIf}
    Sleep 250
  ${Loop}

  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\NOTICE"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"

  Delete "$SMPROGRAMS\x-switch.lnk"
  DeleteRegValue HKCU "${RUN_KEY}" "${APP_NAME}"
  DeleteRegKey HKCU "${UNINST_KEY}"
SectionEnd
