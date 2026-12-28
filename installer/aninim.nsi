; Installer for AniNim, made with NSIS 3 (https://nsis.sourceforge.io).
;
; Build AniNim first, then, from the project folder:
;     makensis installer/aninim.nsi
; The result is dist/AniNim-<version>-setup.exe. Another executable can be packed with
; /DEXE=<path>. The version comes from the executable itself.
;
; Everything is for the current user only: no administrator rights. The registry entries for
; scenes are the ones app/src/assoc.rs writes; keep the two alike.

Unicode true
SetCompressor /SOLID lzma
ManifestDPIAware true
RequestExecutionLevel user

!ifndef EXE
  !define EXE "..\app\target\release\AniNim.exe"
!endif
!getdllversion "${EXE}" V_
!define VERSION "${V_1}.${V_2}.${V_3}"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\AniNim"
!define CLASSES "Software\Classes"

!include MUI2.nsh
!include LogicLib.nsh
!include x64.nsh
!include WinVer.nsh
!include FileFunc.nsh

Name "AniNim"
Caption "AniNim ${VERSION}"
BrandingText "AniNim ${VERSION}"
!system 'mkdir "..\dist"' ; fails harmlessly when it exists
OutFile "..\dist\AniNim-${VERSION}-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\AniNim"
InstallDirRegKey HKCU "${UNINSTALL}" "InstallLocation"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "AniNim"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "AniNim Setup"
VIAddVersionKey "LegalCopyright" "GNU GPL, version 3 or later"

!define MUI_ICON "aninim.ico"
!define MUI_UNICON "aninim.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "side.bmp"
!define MUI_ABORTWARNING

!define MUI_PAGE_CUSTOMFUNCTION_LEAVE CheckFolder
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\AniNim.exe"
!define MUI_FINISHPAGE_SHOWREADME ""
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!define MUI_FINISHPAGE_SHOWREADME_TEXT "$(DesktopShortcut)"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION AddDesktopShortcut
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

; The first language is used when Windows speaks neither.
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "French"

LangString DesktopShortcut ${LANG_ENGLISH} "Add a shortcut to the desktop"
LangString DesktopShortcut ${LANG_FRENCH} "Ajouter un raccourci sur le bureau"
LangString Running ${LANG_ENGLISH} "AniNim is open. Save your scene, close AniNim, then retry."
LangString Running ${LANG_FRENCH} "AniNim est ouvert. Enregistre ta scène, ferme AniNim, puis réessaie."
LangString NotEmpty ${LANG_ENGLISH} "This folder already holds other files. Choose an empty or a new folder."
LangString NotEmpty ${LANG_FRENCH} "Ce dossier contient déjà d'autres fichiers. Choisis un dossier vide ou nouveau."
LangString TooOld ${LANG_ENGLISH} "AniNim needs a 64-bit Windows 10 or later."
LangString TooOld ${LANG_FRENCH} "AniNim a besoin de Windows 10 64 bits ou plus récent."
LangString Settings ${LANG_ENGLISH} "Also delete your settings, brushes, add-ons and recovery copies?$\r$\n$\r$\nChoose No to find them again if you reinstall AniNim. Your scenes are never deleted."
LangString Settings ${LANG_FRENCH} "Supprimer aussi tes réglages, pinceaux, addons et copies de récupération ?$\r$\n$\r$\nRéponds Non pour les retrouver si tu réinstalles AniNim. Tes scènes ne sont jamais supprimées."

; Windows refuses writing to a program that is running.
!macro WaitClosed
  ${Do}
    ${IfNot} ${FileExists} "$INSTDIR\AniNim.exe"
      ${Break}
    ${EndIf}
    ClearErrors
    FileOpen $0 "$INSTDIR\AniNim.exe" a
    ${IfNot} ${Errors}
      FileClose $0
      ${Break}
    ${EndIf}
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(Running)" /SD IDCANCEL IDRETRY +3
    SetErrorLevel 1
    Quit
  ${Loop}
!macroend

; Explorer redraws file icons.
!macro IconsChanged
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
!macroend

Function .onInit
  ${IfNot} ${AtLeastWin10}
  ${OrIfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "$(TooOld)" /SD IDOK
    SetErrorLevel 1
    Quit
  ${EndIf}
FunctionEnd

; Leaves 1 in $1 when the folder holds files that are not an installed AniNim: uninstalling must
; never remove what was there before. The usual folder is always AniNim's: an add-on may be left in it.
Function Foreign
  StrCpy $1 0
  ${IfNot} ${FileExists} "$INSTDIR\Uninstall.exe"
  ${AndIf} $INSTDIR != "$LOCALAPPDATA\Programs\AniNim"
    ${DirState} "$INSTDIR" $0
    ${If} $0 = 1
      StrCpy $1 1
    ${EndIf}
  ${EndIf}
FunctionEnd

Function CheckFolder
  Call Foreign
  ${If} $1 = 1
    MessageBox MB_OK|MB_ICONEXCLAMATION "$(NotEmpty)"
    Abort
  ${EndIf}
FunctionEnd

Function AddDesktopShortcut
  SetOutPath "$INSTDIR"
  CreateShortcut "$DESKTOP\AniNim.lnk" "$INSTDIR\AniNim.exe"
FunctionEnd

Section
  ; A silent installation (/S) does not go through the folder page.
  Call Foreign
  ${If} $1 = 1
    SetErrorLevel 1
    Quit
  ${EndIf}
  !insertmacro WaitClosed

  SetOutPath "$INSTDIR"
  File "/oname=AniNim.exe" "${EXE}"
  File "/oname=LICENSE.txt" "..\LICENSE"
  File "..\DOCUMENTATION.html"
  SetOutPath "$INSTDIR\licenses"
  File "..\app\assets\licenses\*.txt"
  SetOutPath "$INSTDIR\doc-images"
  File "..\doc-images\*.png"
  SetOutPath "$INSTDIR\addons"
  File "..\addons\guide.html"
  SetOutPath "$INSTDIR\addons\pie-menu"
  File "..\addons\pie-menu\addon.py"
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\AniNim.lnk" "$INSTDIR\AniNim.exe"

  WriteRegStr HKCU "${CLASSES}\.anm" "" "AniNim.Scene"
  WriteRegStr HKCU "${CLASSES}\.t2rs" "" "AniNim.Scene"
  WriteRegStr HKCU "${CLASSES}\AniNim.Scene" "" "AniNim scene"
  WriteRegStr HKCU "${CLASSES}\AniNim.Scene\DefaultIcon" "" '"$INSTDIR\AniNim.exe",-2'
  WriteRegStr HKCU "${CLASSES}\AniNim.Scene\shell\open\command" "" '"$INSTDIR\AniNim.exe" "%1"'
  !insertmacro IconsChanged

  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "AniNim"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\AniNim.exe"
  WriteRegStr HKCU "${UNINSTALL}" "Publisher" "AniNim"
  WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" $0
SectionEnd

Section "Uninstall"
  !insertmacro WaitClosed

  ; Only what was installed: an add-on dropped in this folder stays.
  Delete "$INSTDIR\AniNim.exe"
  Delete "$INSTDIR\LICENSE.txt"
  Delete "$INSTDIR\DOCUMENTATION.html"
  Delete "$INSTDIR\licenses\*.txt"
  RMDir "$INSTDIR\licenses"
  Delete "$INSTDIR\doc-images\*.png"
  RMDir "$INSTDIR\doc-images"
  Delete "$INSTDIR\addons\guide.html"
  Delete "$INSTDIR\addons\pie-menu\addon.py"
  RMDir "$INSTDIR\addons\pie-menu"
  RMDir "$INSTDIR\addons"
  Delete "$INSTDIR\Uninstall.exe"
  SetOutPath "$TEMP" ; a folder in use cannot be removed
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\AniNim.lnk"
  Delete "$DESKTOP\AniNim.lnk"

  ; Scenes may have been given to another copy of AniNim, or to another app, since.
  ReadRegStr $0 HKCU "${CLASSES}\AniNim.Scene\shell\open\command" ""
  ${If} $0 == '"$INSTDIR\AniNim.exe" "%1"'
    ReadRegStr $0 HKCU "${CLASSES}\.anm" ""
    ${If} $0 == "AniNim.Scene"
      DeleteRegValue HKCU "${CLASSES}\.anm" ""
      DeleteRegKey /ifempty HKCU "${CLASSES}\.anm"
    ${EndIf}
    ReadRegStr $0 HKCU "${CLASSES}\.t2rs" ""
    ${If} $0 == "AniNim.Scene"
      DeleteRegValue HKCU "${CLASSES}\.t2rs" ""
      DeleteRegKey /ifempty HKCU "${CLASSES}\.t2rs"
    ${EndIf}
    DeleteRegKey HKCU "${CLASSES}\AniNim.Scene"
    !insertmacro IconsChanged
  ${EndIf}
  DeleteRegKey HKCU "${UNINSTALL}"

  ${If} ${FileExists} "$APPDATA\AniNim\*.*"
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "$(Settings)" /SD IDNO IDNO +2
    RMDir /r "$APPDATA\AniNim"
  ${EndIf}
SectionEnd
