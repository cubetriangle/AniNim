; Installer for AniNim, made with NSIS 3 (https://nsis.sourceforge.io).
;
; Build AniNim first, then, from the project folder:
;     makensis installer/aninim.nsi
; The result is dist/AniNim-<version>-setup.exe. Another executable can be packed with
; /DEXE=<path>. The version comes from the executable itself.
;
; AniNim is installed for the current user, or for all users in Program Files. Only the second
; needs administrator rights: this program then runs itself again with them, silently, for that
; part of the work alone. The windows stay with the user's own rights, so that AniNim starts with
; them, and the user's settings and registry are the right ones even when somebody else typed an
; administrator's password.
;
; Options: /S installs silently, /ALLUSERS for all users, /D=<folder> comes last, without quotes.
;
; The registry entries for scenes are the ones app/src/assoc.rs writes for each user; keep the
; two alike.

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
!include nsDialogs.nsh

Name "AniNim"
Caption "AniNim ${VERSION}"
BrandingText "AniNim ${VERSION}"
!system 'mkdir "..\dist"' ; fails harmlessly when it exists
OutFile "..\dist\AniNim-${VERSION}-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\AniNim"

Var AllUsers ; 1: for all users
Var Helper   ; the number given by the program that asked for administrator rights, or nothing
Var Admin    ; 1: this program has administrator rights
Var ForMe
Var ForAll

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

Page custom ChooseUsers UsersChosen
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

LangString UsersTitle ${LANG_ENGLISH} "Who is AniNim for?"
LangString UsersTitle ${LANG_FRENCH} "Pour qui installer AniNim ?"
LangString UsersText ${LANG_ENGLISH} "Everyone keeps their own settings and brushes."
LangString UsersText ${LANG_FRENCH} "Chacun garde ses propres réglages et pinceaux."
LangString ForMe ${LANG_ENGLISH} "Just for &me"
LangString ForMe ${LANG_FRENCH} "Pour &moi"
LangString ForMeText ${LANG_ENGLISH} "In your own folder. No administrator rights needed."
LangString ForMeText ${LANG_FRENCH} "Dans ton dossier personnel. Aucun droit d'administrateur n'est demandé."
LangString ForAll ${LANG_ENGLISH} "For &all users of this computer"
LangString ForAll ${LANG_FRENCH} "Pour &tous les utilisateurs de ce PC"
LangString ForAllText ${LANG_ENGLISH} "In Program Files. Windows will ask for administrator rights."
LangString ForAllText ${LANG_FRENCH} "Dans Program Files. Windows demandera les droits d'administrateur."
LangString Replaces ${LANG_ENGLISH} "It replaces the AniNim installed just for you. Your settings are kept."
LangString Replaces ${LANG_FRENCH} "Cela remplace l'AniNim installé juste pour toi. Tes réglages sont gardés."
LangString HasAll ${LANG_ENGLISH} "AniNim is already installed for all users. Choose that option to update it, or uninstall it first in the settings of Windows."
LangString HasAll ${LANG_FRENCH} "AniNim est déjà installé pour tous les utilisateurs. Choisis cette option pour le mettre à jour, ou désinstalle-le d'abord dans les paramètres de Windows."
LangString NotDone ${LANG_ENGLISH} "Nothing was changed: the administrator rights were refused, or AniNim was still open."
LangString NotDone ${LANG_FRENCH} "Rien n'a été changé : les droits d'administrateur ont été refusés, ou AniNim était encore ouvert."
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

; Windows refuses writing to a program that is running. Without administrator rights it refuses
; everything in Program Files: only the program that has them can ask there.
!macro WaitClosed FOLDER
  ${Do}
    ${IfNot} ${FileExists} "${FOLDER}\AniNim.exe"
      ${Break}
    ${EndIf}
    ClearErrors
    FileOpen $0 "${FOLDER}\AniNim.exe" a
    ${IfNot} ${Errors}
      FileClose $0
      ${Break}
    ${EndIf}
    ${If} $Helper == ""
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(Running)" /SD IDCANCEL IDRETRY +3
      SetErrorLevel 1
      Quit
    ${Else} ; silent, but somebody is there to answer
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION|MB_TOPMOST "$(Running)" IDRETRY +3
      SetErrorLevel 1
      Quit
    ${EndIf}
  ${Loop}
!macroend

; Read the command line and the rights, in $Helper and $Admin.
!macro Start
  SetRegView 64
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/HELPER=" $Helper
  UserInfo::GetAccountType
  Pop $0
  StrCpy $Admin 0
  ${If} $0 == "Admin"
    StrCpy $Admin 1
  ${EndIf}
!macroend

; Point scenes at $INSTDIR, or take that back when they still point there: they may have been given
; to another copy of AniNim, or to another app, since. ROOT is HKCU or HKLM.
!macro TakeScenes ROOT
  WriteRegStr ${ROOT} "${CLASSES}\.anm" "" "AniNim.Scene"
  WriteRegStr ${ROOT} "${CLASSES}\.t2rs" "" "AniNim.Scene"
  WriteRegStr ${ROOT} "${CLASSES}\AniNim.Scene" "" "AniNim scene"
  WriteRegStr ${ROOT} "${CLASSES}\AniNim.Scene\DefaultIcon" "" '"$INSTDIR\AniNim.exe",-2'
  WriteRegStr ${ROOT} "${CLASSES}\AniNim.Scene\shell\open\command" "" '"$INSTDIR\AniNim.exe" "%1"'
!macroend
!macro LeaveScenes ROOT
  ReadRegStr $0 ${ROOT} "${CLASSES}\AniNim.Scene\shell\open\command" ""
  ${If} $0 == '"$INSTDIR\AniNim.exe" "%1"'
    ReadRegStr $0 ${ROOT} "${CLASSES}\.anm" ""
    ${If} $0 == "AniNim.Scene"
      DeleteRegValue ${ROOT} "${CLASSES}\.anm" ""
      DeleteRegKey /ifempty ${ROOT} "${CLASSES}\.anm"
    ${EndIf}
    ReadRegStr $0 ${ROOT} "${CLASSES}\.t2rs" ""
    ${If} $0 == "AniNim.Scene"
      DeleteRegValue ${ROOT} "${CLASSES}\.t2rs" ""
      DeleteRegKey /ifempty ${ROOT} "${CLASSES}\.t2rs"
    ${EndIf}
    DeleteRegKey ${ROOT} "${CLASSES}\AniNim.Scene"
  ${EndIf}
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
  !insertmacro Start

  ; An AniNim installed for all users is updated as such, unless there is one for this user too.
  StrCpy $AllUsers 0
  ReadRegStr $0 HKLM "${UNINSTALL}" "InstallLocation"
  ReadRegStr $1 HKCU "${UNINSTALL}" "InstallLocation"
  ${If} $0 != ""
  ${AndIf} $1 == ""
    StrCpy $AllUsers 1
  ${EndIf}
  ${GetParameters} $0
  ClearErrors
  ${GetOptions} $0 "/ALLUSERS" $1
  ${IfNot} ${Errors}
    StrCpy $AllUsers 1
  ${EndIf}
  ${If} $INSTDIR == "$LOCALAPPDATA\Programs\AniNim" ; not given with /D
    Call UsualFolder
  ${EndIf}
FunctionEnd

; The folder of the AniNim to update, or the usual one.
Function UsualFolder
  ${If} $AllUsers = 1
    ReadRegStr $INSTDIR HKLM "${UNINSTALL}" "InstallLocation"
    ${If} $INSTDIR == ""
      StrCpy $INSTDIR "$PROGRAMFILES64\AniNim"
    ${EndIf}
  ${Else}
    ReadRegStr $INSTDIR HKCU "${UNINSTALL}" "InstallLocation"
    ${If} $INSTDIR == ""
      StrCpy $INSTDIR "$LOCALAPPDATA\Programs\AniNim"
    ${EndIf}
  ${EndIf}
FunctionEnd

Function ChooseUsers
  !insertmacro MUI_HEADER_TEXT "$(UsersTitle)" "$(UsersText)"
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateRadioButton} 0 10u 100% 12u "$(ForMe)"
  Pop $ForMe
  ${NSD_CreateLabel} 12u 24u 95% 10u "$(ForMeText)"
  Pop $0
  ${NSD_CreateRadioButton} 0 50u 100% 12u "$(ForAll)"
  Pop $ForAll
  ${NSD_CreateLabel} 12u 64u 95% 10u "$(ForAllText)"
  Pop $0
  ReadRegStr $0 HKCU "${UNINSTALL}" "InstallLocation"
  ${If} $0 != ""
    ${NSD_CreateLabel} 12u 75u 95% 10u "$(Replaces)"
    Pop $0
  ${EndIf}
  ${If} $AllUsers = 1
    ${NSD_Check} $ForAll
    ${NSD_SetFocus} $ForAll
  ${Else}
    ${NSD_Check} $ForMe
    ${NSD_SetFocus} $ForMe
  ${EndIf}
  nsDialogs::Show
FunctionEnd

Function UsersChosen
  ${NSD_GetState} $ForAll $0
  ${If} $0 = ${BST_CHECKED}
    StrCpy $1 1
  ${Else}
    StrCpy $1 0
    ReadRegStr $0 HKLM "${UNINSTALL}" "InstallLocation"
    ${If} $0 != ""
      MessageBox MB_OK|MB_ICONEXCLAMATION "$(HasAll)"
      Abort
    ${EndIf}
  ${EndIf}
  ${If} $1 != $AllUsers ; a folder chosen before stays otherwise
    StrCpy $AllUsers $1
    Call UsualFolder
  ${EndIf}
FunctionEnd

; Leaves 1 in $1 when the folder holds files that are not an installed AniNim: uninstalling must
; never remove what was there before. The usual folders are always AniNim's: an add-on may be left in
; them. The folder of this user's own AniNim is not for all users: that AniNim is removed afterwards.
Function Foreign
  StrCpy $1 0
  ${IfNot} ${FileExists} "$INSTDIR\Uninstall.exe"
  ${AndIf} $INSTDIR != "$LOCALAPPDATA\Programs\AniNim"
  ${AndIf} $INSTDIR != "$PROGRAMFILES64\AniNim"
    ${DirState} "$INSTDIR" $0
    ${If} $0 = 1
      StrCpy $1 1
    ${EndIf}
  ${EndIf}
  ${If} $AllUsers = 1
    ReadRegStr $0 HKCU "${UNINSTALL}" "InstallLocation"
    ${If} $0 == $INSTDIR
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

; Put everything in $INSTDIR. Shortcuts and SHCTX follow SetShellVarContext.
; Written into the section, which then knows the room needed.
!macro Install
  !insertmacro WaitClosed "$INSTDIR"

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

  !insertmacro TakeScenes SHCTX
  !insertmacro IconsChanged

  WriteRegStr SHCTX "${UNINSTALL}" "DisplayName" "AniNim"
  WriteRegStr SHCTX "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr SHCTX "${UNINSTALL}" "DisplayIcon" "$INSTDIR\AniNim.exe"
  WriteRegStr SHCTX "${UNINSTALL}" "Publisher" "AniNim"
  WriteRegStr SHCTX "${UNINSTALL}" "InstallLocation" "$INSTDIR"
  WriteRegStr SHCTX "${UNINSTALL}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr SHCTX "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD SHCTX "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD SHCTX "${UNINSTALL}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  WriteRegDWORD SHCTX "${UNINSTALL}" "EstimatedSize" $0
!macroend

; Have the part for all users done with administrator rights. The number tells that this very run
; went to its end: nothing else comes back from a program started that way.
Function InstallAsAdmin
  System::Call 'kernel32::GetTickCount()i.r3'
  ClearErrors
  ExecShellWait "runas" "$EXEPATH" "/S /ALLUSERS /HELPER=$3 /D=$INSTDIR"
  ReadRegStr $0 HKLM "${UNINSTALL}" "InstallRun"
  ${If} $0 != $3
    MessageBox MB_OK|MB_ICONEXCLAMATION "$(NotDone)" /SD IDOK
    SetErrorLevel 1
    Quit
  ${EndIf}
FunctionEnd

; The AniNim of this user alone would keep the scenes and a second line in the Start menu.
Function RemoveMine
  ReadRegStr $4 HKCU "${UNINSTALL}" "InstallLocation"
  ${If} $4 == ""
    Return
  ${EndIf}
  StrCpy $5 0
  ${If} ${FileExists} "$DESKTOP\AniNim.lnk"
    StrCpy $5 1
  ${EndIf}
  ${If} ${FileExists} "$4\Uninstall.exe"
    ExecWait '"$4\Uninstall.exe" /S _?=$4' ; silent: the settings are kept
    Delete "$4\Uninstall.exe"              ; it cannot delete itself when waited for
    RMDir "$4"
  ${EndIf}
  DeleteRegKey HKCU "${UNINSTALL}"
  ${If} $5 = 1
    Call AddDesktopShortcut
  ${EndIf}
FunctionEnd

Section
  ; A silent installation (/S) does not go through the pages.
  ${If} $Helper == "" ; checked already by the program that started this one
    Call Foreign
    ReadRegStr $0 HKLM "${UNINSTALL}" "InstallLocation"
    ${If} $AllUsers = 0
    ${AndIf} $0 != ""
      StrCpy $1 1
    ${EndIf}
    ${If} $1 = 1
      SetErrorLevel 1
      Quit
    ${EndIf}
  ${EndIf}

  ${If} $AllUsers = 1
  ${AndIf} $Helper == ""
    ReadRegStr $4 HKCU "${UNINSTALL}" "InstallLocation"
    ${If} $4 != ""
      !insertmacro WaitClosed "$4"
    ${EndIf}
  ${EndIf}

  ${If} $AllUsers = 1
  ${AndIf} $Admin = 0
    Call InstallAsAdmin
  ${Else}
    ${If} $AllUsers = 1
      SetShellVarContext all
    ${EndIf}
    !insertmacro Install
    ${If} $AllUsers = 1
      WriteRegStr HKLM "${UNINSTALL}" "InstallRun" "$Helper"
    ${EndIf}
    SetShellVarContext current
  ${EndIf}

  ${If} $AllUsers = 1
  ${AndIf} $Helper == ""
    Call RemoveMine
    !insertmacro IconsChanged
  ${EndIf}
SectionEnd

Function un.onInit
  !insertmacro Start
  StrCpy $AllUsers 0
  ReadRegStr $0 HKLM "${UNINSTALL}" "InstallLocation"
  ${If} $0 == $INSTDIR
    StrCpy $AllUsers 1
  ${EndIf}
FunctionEnd

Function un.Remove
  !insertmacro WaitClosed "$INSTDIR"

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
  !insertmacro LeaveScenes SHCTX
  DeleteRegKey SHCTX "${UNINSTALL}"
FunctionEnd

Section "Uninstall"
  ${If} $AllUsers = 0
    Call un.Remove
  ${ElseIf} $Admin = 1
    SetShellVarContext all
    Call un.Remove
    SetShellVarContext current
    ${If} $Helper != ""
      Quit ; the rest is for the user who asked
    ${EndIf}
  ${Else}
    ; This program is a copy in the temporary folder: it can delete the one in $INSTDIR.
    SetOutPath "$TEMP"
    ExecShellWait "runas" "$EXEPATH" "/S /HELPER=1 _?=$INSTDIR"
    ${If} ${FileExists} "$INSTDIR\AniNim.exe"
      MessageBox MB_OK|MB_ICONEXCLAMATION "$(NotDone)" /SD IDOK
      SetErrorLevel 1
      Quit
    ${EndIf}
  ${EndIf}

  ; AniNim also gives itself the scenes for each user who starts it.
  !insertmacro LeaveScenes HKCU
  !insertmacro IconsChanged
  Delete "$DESKTOP\AniNim.lnk"

  ${If} ${FileExists} "$APPDATA\AniNim\*.*"
    MessageBox MB_YESNO|MB_ICONQUESTION|MB_DEFBUTTON2 "$(Settings)" /SD IDNO IDNO +2
    RMDir /r "$APPDATA\AniNim"
  ${EndIf}
SectionEnd
