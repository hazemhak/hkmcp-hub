; Installs HKCUA for the signed-in person, without administrator rights.
;   makensis -DVERSION=0.11.0 -DPROGRAM=HKCUA.exe -DOUT=HKCUA-Setup-x64.exe hkcua.nsi
Unicode true
!include MUI2.nsh
!include x64.nsh
!include WinVer.nsh
Name "HK Computer Use Agent"
OutFile "${OUT}"
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Programs\HKCUA"
SetCompressor /SOLID lzma
ManifestDPIAware true
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\HKCUA"
!define MUI_ICON "../assets/hkcua.ico"
!define MUI_UNICON "../assets/hkcua.ico"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "HK Computer Use Agent"
VIAddVersionKey "FileDescription" "Setup of HK Computer Use Agent"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "MIT license"

!define MUI_FINISHPAGE_RUN "$INSTDIR\HKCUA.exe"
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Arabic"
LangString Program ${LANG_ENGLISH} "The agent"
LangString Program ${LANG_ARABIC} "البرنامج"
LangString Auto ${LANG_ENGLISH} "Start with Windows"
LangString Auto ${LANG_ARABIC} "التشغيل مع ويندوز"
LangString OldWindows ${LANG_ENGLISH} "This program needs 64-bit Windows 11, or Windows 10 version 2004 or newer."
LangString OldWindows ${LANG_ARABIC} "يحتاج هذا البرنامج إلى ويندوز 11 أو ويندوز 10 الإصدار 2004 أو أحدث، بمعمارية 64 بت."
LangString Keep ${LANG_ENGLISH} "Also delete the settings, the pairing with the hub and the agent's browser profile?"
LangString Keep ${LANG_ARABIC} "هل تريد أيضًا حذف الإعدادات والربط بالخادم وملف المتصفح الخاص بالبرنامج؟"

; Deletes a file. An antivirus or Windows may hold it for a moment.
!macro Remove FILE
  StrCpy $0 0
  ${Do}
    Delete "${FILE}"
    ${IfNot} ${FileExists} "${FILE}"
      ${ExitDo}
    ${EndIf}
    Sleep 250
    IntOp $0 $0 + 1
  ${LoopUntil} $0 >= 40
!macroend

Function .onInit
  ; Windows 10 version 2004. Older ones cannot leave the agent's frame out of pictures of the screen.
  ${IfNot} ${RunningX64}
  ${AndIfNot} ${IsNativeARM64}
    MessageBox MB_ICONSTOP "$(OldWindows)" /SD IDOK
    Abort
  ${EndIf}
  ${IfNot} ${AtLeastBuild} 19041
    MessageBox MB_ICONSTOP "$(OldWindows)" /SD IDOK
    Abort
  ${EndIf}
FunctionEnd

Section "$(Program)" Main
  SectionIn RO
  SetOutPath "$INSTDIR"
  ; An older version ends first. Settings are in another folder and stay.
  ${If} ${FileExists} "$INSTDIR\HKCUA.exe"
    ExecWait '"$INSTDIR\HKCUA.exe" --quit'
    !insertmacro Remove "$INSTDIR\HKCUA.exe"
  ${EndIf}
  File /oname=HKCUA.exe "${PROGRAM}"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\HK Computer Use Agent.lnk" "$INSTDIR\HKCUA.exe"
  WriteRegStr HKCU "${KEY}" "DisplayName" "HK Computer Use Agent"
  WriteRegStr HKCU "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${KEY}" "Publisher" "HKMCP Hub"
  WriteRegStr HKCU "${KEY}" "DisplayIcon" "$INSTDIR\HKCUA.exe"
  WriteRegStr HKCU "${KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${KEY}" "NoRepair" 1
SectionEnd

Section "$(Auto)" Auto
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "HKCUA" '"$INSTDIR\HKCUA.exe" --tray'
SectionEnd

Section Uninstall
  ; Does nothing when neither remote unlock nor signing in from the hub was set up. Otherwise it deletes the stored
  ; passwords and the service, and Windows asks for
  ; consent. When the person says no, the add-on deletes it itself at the next lock, because the program is gone.
  ExecWait '"$INSTDIR\HKCUA.exe" --remove-all'
  ExecWait '"$INSTDIR\HKCUA.exe" --quit'
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "HKCUA"
  DeleteRegKey HKCU "${KEY}"
  !insertmacro Remove "$SMPROGRAMS\HK Computer Use Agent.lnk"
  !insertmacro Remove "$INSTDIR\HKCUA.exe"
  Delete "$INSTDIR\HKCUA.old"
  Delete "$INSTDIR\HKCUA.new"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  ; Without questions the settings stay.
  MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "$(Keep)" /SD IDNO IDNO +2
    RMDir /r "$LOCALAPPDATA\HKCUA"
SectionEnd
