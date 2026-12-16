Unicode true
RequestExecutionLevel user
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"

!ifndef BINDIR
    !define BINDIR "..\..\target\release"
!endif
!ifndef OUTFILE
    !define OUTFILE "ControlRoom-Setup.exe"
!endif

!define NAME "CaveCodex Hub"
!define MUI_ICON "..\..\crates\windows\assets\hub.ico"
!define MUI_UNICON "..\..\crates\windows\assets\hub.ico"
!define VERSION "2.0.0-alpha.10"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\CavemanControlRoom"
!define RUN "Software\Microsoft\Windows\CurrentVersion\Run"

Name "${NAME}"
OutFile "${OUTFILE}"
InstallDir "$LOCALAPPDATA\Programs\Caveman Control Room"
SetCompressor /SOLID lzma
ShowInstDetails show
ShowUninstDetails show
VIProductVersion "2.0.0.0"
VIAddVersionKey "ProductName" "${NAME}"
VIAddVersionKey "FileDescription" "${NAME} per-user setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Caveman contributors"

!define MUI_ABORTWARNING
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\ControlRoom.exe"
!define MUI_FINISHPAGE_RUN_NOTCHECKED
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "Korean"
!insertmacro MUI_LANGUAGE "English"

LangString Need64 ${LANG_KOREAN} "64비트 Windows가 필요합니다."
LangString Need64 ${LANG_ENGLISH} "64-bit Windows is required."
LangString Busy ${LANG_KOREAN} "작업을 마치고 CaveCodex Hub를 닫은 다음 다시 시도하세요."
LangString Busy ${LANG_ENGLISH} "Finish your work and close Control Room before retrying."
LangString StopError ${LANG_KOREAN} "브리지 정상 종료를 확인하지 못했습니다. 작업을 마친 뒤 다시 시도하세요."
LangString StopError ${LANG_ENGLISH} "Could not confirm Bridge shutdown. Finish any ongoing requests and retry."
LangString RestoreError ${LANG_KOREAN} "앱 설정 복원에 실패해 제거를 중단했습니다. 제어창에서 기존 설정 복원을 확인하세요."
LangString RestoreError ${LANG_ENGLISH} "Could not restore app settings. Uninstall stopped. Check Restore originals in Control Room."

Var ResumeBridge

Function .onInit
    ${IfNot} ${RunningX64}
        MessageBox MB_OK|MB_ICONSTOP "$(Need64)" /SD IDOK
        SetErrorLevel 1
        Abort
    ${EndIf}
    SetShellVarContext current
    SetRegView 64
    ; Keep upgrades in the same per-user location even for silent installations.
    StrCpy $INSTDIR "$LOCALAPPDATA\Programs\Caveman Control Room"
FunctionEnd

Function un.onInit
    SetShellVarContext current
    SetRegView 64
FunctionEnd

!macro StopApps
    CheckControl:
    FindWindow $0 "Caveman.ControlRoom.2"
    ${If} $0 != 0
        MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(Busy)" /SD IDCANCEL IDRETRY CheckControl
        SetErrorLevel 1
        Abort
    ${EndIf}

    StrCpy $ResumeBridge 0
    FindWindow $0 "Caveman.Bridge.2"
    ${If} $0 != 0
    ${AndIf} ${FileExists} "$INSTDIR\Bridge.exe"
        StrCpy $ResumeBridge 1
        ClearErrors
        ExecWait '"$INSTDIR\Bridge.exe" --stop' $1
        ${If} ${Errors}
        ${OrIf} $1 != 0
            MessageBox MB_OK|MB_ICONSTOP "$(StopError)" /SD IDOK
            SetErrorLevel 1
            Abort
        ${EndIf}
    ${EndIf}
!macroend

Section "Control Room"
    !insertmacro StopApps
    SetOutPath "$INSTDIR"
    File "${BINDIR}\Bridge.exe"
    File "${BINDIR}\ControlRoom.exe"
    File "${BINDIR}\caveman-client.exe"
    File "..\..\LICENSE"
    File "..\..\THIRD_PARTY.md"
    SetOutPath "$INSTDIR\licenses"
    File /r "..\..\licenses\*"
    SetOutPath "$INSTDIR\docs"
    File "..\..\docs\V2-WINDOWS.md"
    File "..\..\docs\V2-LINUX.md"
    File "..\..\docs\V2-TRANSPORT.md"
    File "..\..\docs\V2-DESIGN.md"
    File "..\..\docs\V2-MIGRATION.md"
    File "..\..\docs\V2-RELEASE.md"
    SetOutPath "$INSTDIR"
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    CreateDirectory "$SMPROGRAMS\${NAME}"
    CreateShortcut "$SMPROGRAMS\${NAME}\${NAME}.lnk" "$INSTDIR\ControlRoom.exe"
    CreateShortcut "$SMPROGRAMS\${NAME}\Windows Guide.lnk" "$SYSDIR\notepad.exe" '"$INSTDIR\docs\V2-WINDOWS.md"'
    CreateShortcut "$SMPROGRAMS\${NAME}\Uninstall.lnk" "$INSTDIR\Uninstall.exe"

    WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "${NAME}"
    WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${UNINSTALL}" "Publisher" "Caveman contributors"
    WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\ControlRoom.exe"
    WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
    WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
    ${If} $ResumeBridge == 1
        Exec '"$INSTDIR\Bridge.exe"'
    ${EndIf}
SectionEnd

Section "Uninstall"
    !insertmacro StopApps
    ; The Rust settings journal checks conflicts before restoring managed keys.
    ; Keep both the tools and the saved device profiles on any restore failure.
    nsExec::ExecToStack '"$INSTDIR\caveman-client.exe" restore'
    Pop $0
    Pop $1
    ${If} $0 != "0"
        ${If} $ResumeBridge == 1
            Exec '"$INSTDIR\Bridge.exe"'
        ${EndIf}
        MessageBox MB_OK|MB_ICONSTOP "$(RestoreError)" /SD IDOK
        SetErrorLevel 1
        Abort
    ${EndIf}

    ReadRegStr $0 HKCU "${RUN}" "Caveman Bridge"
    ${If} $0 == '"$INSTDIR\Bridge.exe"'
        DeleteRegValue HKCU "${RUN}" "Caveman Bridge"
    ${EndIf}
    DeleteRegKey HKCU "${UNINSTALL}"
    Delete "$SMPROGRAMS\${NAME}\${NAME}.lnk"
    Delete "$SMPROGRAMS\${NAME}\Windows Guide.lnk"
    Delete "$SMPROGRAMS\${NAME}\Uninstall.lnk"
    RMDir "$SMPROGRAMS\${NAME}"
    Delete "$INSTDIR\docs\V2-WINDOWS.md"
    Delete "$INSTDIR\docs\V2-LINUX.md"
    Delete "$INSTDIR\docs\V2-TRANSPORT.md"
    Delete "$INSTDIR\docs\V2-DESIGN.md"
    Delete "$INSTDIR\docs\V2-MIGRATION.md"
    Delete "$INSTDIR\docs\V2-RELEASE.md"
    RMDir "$INSTDIR\docs"
    ; Only the versioned, packaged license tree is owned by this release.
    RMDir /r "$INSTDIR\licenses\Caveman-bin-v5.1.0"
    RMDir /r "$INSTDIR\licenses\v2"
    RMDir "$INSTDIR\licenses"
    Delete "$INSTDIR\THIRD_PARTY.md"
    Delete "$INSTDIR\LICENSE"
    Delete "$INSTDIR\ControlRoom.exe"
    Delete "$INSTDIR\Bridge.exe"
    Delete "$INSTDIR\caveman-client.exe"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir "$INSTDIR"
SectionEnd
