; Build: makensis -DVERSION=0.2.0 -DEXE=path\to\omen-control.exe -DOUT=setup.exe omen-control.nsi
Unicode true
SetCompressor /SOLID lzma
RequestExecutionLevel admin
ManifestDPIAware true

!include MUI2.nsh
!include FileFunc.nsh
!include LogicLib.nsh
!include Sections.nsh
!include WinVer.nsh
!include x64.nsh

!define APP "Omen Control"
!define UNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall\OmenControl"

Name "${APP}"
OutFile "${OUT}"
; Fixed on purpose: the sign-in task runs this file as administrator, so it has
; to stay in a folder that only administrators can write to.
InstallDir "$PROGRAMFILES64\Omen Control"
BrandingText "${APP} ${VERSION}"

VIProductVersion "${VERSION}.0"
VIAddVersionKey ProductName "${APP}"
VIAddVersionKey FileDescription "${APP} setup"
VIAddVersionKey FileVersion "${VERSION}"
VIAddVersionKey ProductVersion "${VERSION}"
VIAddVersionKey LegalCopyright "MIT License"

!define MUI_ICON "..\assets\icon.ico"
!define MUI_UNICON "..\assets\icon.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "side.bmp"
!define MUI_UNWELCOMEFINISHPAGE_BITMAP "side.bmp"
!define MUI_COMPONENTSPAGE_NODESC
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TEXT "Fan control for HP OMEN and Victus laptops.$\r$\n$\r$\nQuit OMEN Gaming Hub before using a profile other than Auto, because it sets the same fans.$\r$\n$\r$\nClick Next to continue."
!define MUI_FINISHPAGE_RUN "$INSTDIR\omen-control.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Open Omen Control"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "..\LICENSE"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Var Update

; Asks a running copy to hand the fans back and exit.
!macro CloseApp EXEPATH
  ${Do}
    ExecWait '"${EXEPATH}" --quit' $0
    ${If} $0 == 0
      ${ExitDo}
    ${EndIf}
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Omen Control is still running.$\r$\n$\r$\nRight-click its icon next to the clock, choose Quit, then click Retry." /SD IDCANCEL IDRETRY +3
    SetErrorLevel 2
    Quit
  ${Loop}
!macroend

Section "${APP}" SecMain
  SectionIn RO
  InitPluginsDir
  File "/oname=$PLUGINSDIR\new.exe" "${EXE}"
  !insertmacro CloseApp "$PLUGINSDIR\new.exe"

  SetOutPath "$INSTDIR"
  SetOverwrite on
  ; The file can stay locked for a moment after the process is gone.
  StrCpy $1 0
  ${Do}
    ClearErrors
    Delete "$INSTDIR\omen-control.exe"
    ${IfNot} ${FileExists} "$INSTDIR\omen-control.exe"
      ${ExitDo}
    ${EndIf}
    IntOp $1 $1 + 1
    Sleep 300
  ${LoopUntil} $1 > 20
  File "/oname=omen-control.exe" "${EXE}"
  File "..\LICENSE"
  WriteUninstaller "$INSTDIR\uninstall.exe"

  SetShellVarContext all
  CreateShortcut "$SMPROGRAMS\Omen Control.lnk" "$INSTDIR\omen-control.exe"

  SetRegView 64
  WriteRegStr HKLM "${UNINST}" DisplayName "${APP}"
  WriteRegStr HKLM "${UNINST}" DisplayVersion "${VERSION}"
  WriteRegStr HKLM "${UNINST}" DisplayIcon "$INSTDIR\omen-control.exe"
  WriteRegStr HKLM "${UNINST}" Publisher "krmv"
  WriteRegStr HKLM "${UNINST}" InstallLocation "$INSTDIR"
  WriteRegStr HKLM "${UNINST}" UninstallString '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKLM "${UNINST}" QuietUninstallString '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKLM "${UNINST}" NoModify 1
  WriteRegDWORD HKLM "${UNINST}" NoRepair 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKLM "${UNINST}" EstimatedSize "$0"
SectionEnd

Section "Start when I sign in" SecAutostart
  ExecWait '"$INSTDIR\omen-control.exe" --enable-autostart' $0
  ${If} $0 != 0
    DetailPrint "Start at sign-in could not be set. You can turn it on in Settings."
  ${EndIf}
SectionEnd

Section /o "Desktop shortcut" SecDesktop
  SetShellVarContext all
  CreateShortcut "$DESKTOP\Omen Control.lnk" "$INSTDIR\omen-control.exe"
SectionEnd

Function .onInit
  ${IfNot} ${RunningX64}
  ${OrIfNot} ${AtLeastWin10}
    MessageBox MB_ICONSTOP "Omen Control needs 64-bit Windows 10 or later." /SD IDOK
    Abort
  ${EndIf}
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/UPDATE" $1
  ${IfNot} ${Errors}
    ; Keep whatever the user chose before.
    StrCpy $Update 1
    !insertmacro UnselectSection ${SecAutostart}
    !insertmacro UnselectSection ${SecDesktop}
  ${EndIf}
FunctionEnd

Function .onInstSuccess
  ${If} $Update == 1
    Exec '"$INSTDIR\omen-control.exe"'
  ${EndIf}
FunctionEnd

Section Uninstall
  !insertmacro CloseApp "$INSTDIR\omen-control.exe"
  ExecWait '"$INSTDIR\omen-control.exe" --disable-autostart'
  Sleep 300
  Delete "$INSTDIR\omen-control.exe"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\update\omen-control-setup.exe"
  RMDir "$INSTDIR\update"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  SetShellVarContext all
  Delete "$SMPROGRAMS\Omen Control.lnk"
  Delete "$DESKTOP\Omen Control.lnk"
  SetRegView 64
  DeleteRegKey HKLM "${UNINST}"
  SetShellVarContext current
  MessageBox MB_YESNO|MB_ICONQUESTION "Delete your fan profiles and settings too?" /SD IDNO IDNO keep
    Delete "$APPDATA\OmenControl\settings.json"
    RMDir "$APPDATA\OmenControl"
  keep:
SectionEnd
