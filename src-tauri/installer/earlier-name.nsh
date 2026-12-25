; Microsoft ME7 Lab Hydrator: up to 1.0.61 the app was called "E7 Lab Hydrator".
;
; The name is the install folder, the Start menu entry and the entry in
; Installed apps, so an update from such a version is an install under a new
; name. This moves it over: the new version takes the folder a person chose,
; the shortcuts they had point to it, and the earlier copy goes. The app's data
; and sign-ins are moved by the app itself, the first time it starts
; (profiles.rs, data_dir).

!define EARLIER_NAME "E7 Lab Hydrator"
!define EARLIER_EXE "e7-lab-hydrator.exe"
!define EARLIER_KEY "Software\${MANUFACTURER}\${EARLIER_NAME}"
!define EARLIER_DATA "$LOCALAPPDATA\E7LabHydrator"
!define TASKBAR_PINS "$APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"

; The folder the app is installed in under its earlier name, "" when it is not.
Var EarlierDir

Function ME7FindEarlier
  ReadRegStr $EarlierDir HKCU "${EARLIER_KEY}" ""
  ${If} $EarlierDir == ""
    StrCpy $EarlierDir "$LOCALAPPDATA\${EARLIER_NAME}"
  ${EndIf}
  ${IfNot} ${FileExists} "$EarlierDir\${EARLIER_EXE}"
    StrCpy $EarlierDir ""
  ${EndIf}
FunctionEnd

; Puts a shortcut under today's name where one to the earlier copy is.
!macro ME7_MOVE_SHORTCUT FOLDER
  !insertmacro IsShortcutTarget "${FOLDER}\${EARLIER_NAME}.lnk" "$EarlierDir\${EARLIER_EXE}"
  Pop $ShortcutTargetMatches
  ${If} $ShortcutTargetMatches = 1
    Delete "${FOLDER}\${EARLIER_NAME}.lnk"
    CreateShortcut "${FOLDER}\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    !insertmacro SetLnkAppUserModelId "${FOLDER}\${PRODUCTNAME}.lnk"
  ${EndIf}
!macroend

; Called once the new version is in place.
Function ME7RemoveEarlier
  ${If} $EarlierDir != ""
    !insertmacro ME7_MOVE_SHORTCUT "$SMPROGRAMS"
    !insertmacro ME7_MOVE_SHORTCUT "$DESKTOP"
    ; A pin on the taskbar stays where it is and opens the new version.
    !insertmacro IsShortcutTarget "${TASKBAR_PINS}\${EARLIER_NAME}.lnk" "$EarlierDir\${EARLIER_EXE}"
    Pop $ShortcutTargetMatches
    ${If} $ShortcutTargetMatches = 1
      !insertmacro SetShortcutTarget "${TASKBAR_PINS}\${EARLIER_NAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    ${EndIf}

    Delete "$EarlierDir\${EARLIER_EXE}"
    Delete "$EarlierDir\e7lab.cmd"
    ${If} $EarlierDir != $INSTDIR
      Delete "$EarlierDir\prereqs.ps1"
      Delete "$EarlierDir\prereqs-text.json"
      Delete "$EarlierDir\uninstall.exe"
      RMDir "$EarlierDir"
    ${EndIf}
    ${ME7Log} "Moved over from ${EARLIER_NAME} in $EarlierDir."
  ${EndIf}
  DeleteRegKey HKCU "${WINDOWSUNINSTKEY}\${EARLIER_NAME}"
  DeleteRegKey HKCU "${EARLIER_KEY}"
FunctionEnd
