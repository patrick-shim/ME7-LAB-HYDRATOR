; E7 Lab Hydrator: the installer's "Getting your PC ready" page.
;
; Shown after the app's files are installed, in an install someone watches
; (never in a silent or passive one, which run prereqs.ps1 in the Install
; section instead, and never with /NOPREREQS). It runs prereqs.ps1 in the
; background and shows each item live from the status file the script keeps
; (-StatusFile, an INI file): a spinner while it works, then a tick, a cross
; or a note, the progress bar and the time taken. Under the rows, the first
; item that needs attention says why and what to do (its hint=). Retry runs
; the script again where trying again can help, and "Open the log" shows the
; details.
;
; Only WebView2 is needed (the app's window). PowerShell 7 and the two
; Microsoft modules are optional extras: when they cannot be installed they
; show as an amber note, never as a failure.
;
; The script runs with no window at all (CREATE_NO_WINDOW, so Windows
; Terminal never opens one), and the page keeps its process handle: when the
; script ends early (antivirus, a crash, a policy that blocks scripts) the
; page says so at once instead of waiting. After a minute Next is enabled
; anyway: the check carries on in the background, and the app checks again
; when it starts.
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
!define E7_CAN_LEAVE 60 ; seconds before Next works while the check still runs

Var E7Dlg
Var E7Bar
Var E7Summary
Var E7Hint
Var E7Clock
Var E7RetryBtn
Var E7Ini
Var E7Shell
Var E7Start
Var E7Frame
Var E7Finished
Var E7TimedOut
Var E7Stopped
Var E7CanLeave
Var E7Proc
Var E7Shown
Var E7Seen
Var E7Units
Var E7Failed
Var E7Optional
Var E7Blocked
Var E7Retryable
Var E7FirstHint
Var E7NoteHint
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

; One row: status glyph, name, detail (short; the hint below says more).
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

; Counts one finished item, and keeps the hint of the first one that failed
; ($E7FirstHint) and of the first optional one that was not set up ($E7NoteHint).
!macro E7_COUNT_FAILED SECTION
  ReadINIStr $1 $E7Ini "${SECTION}" state
  ReadINIStr $2 $E7Ini "${SECTION}" hint
  ReadINIStr $3 $E7Ini "${SECTION}" retry
  ${If} $1 == "failed"
  ${OrIf} $1 == "missing"
    IntOp $E7Failed $E7Failed + 1
    ${If} $E7FirstHint == ""
      StrCpy $E7FirstHint $2
    ${EndIf}
    ${If} $3 != "0"
      StrCpy $E7Retryable 1
    ${EndIf}
  ${ElseIf} $1 == "optional"
  ${OrIf} $1 == "blocked"
    ${If} $1 == "optional"
      IntOp $E7Optional $E7Optional + 1
    ${Else}
      IntOp $E7Blocked $E7Blocked + 1
    ${EndIf}
    ${If} $E7NoteHint == ""
      StrCpy $E7NoteHint $2
    ${EndIf}
    ${If} $3 == "1"
      StrCpy $E7Retryable 1
    ${EndIf}
  ${EndIf}
!macroend

; A row still waiting or working when the check stopped: not finished.
!macro E7_MARK_STOPPED SECTION
  ReadINIStr $1 $E7Ini "${SECTION}" state
  ${If} $1 == ""
  ${OrIf} $1 == "waiting"
  ${OrIf} $1 == "working"
    WriteINIStr $E7Ini "${SECTION}" "state" "failed"
    WriteINIStr $E7Ini "${SECTION}" "detail" "Not finished"
    WriteINIStr $E7Ini "${SECTION}" "hint" ""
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

  !insertmacro MUI_HEADER_TEXT "Getting your PC ready" "Checking what the app needs, and the optional extras."
  nsDialogs::Create 1018
  Pop $E7Dlg
  ${If} $E7Dlg == error
    Abort
  ${EndIf}

  CreateFont $E7FontName "Segoe UI" 8 600
  CreateFont $E7FontGlyph "Segoe UI Symbol" 11 400
  CreateFont $E7FontStrong "Segoe UI" 9 700

  ${NSD_CreateLabel} 0 0 100% 22u "The app's window needs WebView2. PowerShell 7 and two Microsoft modules are optional extras for the Purview check; PowerShell 7 asks Windows for approval once."
  Pop $0

  !insertmacro E7_ROW 25u "App files" $E7G0 $E7D0
  !insertmacro E7_ROW 38u "WebView2 runtime" $E7G1 $E7D1
  !insertmacro E7_ROW 51u "PowerShell 7 (optional)" $E7G2 $E7D2
  !insertmacro E7_ROW 64u "Microsoft Graph module" $E7G3 $E7D3
  !insertmacro E7_ROW 77u "Exchange Online module" $E7G4 $E7D4
  !insertmacro E7_GLYPH $E7G0 2713 ${E7_OK}
  ${NSD_SetText} $E7D0 "Installed - ${VERSION}"

  ${NSD_CreateProgressBar} 0 92u 100% 8u ""
  Pop $E7Bar
  SendMessage $E7Bar ${PBM_SETRANGE32} 0 1000

  ; The headline, then three lines for the reason and what to do.
  ${NSD_CreateLabel} 0 103u 76% 12u ""
  Pop $E7Summary
  SendMessage $E7Summary ${WM_SETFONT} $E7FontStrong 1
  SetCtlColors $E7Summary SYSCLR:18 SYSCLR:15
  ${NSD_CreateLabel} 0 115u 76% 25u ""
  Pop $E7Hint
  SetCtlColors $E7Hint ${E7_MUTED} SYSCLR:15
  ${NSD_CreateLabel} 78% 103u 22% 12u ""
  Pop $E7Clock
  ${NSD_AddStyle} $E7Clock ${SS_RIGHT}
  SetCtlColors $E7Clock ${E7_MUTED} SYSCLR:15

  ${NSD_CreateButton} 78% 115u 22% 14u "Retry"
  Pop $E7RetryBtn
  ${NSD_OnClick} $E7RetryBtn E7Retry
  ShowWindow $E7RetryBtn ${SW_HIDE}
  ${NSD_CreateLink} 78% 131u 22% 9u "Open the log"
  Pop $0
  ${NSD_AddStyle} $0 ${SS_RIGHT}
  ${NSD_OnClick} $0 E7OpenLog

  ; No way back to the file copy.
  GetDlgItem $0 $HWNDPARENT 3
  ShowWindow $0 ${SW_HIDE}

  Call E7Launch
  nsDialogs::Show
FunctionEnd

; Next waits for the check, but only for a minute: after that the check
; carries on in the background (its own process) and the app checks again
; when it starts.
Function E7PrereqsPageLeave
  ${If} $E7Finished != 1
  ${AndIf} $E7CanLeave != 1
    Abort
  ${EndIf}
  ${NSD_KillTimer} E7Tick
  ${If} $E7Finished != 1
    ${E7Log} "Getting your PC ready: left while the check was still running (it carries on in the background)."
  ${EndIf}
  Call E7CloseProc
FunctionEnd

Function E7CloseProc
  ${If} $E7Proc != ""
  ${AndIf} $E7Proc != 0
    System::Call 'kernel32::CloseHandle(p $E7Proc)'
  ${EndIf}
  StrCpy $E7Proc 0
FunctionEnd

; Starts prereqs.ps1 in the background and the timer that follows it.
Function E7Launch
  StrCpy $E7Finished 0
  StrCpy $E7TimedOut 0
  StrCpy $E7Stopped 0
  StrCpy $E7CanLeave 0
  StrCpy $E7Shown 0
  StrCpy $E7Seen 0
  StrCpy $E7P1 ""
  StrCpy $E7P2 ""
  StrCpy $E7P3 ""
  StrCpy $E7P4 ""
  GetDlgItem $0 $HWNDPARENT 1
  EnableWindow $0 0
  ShowWindow $E7Bar ${SW_SHOW}
  SetCtlColors $E7Summary SYSCLR:18 SYSCLR:15
  ${NSD_SetText} $E7Summary "Working..."
  ${NSD_SetText} $E7Hint ""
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

  ; CreateProcess with CREATE_NO_WINDOW (0x08000000): a console with no
  ; window, so no terminal window ever appears (Windows Terminal ignores a
  ; hidden window style), and a process handle the page can watch.
  Call E7CloseProc
  StrCpy $5 '"$E7Shell" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\prereqs.ps1" -StatusFile "$E7Ini" ${E7_PREREQS_EXTRA}'
  System::Call '*(&l4, p, p, p, i, i, i, i, i, i, i, i, &i2, &i2, p, p, p, p) p .r1'
  System::Call '*(p, p, i, i) p .r2'
  System::Call 'kernel32::CreateProcessW(p 0, w r5, p 0, p 0, i 0, i 0x08000000, p 0, p 0, p r1, p r2) i .r0 ?e'
  Pop $6
  ${If} $0 <> 0
    System::Call '*$2(p .r3, p .r4)'
    StrCpy $E7Proc $3
    System::Call 'kernel32::CloseHandle(p r4)'
    ${E7Log} "Getting your PC ready: the check started."
  ${Else}
    ; Windows PowerShell could not start at all (removed, or blocked by
    ; AppLocker or WDAC). WebView2 is read from the registry instead.
    ${E7Log} "Getting your PC ready: Windows PowerShell did not start (error $6)."
    Call E7NoScript
    WriteINIStr $E7Ini "powershell" "detail" "Windows PowerShell did not start"
    WriteINIStr $E7Ini "powershell" "hint" "Windows PowerShell did not start on this PC (error $6), so the optional extras were not checked. You can finish: the app works without them and checks again when it starts."
  ${EndIf}
  System::Free $1
  System::Free $2
  ${NSD_CreateTimer} E7Tick 120
FunctionEnd

; The check could not run: the WebView2 row comes from the registry, the
; optional rows are notes, and the run is done.
Function E7NoScript
  WriteINIStr $E7Ini "run" "state" "done"
  !insertmacro E7_WEBVIEW2_VERSION
  ${If} $0 != ""
    WriteINIStr $E7Ini "webview2" "state" "present"
    WriteINIStr $E7Ini "webview2" "detail" "Already there - $0"
  ${Else}
    WriteINIStr $E7Ini "webview2" "state" "failed"
    WriteINIStr $E7Ini "webview2" "detail" "Not installed"
    WriteINIStr $E7Ini "webview2" "retry" "0"
    WriteINIStr $E7Ini "webview2" "hint" "The app's window needs WebView2. Install $\"Microsoft Edge WebView2 Runtime$\" from Company Portal or https://go.microsoft.com/fwlink/p/?LinkId=2124703, or ask IT. Then start the app."
  ${EndIf}
  WriteINIStr $E7Ini "powershell" "state" "optional"
  WriteINIStr $E7Ini "powershell" "detail" "Not checked (optional)"
  WriteINIStr $E7Ini "powershell" "retry" "0"
  WriteINIStr $E7Ini "Microsoft.Graph.Authentication" "state" "optional"
  WriteINIStr $E7Ini "Microsoft.Graph.Authentication" "detail" "Not checked (optional)"
  WriteINIStr $E7Ini "ExchangeOnlineManagement" "state" "optional"
  WriteINIStr $E7Ini "ExchangeOnlineManagement" "detail" "Not checked (optional)"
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
  ; Has the script's process ended?
  StrCpy $4 258 ; WAIT_TIMEOUT: still running
  ${If} $E7Proc != 0
    System::Call 'kernel32::WaitForSingleObject(p $E7Proc, i 0) i .r4'
  ${EndIf}
  ${If} $4 = 0
    ; It may have written "done" just before it ended.
    ReadINIStr $3 $E7Ini "run" "state"
  ${EndIf}

  ${If} $3 == "done"
    Call E7Finish
  ${ElseIf} $4 = 0
    ; Ended without finishing: antivirus, a crash, or a policy that blocks
    ; scripts (it then ends at once, before any status).
    System::Call 'kernel32::GetExitCodeProcess(p $E7Proc, *i .r6)'
    ${If} $E7Seen != 1
    ${AndIf} $6 <> 0
      ${E7Log} "Getting your PC ready: the check ended at once (code $6); a policy may block PowerShell scripts."
      Call E7NoScript
      WriteINIStr $E7Ini "powershell" "hint" "Your organisation's policy blocks PowerShell scripts on this PC, so the optional extras were not checked. You can finish: the app works without them and tells you what to do when it starts."
    ${Else}
      ${E7Log} "Getting your PC ready: the check stopped before it finished (code $6)."
      StrCpy $E7Stopped 1
      WriteINIStr $E7Ini "run" "state" "done"
      !insertmacro E7_MARK_STOPPED "webview2"
      !insertmacro E7_MARK_STOPPED "powershell"
      !insertmacro E7_MARK_STOPPED "Microsoft.Graph.Authentication"
      !insertmacro E7_MARK_STOPPED "ExchangeOnlineManagement"
    ${EndIf}
    Call E7Finish
  ${ElseIf} $3 == ""
  ${AndIf} $E7Seen != 1
  ${AndIf} $0 > 90
    ; Running, but no status after a minute and a half: say so instead of
    ; waiting the full time.
    ${E7Log} "Getting your PC ready: no status after 90 seconds."
    Call E7NoScript
    WriteINIStr $E7Ini "powershell" "hint" "The check did not start working; your organisation's policy may block PowerShell scripts. You can finish: the app works without the optional extras and checks again when it starts."
    Call E7Finish
  ${ElseIf} $0 > ${E7_TIMEOUT}
    ; Rows still working are not done: never "everything is in place".
    StrCpy $E7TimedOut 1
    Call E7Finish
  ${ElseIf} $0 > ${E7_CAN_LEAVE}
  ${AndIf} $E7CanLeave != 1
    StrCpy $E7CanLeave 1
    ${NSD_SetText} $E7Hint "You can go on: setup keeps working in the background, and the app checks again when it starts."
    GetDlgItem $1 $HWNDPARENT 1
    EnableWindow $1 1
  ${EndIf}
FunctionEnd

Function E7Finish
  ${NSD_KillTimer} E7Tick
  StrCpy $E7Finished 1
  ; One last look at the rows, then the bar is done.
  !insertmacro E7_UPDATE "webview2" $E7G1 $E7D1 $E7P1
  !insertmacro E7_UPDATE "powershell" $E7G2 $E7D2 $E7P2
  !insertmacro E7_UPDATE "Microsoft.Graph.Authentication" $E7G3 $E7D3 $E7P3
  !insertmacro E7_UPDATE "ExchangeOnlineManagement" $E7G4 $E7D4 $E7P4
  SendMessage $E7Bar ${PBM_SETPOS} 1000 0
  StrCpy $E7Failed 0
  StrCpy $E7Optional 0
  StrCpy $E7Blocked 0
  StrCpy $E7Retryable 0
  StrCpy $E7FirstHint ""
  StrCpy $E7NoteHint ""
  !insertmacro E7_COUNT_FAILED "webview2"
  !insertmacro E7_COUNT_FAILED "powershell"
  !insertmacro E7_COUNT_FAILED "Microsoft.Graph.Authentication"
  !insertmacro E7_COUNT_FAILED "ExchangeOnlineManagement"
  GetDlgItem $0 $HWNDPARENT 1038
  ${If} $E7TimedOut = 1
    SetCtlColors $E7Summary ${E7_NOTE} SYSCLR:15
    SendMessage $0 ${WM_SETTEXT} 0 "STR:Still setting up in the background."
    ${NSD_SetText} $E7Summary "Still working in the background."
    ${NSD_SetText} $E7Hint "You can finish now: the check carries on, and the app checks again when it starts."
  ${ElseIf} $E7Stopped = 1
    SetCtlColors $E7Summary ${E7_NOTE} SYSCLR:15
    SendMessage $0 ${WM_SETTEXT} 0 "STR:The app is installed."
    ${NSD_SetText} $E7Summary "The check stopped before it finished."
    ${NSD_SetText} $E7Hint "Something ended it early, for example antivirus. Choose Retry, or finish now: the app checks again when it starts. Open the log for details."
    ShowWindow $E7RetryBtn ${SW_SHOW}
  ${ElseIf} $E7Failed = 0
    SetCtlColors $E7Summary ${E7_OK} SYSCLR:15
    SendMessage $0 ${WM_SETTEXT} 0 "STR:Everything the app needs is in place."
    ${NSD_SetText} $E7Summary "Your PC is ready."
    ${If} $E7Blocked > 0
    ${AndIf} $E7Optional = 0
      ${NSD_SetText} $E7Hint "Your organisation blocks the PowerShell Gallery, so the optional modules were not installed. The app works without them."
    ${ElseIf} $E7NoteHint != ""
      ${NSD_SetText} $E7Hint $E7NoteHint
    ${ElseIf} $E7Optional > 0
      ${NSD_SetText} $E7Hint "Some optional extras were not installed. The app works without them."
    ${EndIf}
    ${If} $E7Retryable = 1
      ShowWindow $E7RetryBtn ${SW_SHOW}
    ${EndIf}
  ${Else}
    SetCtlColors $E7Summary ${E7_BAD} SYSCLR:15
    SendMessage $0 ${WM_SETTEXT} 0 "STR:The app is installed. One thing still needs attention."
    ${NSD_SetText} $E7Summary "The app's window needs WebView2."
    ReadINIStr $1 $E7Ini "webview2" "state"
    ${If} $1 != "failed"
    ${AndIf} $1 != "missing"
      ${NSD_SetText} $E7Summary "Something still needs attention."
    ${EndIf}
    ${If} $E7FirstHint != ""
      ${NSD_SetText} $E7Hint $E7FirstHint
    ${Else}
      ${NSD_SetText} $E7Hint "Choose Retry, or open the log to see why."
    ${EndIf}
    ${If} $E7Retryable = 1
      ShowWindow $E7RetryBtn ${SW_SHOW}
    ${EndIf}
  ${EndIf}
  ; What the page showed, for support.
  ReadINIStr $1 $E7Ini "webview2" "state"
  ReadINIStr $2 $E7Ini "powershell" "state"
  ReadINIStr $3 $E7Ini "Microsoft.Graph.Authentication" "state"
  ReadINIStr $4 $E7Ini "ExchangeOnlineManagement" "state"
  ${E7Log} "Getting your PC ready finished: WebView2 $1, PowerShell 7 $2, Graph module $3, Exchange Online module $4."
  Call E7CloseProc
  GetDlgItem $0 $HWNDPARENT 1
  EnableWindow $0 1
FunctionEnd

Function E7Retry
  Pop $0
  ShowWindow $E7RetryBtn ${SW_HIDE}
  GetDlgItem $0 $HWNDPARENT 1038
  SendMessage $0 ${WM_SETTEXT} 0 "STR:Checking what the app needs, and the optional extras."
  Call E7Launch
FunctionEnd

; The script's log, or the log folder when the script never wrote one.
Function E7OpenLog
  Pop $0
  ${If} ${FileExists} "$LOCALAPPDATA\E7LabHydrator\logs\prerequisites.log"
    ExecShell "open" "$LOCALAPPDATA\E7LabHydrator\logs\prerequisites.log"
  ${Else}
    CreateDirectory "$LOCALAPPDATA\E7LabHydrator\logs"
    ExecShell "open" "$LOCALAPPDATA\E7LabHydrator\logs"
  ${EndIf}
FunctionEnd
