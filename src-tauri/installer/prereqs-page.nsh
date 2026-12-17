; E7 Lab Hydrator: the installer's "Getting your PC ready" page.
;
; Shown after the app's files are installed, in an install someone watches
; (never in a silent or passive one, which run prereqs.ps1 in the Install
; section instead, and never with /NOPREREQS). It runs prereqs.ps1 in the
; background and shows each item live from the status file the script keeps
; (-StatusFile, an INI file): a spinner while it works, then a tick, a cross
; or a dash, the progress bar and the time taken. When something could not
; be set up, Retry runs the script again and "Open the log" shows why.
;
; Uses $PassiveMode, ${VERSION} and $INSTDIR\prereqs.ps1 from the template.
; E7_PREREQS_EXTRA adds arguments for the script (the preview build passes
; -CheckOnly).

!include nsDialogs.nsh
!include LogicLib.nsh
!include WinMessages.nsh
!include FileFunc.nsh

!ifndef E7_PREREQS_EXTRA
  !define E7_PREREQS_EXTRA ""
!endif
!ifndef SS_ENDELLIPSIS
  !define SS_ENDELLIPSIS 0x4000
!endif
!define E7_ACCENT 0x1F6BE0
!define E7_OK 0x0E7A4F
!define E7_BAD 0xC4314B
!define E7_NOTE 0x9A5B00 ; amber: an optional item that was not set up
!define E7_IDLE 0x8796B4
!define E7_MUTED 0x4F5A70
; Braille spinner frames, ten Unicode code points of four hex digits each.
!define E7_SPINNER "280B281928392838283C2834282628272807280F"
!define E7_TIMEOUT 1500 ; seconds before the page stops waiting

Var E7Dlg
Var E7Bar
Var E7Summary
Var E7Clock
Var E7RetryBtn
Var E7Ini
Var E7Shell
Var E7Start
Var E7Frame
Var E7Finished
Var E7TimedOut
Var E7Shown
Var E7Seen
Var E7Units
Var E7Failed
Var E7Optional
Var E7Blocked
Var E7FontName
Var E7FontGlyph
Var E7FontStrong
Var E7G0
Var E7G1
Var E7G2
Var E7G3
Var E7G4
Var E7D0
Var E7D1
Var E7D2
Var E7D3
Var E7D4
Var E7P1
Var E7P2
Var E7P3
Var E7P4

; One row: status glyph, name, detail.
!macro E7_ROW Y NAME GLYPH DETAIL
  ${NSD_CreateLabel} 0 ${Y} 12u 12u ""
  Pop ${GLYPH}
  SendMessage ${GLYPH} ${WM_SETFONT} $E7FontGlyph 1
  SetCtlColors ${GLYPH} ${E7_IDLE} SYSCLR:15
  ${NSD_CreateLabel} 14u ${Y} 104u 12u "${NAME}"
  Pop $0
  SendMessage $0 ${WM_SETFONT} $E7FontName 1
  ${NSD_CreateLabel} 120u ${Y} 180u 12u ""
  Pop ${DETAIL}
  ${NSD_AddStyle} ${DETAIL} ${SS_ENDELLIPSIS}
  SetCtlColors ${DETAIL} ${E7_MUTED} SYSCLR:15
!macroend

; Sets a glyph from a code point (hex, without 0x) in a colour.
!macro E7_GLYPH HWND CODE COLOUR
  IntFmt $7 "%c" 0x${CODE}
  SetCtlColors ${HWND} ${COLOUR} SYSCLR:15
  ${NSD_SetText} ${HWND} $7
!macroend

; Shows one item from the status file. $9 is the spinner frame; adds the
; item's progress (0 waiting, 1 working, 2 finished) to $E7Units.
!macro E7_UPDATE SECTION GLYPH DETAIL PREV
  ReadINIStr $1 $E7Ini "${SECTION}" state
  ReadINIStr $2 $E7Ini "${SECTION}" detail
  ${If} $1 == "working"
    IntOp $E7Units $E7Units + 1
    SetCtlColors ${GLYPH} ${E7_ACCENT} SYSCLR:15
    ${NSD_SetText} ${GLYPH} $9
    ${If} ${PREV} != "$1|$2"
      StrCpy ${PREV} "$1|$2"
      SetCtlColors ${DETAIL} ${E7_ACCENT} SYSCLR:15
      ${NSD_SetText} ${DETAIL} $2
    ${EndIf}
  ${Else}
    ${If} $1 == "present"
    ${OrIf} $1 == "installed"
    ${OrIf} $1 == "failed"
    ${OrIf} $1 == "missing"
    ${OrIf} $1 == "skipped"
    ${OrIf} $1 == "optional"
    ${OrIf} $1 == "blocked"
      IntOp $E7Units $E7Units + 2
    ${EndIf}
    ${If} ${PREV} != "$1|$2"
      StrCpy ${PREV} "$1|$2"
      ${If} $1 == "present"
      ${OrIf} $1 == "installed"
        !insertmacro E7_GLYPH ${GLYPH} 2713 ${E7_OK}
        SetCtlColors ${DETAIL} ${E7_MUTED} SYSCLR:15
      ${ElseIf} $1 == "failed"
      ${OrIf} $1 == "missing"
        !insertmacro E7_GLYPH ${GLYPH} 2715 ${E7_BAD}
        SetCtlColors ${DETAIL} ${E7_BAD} SYSCLR:15
      ${ElseIf} $1 == "optional"
      ${OrIf} $1 == "blocked"
        ; Optional and not set up: a note, not a failure.
        !insertmacro E7_GLYPH ${GLYPH} 24D8 ${E7_NOTE}
        SetCtlColors ${DETAIL} ${E7_NOTE} SYSCLR:15
      ${ElseIf} $1 == "skipped"
        !insertmacro E7_GLYPH ${GLYPH} 2013 ${E7_IDLE}
        SetCtlColors ${DETAIL} ${E7_MUTED} SYSCLR:15
      ${Else}
        !insertmacro E7_GLYPH ${GLYPH} 25CB ${E7_IDLE}
        SetCtlColors ${DETAIL} ${E7_IDLE} SYSCLR:15
        StrCpy $2 "Waiting"
      ${EndIf}
      ${NSD_SetText} ${DETAIL} $2
    ${EndIf}
  ${EndIf}
!macroend

!macro E7_COUNT_FAILED SECTION
  ReadINIStr $1 $E7Ini "${SECTION}" state
  ${If} $1 == "failed"
  ${OrIf} $1 == "missing"
    IntOp $E7Failed $E7Failed + 1
  ${ElseIf} $1 == "optional"
    IntOp $E7Optional $E7Optional + 1
  ${ElseIf} $1 == "blocked"
    IntOp $E7Blocked $E7Blocked + 1
  ${EndIf}
!macroend

Function E7PrereqsPageCreate
  ${If} $PassiveMode = 1
  ${OrIf} ${Silent}
    Abort
  ${EndIf}
  ClearErrors
  ${GetOptions} $CMDLINE "/NOPREREQS" $0
  ${IfNot} ${Errors}
    Abort
  ${EndIf}
  ${IfNot} ${FileExists} "$INSTDIR\prereqs.ps1"
    Abort
  ${EndIf}
  InitPluginsDir

  !insertmacro MUI_HEADER_TEXT "Getting your PC ready" "Checking the tools the app uses to set up your tenant."
  nsDialogs::Create 1018
  Pop $E7Dlg
  ${If} $E7Dlg == error
    Abort
  ${EndIf}

  CreateFont $E7FontName "Segoe UI" 8 600
  CreateFont $E7FontGlyph "Segoe UI Symbol" 11 400
  CreateFont $E7FontStrong "Segoe UI" 9 700

  ${NSD_CreateLabel} 0 0 100% 22u "The app sets up your tenant with PowerShell 7. Two Microsoft modules are optional extras. Missing ones are installed for your user now; PowerShell 7 asks Windows for approval once."
  Pop $0

  !insertmacro E7_ROW 25u "App files" $E7G0 $E7D0
  !insertmacro E7_ROW 38u "WebView2 runtime" $E7G1 $E7D1
  !insertmacro E7_ROW 51u "PowerShell 7" $E7G2 $E7D2
  !insertmacro E7_ROW 64u "Microsoft Graph module" $E7G3 $E7D3
  !insertmacro E7_ROW 77u "Exchange Online module" $E7G4 $E7D4
  !insertmacro E7_GLYPH $E7G0 2713 ${E7_OK}
  ${NSD_SetText} $E7D0 "Installed - ${VERSION}"

  ${NSD_CreateProgressBar} 0 93u 100% 8u ""
  Pop $E7Bar
  SendMessage $E7Bar ${PBM_SETRANGE32} 0 1000

  ; Two lines: room for a note about optional items.
  ${NSD_CreateLabel} 0 104u 82% 21u ""
  Pop $E7Summary
  SendMessage $E7Summary ${WM_SETFONT} $E7FontStrong 1
  SetCtlColors $E7Summary SYSCLR:18 SYSCLR:15
  ${NSD_CreateLabel} 82% 104u 18% 12u ""
  Pop $E7Clock
  ${NSD_AddStyle} $E7Clock ${SS_RIGHT}
  SetCtlColors $E7Clock ${E7_MUTED} SYSCLR:15

  ${NSD_CreateButton} 0 126u 56u 14u "Retry"
  Pop $E7RetryBtn
  ${NSD_OnClick} $E7RetryBtn E7Retry
  ShowWindow $E7RetryBtn ${SW_HIDE}
  ${NSD_CreateLink} 70% 128u 30% 12u "Open the log"
  Pop $0
  ${NSD_AddStyle} $0 ${SS_RIGHT}
  ${NSD_OnClick} $0 E7OpenLog

  ; No way back to the file copy; Next waits for the check.
  GetDlgItem $0 $HWNDPARENT 3
  ShowWindow $0 ${SW_HIDE}

  Call E7Launch
  nsDialogs::Show
FunctionEnd

Function E7PrereqsPageLeave
  ${If} $E7Finished != 1
    Abort
  ${EndIf}
FunctionEnd

; Starts prereqs.ps1 in the background and the timer that follows it.
Function E7Launch
  StrCpy $E7Finished 0
  StrCpy $E7TimedOut 0
  StrCpy $E7Shown 0
  StrCpy $E7Seen 0
  StrCpy $E7P1 ""
  StrCpy $E7P2 ""
  StrCpy $E7P3 ""
  StrCpy $E7P4 ""
  GetDlgItem $0 $HWNDPARENT 1
  EnableWindow $0 0
  SetCtlColors $E7Summary SYSCLR:18 SYSCLR:15
  ${NSD_SetText} $E7Summary "Working..."
  SendMessage $E7Bar ${PBM_SETPOS} 0 0

  StrCpy $E7Ini "$PLUGINSDIR\e7-prereqs.ini"
  Delete $E7Ini
  ; 64-bit Windows PowerShell where there is one (this installer is 32-bit).
  StrCpy $E7Shell "$WINDIR\System32\WindowsPowerShell\v1.0\powershell.exe"
  ${If} ${FileExists} "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
    StrCpy $E7Shell "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
  ${EndIf}
  System::Call 'kernel32::GetTickCount() i .r0'
  StrCpy $E7Start $0
  ; Lets the administrator prompt for PowerShell 7 come to the front.
  System::Call 'user32::AllowSetForegroundWindow(i -1)'
  ClearErrors
  ExecShell "open" "$E7Shell" '-NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -File "$INSTDIR\prereqs.ps1" -StatusFile "$E7Ini" ${E7_PREREQS_EXTRA}' SW_HIDE
  ${If} ${Errors}
    WriteINIStr $E7Ini "run" "state" "done"
    WriteINIStr $E7Ini "powershell" "state" "failed"
    WriteINIStr $E7Ini "powershell" "detail" "Windows PowerShell did not start"
  ${EndIf}
  ${NSD_CreateTimer} E7Tick 120
FunctionEnd

Function E7Tick
  ; Spinner frame.
  IntOp $E7Frame $E7Frame + 1
  IntOp $E7Frame $E7Frame % 10
  IntOp $0 $E7Frame * 4
  StrCpy $1 "${E7_SPINNER}" 4 $0
  IntFmt $9 "%c" 0x$1

  StrCpy $E7Units 2 ; the app files
  !insertmacro E7_UPDATE "webview2" $E7G1 $E7D1 $E7P1
  !insertmacro E7_UPDATE "powershell" $E7G2 $E7D2 $E7P2
  !insertmacro E7_UPDATE "Microsoft.Graph.Authentication" $E7G3 $E7D3 $E7P3
  !insertmacro E7_UPDATE "ExchangeOnlineManagement" $E7G4 $E7D4 $E7P4

  ; The bar eases towards the work done (10 units in all).
  IntOp $0 $E7Units * 100
  IntOp $1 $0 - $E7Shown
  IntOp $1 $1 / 5
  ${If} $1 < 1
  ${AndIf} $E7Shown < $0
    StrCpy $1 1
  ${EndIf}
  IntOp $E7Shown $E7Shown + $1
  SendMessage $E7Bar ${PBM_SETPOS} $E7Shown 0

  ; Time taken.
  System::Call 'kernel32::GetTickCount() i .r0'
  IntOp $0 $0 - $E7Start
  IntOp $0 $0 / 1000
  IntOp $1 $0 / 60
  IntOp $2 $0 % 60
  IntFmt $2 "%02d" $2
  ${NSD_SetText} $E7Clock "$1:$2"

  ReadINIStr $3 $E7Ini "run" "state"
  ; Once the script has written its status, a moment without the file (it
  ; is rewritten on every step) is not a script that never started.
  ${If} $3 != ""
    StrCpy $E7Seen 1
  ${EndIf}
  ${If} $3 == "done"
    Call E7Finish
  ${ElseIf} $3 == ""
  ${AndIf} $E7Seen != 1
  ${AndIf} $0 > 90
    ; The script never started (for example a policy allows only signed
    ; scripts): say so instead of waiting the full time.
    WriteINIStr $E7Ini "run" "state" "done"
    WriteINIStr $E7Ini "powershell" "state" "failed"
    WriteINIStr $E7Ini "powershell" "detail" "The check could not run: your organisation's PowerShell policy may block scripts on this PC. The app checks again when it starts and says what to do."
    Call E7Finish
  ${ElseIf} $0 > ${E7_TIMEOUT}
    ; Rows still working are not done: never "everything is in place".
    StrCpy $E7TimedOut 1
    Call E7Finish
  ${EndIf}
FunctionEnd

Function E7Finish
  ${NSD_KillTimer} E7Tick
  StrCpy $E7Finished 1
  SendMessage $E7Bar ${PBM_SETPOS} 1000 0
  StrCpy $E7Failed 0
  StrCpy $E7Optional 0
  StrCpy $E7Blocked 0
  !insertmacro E7_COUNT_FAILED "webview2"
  !insertmacro E7_COUNT_FAILED "powershell"
  !insertmacro E7_COUNT_FAILED "Microsoft.Graph.Authentication"
  !insertmacro E7_COUNT_FAILED "ExchangeOnlineManagement"
  GetDlgItem $0 $HWNDPARENT 1038
  ${If} $E7TimedOut = 1
    SetCtlColors $E7Summary ${E7_NOTE} SYSCLR:15
    SendMessage $0 ${WM_SETTEXT} 0 "STR:Still setting up in the background."
    ${NSD_SetText} $E7Summary "Still working in the background (an administrator prompt may be waiting). You can finish now: the app checks again when it starts."
  ${ElseIf} $E7Failed = 0
    SetCtlColors $E7Summary ${E7_OK} SYSCLR:15
    SendMessage $0 ${WM_SETTEXT} 0 "STR:Everything the app needs is in place."
    ${If} $E7Blocked > 0
      ; Trying again cannot help: no Retry.
      ${NSD_SetText} $E7Summary "Your PC is ready. Your organisation blocks the PowerShell Gallery. Optional: the app works without it."
    ${ElseIf} $E7Optional > 0
      ${NSD_SetText} $E7Summary "Your PC is ready. Optional modules were not installed; the app works without them. Retry to try again."
      ShowWindow $E7RetryBtn ${SW_SHOW}
    ${Else}
      ${NSD_SetText} $E7Summary "Your PC is ready."
    ${EndIf}
  ${Else}
    SetCtlColors $E7Summary ${E7_BAD} SYSCLR:15
    ${If} $E7Failed = 1
      ${NSD_SetText} $E7Summary "1 item was not set up. Retry, or the app sets it up later."
    ${Else}
      ${NSD_SetText} $E7Summary "$E7Failed items were not set up. Retry, or the app sets them up later."
    ${EndIf}
    SendMessage $0 ${WM_SETTEXT} 0 "STR:The app is installed. Some tools still need attention."
    ShowWindow $E7RetryBtn ${SW_SHOW}
  ${EndIf}
  GetDlgItem $0 $HWNDPARENT 1
  EnableWindow $0 1
FunctionEnd

Function E7Retry
  Pop $0
  ShowWindow $E7RetryBtn ${SW_HIDE}
  GetDlgItem $0 $HWNDPARENT 1038
  SendMessage $0 ${WM_SETTEXT} 0 "STR:Checking the tools the app uses to set up your tenant."
  Call E7Launch
FunctionEnd

Function E7OpenLog
  Pop $0
  ExecShell "open" "$LOCALAPPDATA\E7LabHydrator\logs\prerequisites.log"
FunctionEnd
