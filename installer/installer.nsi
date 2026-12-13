Unicode true

!define APPNAME "VRCResolver for OBS"
!define PLUGIN_DIR "vrcresolver-obs"
!define DLLNAME "vrcresolver-obs.dll"
!define OBS_EXE "obs64.exe"
!define UNINSTALLER "Uninstall.exe"
!define ARPKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\VRCResolverOBS"

Name "${APPNAME}"
OutFile "${OUTFILE}"
InstallDir ""
RequestExecutionLevel admin
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"

!define MUI_ICON "icon.ico"
!define MUI_UNICON "icon.ico"
!define MUI_DIRECTORYPAGE_TEXT_TOP "Setup will install ${APPNAME} into the OBS Studio plugins folder. Keep the default path unless you use a portable OBS install."
!define MUI_FINISHPAGE_TEXT "${APPNAME} has been installed.$\r$\n$\r$\nRestart OBS Studio and open Tools -> VRCResolver Live... to start streaming."

!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

VIProductVersion "${VIVERSION}"
VIAddVersionKey "ProductName" "${APPNAME}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "${APPNAME} Setup"
VIAddVersionKey "LegalCopyright" "WhyKnot - GPL-3.0-or-later"

!macro GuardRunning
	${Do}
		nsExec::ExecToStack 'cmd /c tasklist /NH /FI "IMAGENAME eq ${OBS_EXE}" | find /I "${OBS_EXE}"'
		Pop $0
		Pop $1
		${If} $0 <> 0
			${Break}
		${EndIf}
		${If} ${Silent}
			SetErrorLevel 5
			Quit
		${EndIf}
		MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "OBS Studio is running. Close OBS Studio, then try again." IDRETRY +2
		Quit
	${Loop}
!macroend

Function .onInit
	SetRegView 64
	SetShellVarContext all
	${If} $INSTDIR == ""
		ReadRegStr $0 HKLM "${ARPKEY}" "InstallLocation"
		${If} $0 != ""
			StrCpy $INSTDIR $0
		${Else}
			StrCpy $INSTDIR "$APPDATA\obs-studio\plugins\${PLUGIN_DIR}"
		${EndIf}
	${EndIf}
	!insertmacro GuardRunning
FunctionEnd

Function un.onInit
	SetRegView 64
	SetShellVarContext all
	!insertmacro GuardRunning
FunctionEnd

Section "Install"
	SetRegView 64
	SetShellVarContext all

	ReadRegStr $0 HKLM "${ARPKEY}" "InstallLocation"
	${If} $0 != ""
	${AndIf} $0 != $INSTDIR
	${AndIf} ${FileExists} "$0\${UNINSTALLER}"
		DetailPrint "Removing the previous version from $0"
		ExecWait '"$0\${UNINSTALLER}" /S _?=$0' $1
		${If} $1 != 0
			DetailPrint "The previous uninstaller returned $1"
		${EndIf}
		Delete "$0\${UNINSTALLER}"
		RMDir "$0"
	${EndIf}

	SetOutPath "$INSTDIR\bin\64bit"
	Delete "$INSTDIR\bin\64bit\${DLLNAME}.old*"
	File "${PAYLOAD}\bin\64bit\${DLLNAME}"
	SetOutPath "$INSTDIR"
	File "${PAYLOAD}\LICENSE"
	File "${PAYLOAD}\README.md"
	WriteUninstaller "$INSTDIR\${UNINSTALLER}"

	WriteRegStr HKLM "${ARPKEY}" "DisplayName" "${APPNAME}"
	WriteRegStr HKLM "${ARPKEY}" "DisplayVersion" "${VERSION}"
	WriteRegStr HKLM "${ARPKEY}" "DisplayIcon" "$INSTDIR\${UNINSTALLER}"
	WriteRegStr HKLM "${ARPKEY}" "Publisher" "RealWhyKnot"
	WriteRegStr HKLM "${ARPKEY}" "InstallLocation" "$INSTDIR"
	WriteRegStr HKLM "${ARPKEY}" "UninstallString" '"$INSTDIR\${UNINSTALLER}"'
	WriteRegStr HKLM "${ARPKEY}" "QuietUninstallString" '"$INSTDIR\${UNINSTALLER}" /S'
	WriteRegStr HKLM "${ARPKEY}" "URLInfoAbout" "https://github.com/RealWhyKnot/VRCResolver-OBS"
	WriteRegDWORD HKLM "${ARPKEY}" "NoModify" 1
	WriteRegDWORD HKLM "${ARPKEY}" "NoRepair" 1
	${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
	WriteRegDWORD HKLM "${ARPKEY}" "EstimatedSize" $0
SectionEnd

Section "Uninstall"
	SetRegView 64
	SetShellVarContext all

	DeleteRegKey HKLM "${ARPKEY}"
	Delete "$INSTDIR\bin\64bit\${DLLNAME}"
	Delete "$INSTDIR\bin\64bit\${DLLNAME}.old*"
	RMDir "$INSTDIR\bin\64bit"
	RMDir "$INSTDIR\bin"
	Delete "$INSTDIR\README.md"
	Delete "$INSTDIR\LICENSE"
	Delete "$INSTDIR\${UNINSTALLER}"
	RMDir "$INSTDIR"
SectionEnd
