; SPDX-License-Identifier: GPL-3.0-or-later
; Built by package.sh, which passes VERSION, NUMBER, APP (folder with the program) and OUT,
; and for a signed one SIGN: the command that signs the uninstaller before it is packed.
Unicode true
!include "MUI2.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"

!define NAME "Mcaster1DAWCast"
!define TITLE "Mcaster1DAWCast"
!define SITE "https://mcaster1.com/mcaster1dawcast/"
!define DATA "$PROGRAMFILES64\Mcaster1\Mcaster1DAWCaster"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\${NAME}"

Name "${TITLE} ${VERSION}"
OutFile "${OUT}"
InstallDir "$PROGRAMFILES64\${NAME}"
InstallDirRegKey HKLM "Software\${NAME}" "Folder"
RequestExecutionLevel admin
SetCompressor /SOLID lzma
BrandingText "${TITLE} ${VERSION}"
!ifdef SIGN
    !uninstfinalize '${SIGN} "%1"' = 0
!endif

VIProductVersion "${NUMBER}.0"
VIAddVersionKey "ProductName" "${TITLE}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "${TITLE} installer"
VIAddVersionKey "CompanyName" "Mcaster1"
VIAddVersionKey "LegalCopyright" "Copyright 2027 David St. John. GPL-3.0-or-later."

!define MUI_ICON "icon.ico"
!define MUI_UNICON "icon.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\${NAME}.exe"
!define MUI_FINISHPAGE_LINK "Website and updates"
!define MUI_FINISHPAGE_LINK_LOCATION "${SITE}"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_LICENSE "${APP}\LICENSE.txt"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function un.onInit
    SetRegView 64
FunctionEnd

Section "${TITLE}" PROGRAM
    SectionIn RO
    SetShellVarContext all
    SetOutPath "$INSTDIR"
    File /r "${APP}\*.*"
    ; Our effects, where other programs look for them.
    SetOutPath "$COMMONFILES64\VST3\Mcaster1 MC1 Effects.vst3"
    File /r "plugins\Mcaster1 MC1 Effects.vst3\*.*"
    SetOutPath "$INSTDIR"
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    CreateShortcut "$SMPROGRAMS\${TITLE}.lnk" "$INSTDIR\${NAME}.exe"
    ; On the desktop once: whoever deletes it doesn't get it back with the next version.
    ReadRegStr $0 HKLM "Software\${NAME}" "DesktopShortcut"
    ${If} $0 == ""
        CreateShortcut "$DESKTOP\${TITLE}.lnk" "$INSTDIR\${NAME}.exe"
        WriteRegStr HKLM "Software\${NAME}" "DesktopShortcut" "made"
    ${EndIf}

    ; Recordings, projects and settings. Users may write here, and only here, so the program never has to ask for more rights.
    ; It holds no programs. S-1-5-32-545 are the users of this computer, in every language.
    CreateDirectory "${DATA}"
    nsExec::ExecToLog '"$SYSDIR\icacls.exe" "${DATA}" /grant "*S-1-5-32-545:(OI)(CI)M"'
    Pop $0
    ${If} $0 != 0
        DetailPrint "${DATA} can't be opened for all users. The program will use the folder of each user."
    ${EndIf}

    WriteRegStr HKLM "Software\${NAME}" "Folder" "$INSTDIR"
    WriteRegStr HKLM "${UNINSTALL}" "DisplayName" "${TITLE}"
    WriteRegStr HKLM "${UNINSTALL}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKLM "${UNINSTALL}" "DisplayIcon" "$INSTDIR\${NAME}.exe"
    WriteRegStr HKLM "${UNINSTALL}" "Publisher" "Mcaster1"
    WriteRegStr HKLM "${UNINSTALL}" "URLInfoAbout" "${SITE}"
    WriteRegStr HKLM "${UNINSTALL}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegStr HKLM "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
    WriteRegDWORD HKLM "${UNINSTALL}" "NoModify" 1
    WriteRegDWORD HKLM "${UNINSTALL}" "NoRepair" 1
    ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
    WriteRegDWORD HKLM "${UNINSTALL}" "EstimatedSize" $0
SectionEnd

Function .onInit
    ${IfNot} ${RunningX64}
        MessageBox MB_ICONSTOP "${NAME} needs 64-bit Windows." /SD IDOK
        Abort
    ${EndIf}
    SetRegView 64
FunctionEnd

Section "Uninstall"
    SetShellVarContext all
    Delete "$SMPROGRAMS\${TITLE}.lnk"
    Delete "$DESKTOP\${TITLE}.lnk"
    ; By name: the folder may be one the user chose and keeps other things in.
    Delete "$INSTDIR\${NAME}.exe"
    Delete "$INSTDIR\fdk-aac.dll"
    Delete "$INSTDIR\licenses\*.md"
    Delete "$INSTDIR\licenses\*.txt"
    RMDir "$INSTDIR\licenses"
    Delete "$INSTDIR\LICENSE.txt"
    RMDir /r "$COMMONFILES64\VST3\Mcaster1 MC1 Effects.vst3"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir "$INSTDIR"
    DeleteRegKey HKLM "${UNINSTALL}"
    DeleteRegKey HKLM "Software\${NAME}"
    ; Settings, projects and recordings stay in ${DATA}.
SectionEnd
