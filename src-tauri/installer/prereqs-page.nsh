; Microsoft ME7 Lab Hydrator: the installer's "Getting your PC ready" page.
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
; ME7_PREREQS_EXTRA adds arguments for the script (the preview build passes
; -CheckOnly).

!include nsDialogs.nsh
!include LogicLib.nsh
!include WinMessages.nsh
!include FileFunc.nsh

!ifndef ME7_PREREQS_EXTRA
  !define ME7_PREREQS_EXTRA ""
!endif
!ifndef SS_ENDELLIPSIS
  !define SS_ENDELLIPSIS 0x4000
!endif
!define ME7_ACCENT 0x1F6BE0
!define ME7_OK 0x0E7A4F
!define ME7_BAD 0xC4314B
!define ME7_NOTE 0x9A5B00 ; amber: an optional item that was not set up
!define ME7_IDLE 0x8796B4
!define ME7_MUTED 0x4F5A70
; Braille spinner frames, ten Unicode code points of four hex digits each.
!define ME7_SPINNER "280B281928392838283C2834282628272807280F"
!define ME7_TIMEOUT 1500 ; seconds before the page stops waiting
!define ME7_CAN_LEAVE 60 ; seconds before Next works while the check still runs

Var ME7Dlg
Var ME7Lang
Var ME7Bar
Var ME7Summary
Var ME7Hint
Var ME7Clock
Var ME7RetryBtn
Var ME7Ini
Var ME7Shell
Var ME7Start
Var ME7Frame
Var ME7Finished
Var ME7TimedOut
Var ME7Stopped
Var ME7CanLeave
Var ME7Proc
Var ME7Shown
Var ME7Seen
Var ME7Units
Var ME7Failed
Var ME7Optional
Var ME7Blocked
Var ME7Retryable
Var ME7FirstHint
Var ME7NoteHint
Var ME7FontName
Var ME7FontGlyph
Var ME7FontStrong
Var ME7G0
Var ME7G1
Var ME7G2
Var ME7G3
Var ME7G4
Var ME7D0
Var ME7D1
Var ME7D2
Var ME7D3
Var ME7D4
Var ME7P1
Var ME7P2
Var ME7P3
Var ME7P4

; One row: status glyph, name, detail (short; the hint below says more).
!macro ME7_ROW Y NAME GLYPH DETAIL
  ${NSD_CreateLabel} 0 ${Y} 12u 12u ""
  Pop ${GLYPH}
  SendMessage ${GLYPH} ${WM_SETFONT} $ME7FontGlyph 1
  SetCtlColors ${GLYPH} ${ME7_IDLE} SYSCLR:15
  ${NSD_CreateLabel} 14u ${Y} 104u 12u "${NAME}"
  Pop $0
  SendMessage $0 ${WM_SETFONT} $ME7FontName 1
  ${NSD_CreateLabel} 120u ${Y} 180u 12u ""
  Pop ${DETAIL}
  ${NSD_AddStyle} ${DETAIL} ${SS_ENDELLIPSIS}
  SetCtlColors ${DETAIL} ${ME7_MUTED} SYSCLR:15
!macroend

; Sets a glyph from a code point (hex, without 0x) in a colour.
!macro ME7_GLYPH HWND CODE COLOUR
  IntFmt $7 "%c" 0x${CODE}
  SetCtlColors ${HWND} ${COLOUR} SYSCLR:15
  ${NSD_SetText} ${HWND} $7
!macroend

; Shows one item from the status file. $9 is the spinner frame; adds the
; item's progress (0 waiting, 1 working, 2 finished) to $ME7Units.
!macro ME7_UPDATE SECTION GLYPH DETAIL PREV
  ReadINIStr $1 $ME7Ini "${SECTION}" state
  ReadINIStr $2 $ME7Ini "${SECTION}" detail
  ${If} $1 == "working"
    IntOp $ME7Units $ME7Units + 1
    SetCtlColors ${GLYPH} ${ME7_ACCENT} SYSCLR:15
    ${NSD_SetText} ${GLYPH} $9
    ${If} ${PREV} != "$1|$2"
      StrCpy ${PREV} "$1|$2"
      SetCtlColors ${DETAIL} ${ME7_ACCENT} SYSCLR:15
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
      IntOp $ME7Units $ME7Units + 2
    ${EndIf}
    ${If} ${PREV} != "$1|$2"
      StrCpy ${PREV} "$1|$2"
      ${If} $1 == "present"
      ${OrIf} $1 == "installed"
        !insertmacro ME7_GLYPH ${GLYPH} 2713 ${ME7_OK}
        SetCtlColors ${DETAIL} ${ME7_MUTED} SYSCLR:15
      ${ElseIf} $1 == "failed"
      ${OrIf} $1 == "missing"
        !insertmacro ME7_GLYPH ${GLYPH} 2715 ${ME7_BAD}
        SetCtlColors ${DETAIL} ${ME7_BAD} SYSCLR:15
      ${ElseIf} $1 == "optional"
      ${OrIf} $1 == "blocked"
        ; Optional and not set up: a note, not a failure.
        !insertmacro ME7_GLYPH ${GLYPH} 24D8 ${ME7_NOTE}
        SetCtlColors ${DETAIL} ${ME7_NOTE} SYSCLR:15
      ${ElseIf} $1 == "skipped"
        !insertmacro ME7_GLYPH ${GLYPH} 2013 ${ME7_IDLE}
        SetCtlColors ${DETAIL} ${ME7_MUTED} SYSCLR:15
      ${Else}
        !insertmacro ME7_GLYPH ${GLYPH} 25CB ${ME7_IDLE}
        SetCtlColors ${DETAIL} ${ME7_IDLE} SYSCLR:15
        StrCpy $2 "$(me7Waiting)"
      ${EndIf}
      ${NSD_SetText} ${DETAIL} $2
    ${EndIf}
  ${EndIf}
!macroend

; Counts one finished item, and keeps the hint of the first one that failed
; ($ME7FirstHint) and of the first optional one that was not set up ($ME7NoteHint).
!macro ME7_COUNT_FAILED SECTION
  ReadINIStr $1 $ME7Ini "${SECTION}" state
  ReadINIStr $2 $ME7Ini "${SECTION}" hint
  ReadINIStr $3 $ME7Ini "${SECTION}" retry
  ${If} $1 == "failed"
  ${OrIf} $1 == "missing"
    IntOp $ME7Failed $ME7Failed + 1
    ${If} $ME7FirstHint == ""
      StrCpy $ME7FirstHint $2
    ${EndIf}
    ${If} $3 != "0"
      StrCpy $ME7Retryable 1
    ${EndIf}
  ${ElseIf} $1 == "optional"
  ${OrIf} $1 == "blocked"
    ${If} $1 == "optional"
      IntOp $ME7Optional $ME7Optional + 1
    ${Else}
      IntOp $ME7Blocked $ME7Blocked + 1
    ${EndIf}
    ${If} $ME7NoteHint == ""
      StrCpy $ME7NoteHint $2
    ${EndIf}
    ${If} $3 == "1"
      StrCpy $ME7Retryable 1
    ${EndIf}
  ${EndIf}
!macroend

; A row still waiting or working when the check stopped: not finished.
!macro ME7_MARK_STOPPED SECTION
  ReadINIStr $1 $ME7Ini "${SECTION}" state
  ${If} $1 == ""
  ${OrIf} $1 == "waiting"
  ${OrIf} $1 == "working"
    WriteINIStr $ME7Ini "${SECTION}" "state" "failed"
    WriteINIStr $ME7Ini "${SECTION}" "detail" "$(me7NotFinished)"
    WriteINIStr $ME7Ini "${SECTION}" "hint" ""
  ${EndIf}
!macroend

Function ME7PrereqsPageCreate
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

  !insertmacro MUI_HEADER_TEXT "$(me7PrereqsTitle)" "$(me7PrereqsChecking)"
  nsDialogs::Create 1018
  Pop $ME7Dlg
  ${If} $ME7Dlg == error
    Abort
  ${EndIf}

  CreateFont $ME7FontName "Segoe UI" 8 600
  CreateFont $ME7FontGlyph "Segoe UI Symbol" 11 400
  CreateFont $ME7FontStrong "Segoe UI" 9 700

  ${NSD_CreateLabel} 0 0 100% 22u "$(me7PrereqsIntro)"
  Pop $0

  !insertmacro ME7_ROW 25u "$(me7RowAppFiles)" $ME7G0 $ME7D0
  !insertmacro ME7_ROW 38u "$(me7RowWebView2)" $ME7G1 $ME7D1
  !insertmacro ME7_ROW 51u "$(me7RowPwsh)" $ME7G2 $ME7D2
  !insertmacro ME7_ROW 64u "$(me7RowGraph)" $ME7G3 $ME7D3
  !insertmacro ME7_ROW 77u "$(me7RowExo)" $ME7G4 $ME7D4
  !insertmacro ME7_GLYPH $ME7G0 2713 ${ME7_OK}
  ${NSD_SetText} $ME7D0 "$(me7Installed)"

  ${NSD_CreateProgressBar} 0 92u 100% 8u ""
  Pop $ME7Bar
  SendMessage $ME7Bar ${PBM_SETRANGE32} 0 1000

  ; The headline, then three lines for the reason and what to do.
  ${NSD_CreateLabel} 0 103u 76% 12u ""
  Pop $ME7Summary
  SendMessage $ME7Summary ${WM_SETFONT} $ME7FontStrong 1
  SetCtlColors $ME7Summary SYSCLR:18 SYSCLR:15
  ${NSD_CreateLabel} 0 115u 76% 25u ""
  Pop $ME7Hint
  SetCtlColors $ME7Hint ${ME7_MUTED} SYSCLR:15
  ${NSD_CreateLabel} 78% 103u 22% 12u ""
  Pop $ME7Clock
  ${NSD_AddStyle} $ME7Clock ${SS_RIGHT}
  SetCtlColors $ME7Clock ${ME7_MUTED} SYSCLR:15

  ${NSD_CreateButton} 78% 115u 22% 14u "$(me7Retry)"
  Pop $ME7RetryBtn
  ${NSD_OnClick} $ME7RetryBtn ME7Retry
  ShowWindow $ME7RetryBtn ${SW_HIDE}
  ${NSD_CreateLink} 78% 131u 22% 9u "$(me7OpenLog)"
  Pop $0
  ${NSD_AddStyle} $0 ${SS_RIGHT}
  ${NSD_OnClick} $0 ME7OpenLog

  ; No way back to the file copy.
  GetDlgItem $0 $HWNDPARENT 3
  ShowWindow $0 ${SW_HIDE}

  Call ME7Launch
  nsDialogs::Show
FunctionEnd

; Next waits for the check, but only for a minute: after that the check
; carries on in the background (its own process) and the app checks again
; when it starts.
Function ME7PrereqsPageLeave
  ${If} $ME7Finished != 1
  ${AndIf} $ME7CanLeave != 1
    Abort
  ${EndIf}
  ${NSD_KillTimer} ME7Tick
  ${If} $ME7Finished != 1
    ${ME7Log} "Getting your PC ready: left while the check was still running (it carries on in the background)."
  ${EndIf}
  Call ME7CloseProc
FunctionEnd

Function ME7CloseProc
  ${If} $ME7Proc != ""
  ${AndIf} $ME7Proc != 0
    System::Call 'kernel32::CloseHandle(p $ME7Proc)'
  ${EndIf}
  StrCpy $ME7Proc 0
FunctionEnd

; Starts prereqs.ps1 in the background and the timer that follows it.
Function ME7Launch
  StrCpy $ME7Finished 0
  StrCpy $ME7TimedOut 0
  StrCpy $ME7Stopped 0
  StrCpy $ME7CanLeave 0
  StrCpy $ME7Shown 0
  StrCpy $ME7Seen 0
  StrCpy $ME7P1 ""
  StrCpy $ME7P2 ""
  StrCpy $ME7P3 ""
  StrCpy $ME7P4 ""
  GetDlgItem $0 $HWNDPARENT 1
  EnableWindow $0 0
  ShowWindow $ME7Bar ${SW_SHOW}
  SetCtlColors $ME7Summary SYSCLR:18 SYSCLR:15
  ${NSD_SetText} $ME7Summary "$(me7Working)"
  ${NSD_SetText} $ME7Hint ""
  SendMessage $ME7Bar ${PBM_SETPOS} 0 0

  StrCpy $ME7Ini "$PLUGINSDIR\me7-prereqs.ini"
  Delete $ME7Ini
  ; 64-bit Windows PowerShell where there is one (this installer is 32-bit).
  StrCpy $ME7Shell "$WINDIR\System32\WindowsPowerShell\v1.0\powershell.exe"
  ${If} ${FileExists} "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
    StrCpy $ME7Shell "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
  ${EndIf}
  System::Call 'kernel32::GetTickCount() i .r0'
  StrCpy $ME7Start $0
  ; Lets the administrator prompt for PowerShell 7 come to the front.
  System::Call 'user32::AllowSetForegroundWindow(i -1)'

  ; The rows' details and hints in the installer's language (prereqs-text.json).
  ; Windows language ids (Korean 1042, Japanese 1041): this file is included
  ; before the language files define LANG_KOREAN and LANG_JAPANESE, so those
  ; names were not expanded here (makensis warning 6000) and every row was in
  ; English.
  StrCpy $ME7Lang "en"
  ${If} $LANGUAGE = 1042
    StrCpy $ME7Lang "ko"
  ${ElseIf} $LANGUAGE = 1041
    StrCpy $ME7Lang "ja"
  ${EndIf}
  ; CreateProcess with CREATE_NO_WINDOW (0x08000000): a console with no
  ; window, so no terminal window ever appears (Windows Terminal ignores a
  ; hidden window style), and a process handle the page can watch.
  Call ME7CloseProc
  StrCpy $5 '"$ME7Shell" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\prereqs.ps1" -StatusFile "$ME7Ini" -Lang $ME7Lang ${ME7_PREREQS_EXTRA}'
  System::Call '*(&l4, p, p, p, i, i, i, i, i, i, i, i, &i2, &i2, p, p, p, p) p .r1'
  System::Call '*(p, p, i, i) p .r2'
  System::Call 'kernel32::CreateProcessW(p 0, w r5, p 0, p 0, i 0, i 0x08000000, p 0, p 0, p r1, p r2) i .r0 ?e'
  Pop $6
  ${If} $0 <> 0
    System::Call '*$2(p .r3, p .r4)'
    StrCpy $ME7Proc $3
    System::Call 'kernel32::CloseHandle(p r4)'
    ${ME7Log} "Getting your PC ready: the check started."
  ${Else}
    ; Windows PowerShell could not start at all (removed, or blocked by
    ; AppLocker or WDAC). WebView2 is read from the registry instead.
    ${ME7Log} "Getting your PC ready: Windows PowerShell did not start (error $6)."
    Call ME7NoScript
    WriteINIStr $ME7Ini "powershell" "detail" "$(me7PwshNoStart)"
    WriteINIStr $ME7Ini "powershell" "hint" "$(me7HintNoPwsh)"
  ${EndIf}
  System::Free $1
  System::Free $2
  ${NSD_CreateTimer} ME7Tick 120
FunctionEnd

; The check could not run: the WebView2 row comes from the registry, the
; optional rows are notes, and the run is done.
Function ME7NoScript
  WriteINIStr $ME7Ini "run" "state" "done"
  !insertmacro ME7_WEBVIEW2_VERSION
  ${If} $0 != ""
    WriteINIStr $ME7Ini "webview2" "state" "present"
    WriteINIStr $ME7Ini "webview2" "detail" "$(me7AlreadyThere)$0"
  ${Else}
    WriteINIStr $ME7Ini "webview2" "state" "failed"
    WriteINIStr $ME7Ini "webview2" "detail" "$(me7WebView2Missing)"
    WriteINIStr $ME7Ini "webview2" "retry" "0"
    WriteINIStr $ME7Ini "webview2" "hint" "$(me7HintWebView2)"
  ${EndIf}
  WriteINIStr $ME7Ini "powershell" "state" "optional"
  WriteINIStr $ME7Ini "powershell" "detail" "$(me7NotChecked)"
  WriteINIStr $ME7Ini "powershell" "retry" "0"
  WriteINIStr $ME7Ini "Microsoft.Graph.Authentication" "state" "optional"
  WriteINIStr $ME7Ini "Microsoft.Graph.Authentication" "detail" "$(me7NotChecked)"
  WriteINIStr $ME7Ini "ExchangeOnlineManagement" "state" "optional"
  WriteINIStr $ME7Ini "ExchangeOnlineManagement" "detail" "$(me7NotChecked)"
FunctionEnd

Function ME7Tick
  ; Spinner frame.
  IntOp $ME7Frame $ME7Frame + 1
  IntOp $ME7Frame $ME7Frame % 10
  IntOp $0 $ME7Frame * 4
  StrCpy $1 "${ME7_SPINNER}" 4 $0
  IntFmt $9 "%c" 0x$1

  StrCpy $ME7Units 2 ; the app files
  !insertmacro ME7_UPDATE "webview2" $ME7G1 $ME7D1 $ME7P1
  !insertmacro ME7_UPDATE "powershell" $ME7G2 $ME7D2 $ME7P2
  !insertmacro ME7_UPDATE "Microsoft.Graph.Authentication" $ME7G3 $ME7D3 $ME7P3
  !insertmacro ME7_UPDATE "ExchangeOnlineManagement" $ME7G4 $ME7D4 $ME7P4

  ; The bar eases towards the work done (10 units in all).
  IntOp $0 $ME7Units * 100
  IntOp $1 $0 - $ME7Shown
  IntOp $1 $1 / 5
  ${If} $1 < 1
  ${AndIf} $ME7Shown < $0
    StrCpy $1 1
  ${EndIf}
  IntOp $ME7Shown $ME7Shown + $1
  SendMessage $ME7Bar ${PBM_SETPOS} $ME7Shown 0

  ; Time taken.
  System::Call 'kernel32::GetTickCount() i .r0'
  IntOp $0 $0 - $ME7Start
  IntOp $0 $0 / 1000
  IntOp $1 $0 / 60
  IntOp $2 $0 % 60
  IntFmt $2 "%02d" $2
  ${NSD_SetText} $ME7Clock "$1:$2"

  ReadINIStr $3 $ME7Ini "run" "state"
  ; Once the script has written its status, a moment without the file (it
  ; is rewritten on every step) is not a script that never started.
  ${If} $3 != ""
    StrCpy $ME7Seen 1
  ${EndIf}
  ; Has the script's process ended?
  StrCpy $4 258 ; WAIT_TIMEOUT: still running
  ${If} $ME7Proc != 0
    System::Call 'kernel32::WaitForSingleObject(p $ME7Proc, i 0) i .r4'
  ${EndIf}
  ${If} $4 = 0
    ; It may have written "done" just before it ended.
    ReadINIStr $3 $ME7Ini "run" "state"
  ${EndIf}

  ${If} $3 == "done"
    Call ME7Finish
  ${ElseIf} $4 = 0
    ; Ended without finishing: antivirus, a crash, or a policy that blocks
    ; scripts (it then ends at once, before any status).
    System::Call 'kernel32::GetExitCodeProcess(p $ME7Proc, *i .r6)'
    ${If} $ME7Seen != 1
    ${AndIf} $6 <> 0
      ${ME7Log} "Getting your PC ready: the check ended at once (code $6); a policy may block PowerShell scripts."
      Call ME7NoScript
      WriteINIStr $ME7Ini "powershell" "hint" "$(me7HintPolicy)"
    ${Else}
      ${ME7Log} "Getting your PC ready: the check stopped before it finished (code $6)."
      StrCpy $ME7Stopped 1
      WriteINIStr $ME7Ini "run" "state" "done"
      !insertmacro ME7_MARK_STOPPED "webview2"
      !insertmacro ME7_MARK_STOPPED "powershell"
      !insertmacro ME7_MARK_STOPPED "Microsoft.Graph.Authentication"
      !insertmacro ME7_MARK_STOPPED "ExchangeOnlineManagement"
    ${EndIf}
    Call ME7Finish
  ${ElseIf} $3 == ""
  ${AndIf} $ME7Seen != 1
  ${AndIf} $0 > 90
    ; Running, but no status after a minute and a half: say so instead of
    ; waiting the full time.
    ${ME7Log} "Getting your PC ready: no status after 90 seconds."
    Call ME7NoScript
    WriteINIStr $ME7Ini "powershell" "hint" "$(me7HintNoStatus)"
    Call ME7Finish
  ${ElseIf} $0 > ${ME7_TIMEOUT}
    ; Rows still working are not done: never "everything is in place".
    StrCpy $ME7TimedOut 1
    Call ME7Finish
  ${ElseIf} $0 > ${ME7_CAN_LEAVE}
  ${AndIf} $ME7CanLeave != 1
    StrCpy $ME7CanLeave 1
    ${NSD_SetText} $ME7Hint "$(me7HintCanGo)"
    GetDlgItem $1 $HWNDPARENT 1
    EnableWindow $1 1
  ${EndIf}
FunctionEnd

Function ME7Finish
  ${NSD_KillTimer} ME7Tick
  StrCpy $ME7Finished 1
  ; One last look at the rows, then the bar is done.
  !insertmacro ME7_UPDATE "webview2" $ME7G1 $ME7D1 $ME7P1
  !insertmacro ME7_UPDATE "powershell" $ME7G2 $ME7D2 $ME7P2
  !insertmacro ME7_UPDATE "Microsoft.Graph.Authentication" $ME7G3 $ME7D3 $ME7P3
  !insertmacro ME7_UPDATE "ExchangeOnlineManagement" $ME7G4 $ME7D4 $ME7P4
  SendMessage $ME7Bar ${PBM_SETPOS} 1000 0
  StrCpy $ME7Failed 0
  StrCpy $ME7Optional 0
  StrCpy $ME7Blocked 0
  StrCpy $ME7Retryable 0
  StrCpy $ME7FirstHint ""
  StrCpy $ME7NoteHint ""
  !insertmacro ME7_COUNT_FAILED "webview2"
  !insertmacro ME7_COUNT_FAILED "powershell"
  !insertmacro ME7_COUNT_FAILED "Microsoft.Graph.Authentication"
  !insertmacro ME7_COUNT_FAILED "ExchangeOnlineManagement"
  GetDlgItem $0 $HWNDPARENT 1038
  ${If} $ME7TimedOut = 1
    SetCtlColors $ME7Summary ${ME7_NOTE} SYSCLR:15
    SendMessage $0 ${WM_SETTEXT} 0 "STR:$(me7StillBackground)"
    ${NSD_SetText} $ME7Summary "$(me7StillWorking)"
    ${NSD_SetText} $ME7Hint "$(me7HintFinishNow)"
  ${ElseIf} $ME7Stopped = 1
    SetCtlColors $ME7Summary ${ME7_NOTE} SYSCLR:15
    SendMessage $0 ${WM_SETTEXT} 0 "STR:$(me7AppInstalled)"
    ${NSD_SetText} $ME7Summary "$(me7CheckStopped)"
    ${NSD_SetText} $ME7Hint "$(me7HintStopped)"
    ShowWindow $ME7RetryBtn ${SW_SHOW}
  ${ElseIf} $ME7Failed = 0
    SetCtlColors $ME7Summary ${ME7_OK} SYSCLR:15
    SendMessage $0 ${WM_SETTEXT} 0 "STR:$(me7AllInPlace)"
    ${NSD_SetText} $ME7Summary "$(me7PcReady)"
    ${If} $ME7Blocked > 0
    ${AndIf} $ME7Optional = 0
      ${NSD_SetText} $ME7Hint "$(me7HintGalleryBlocked)"
    ${ElseIf} $ME7NoteHint != ""
      ${NSD_SetText} $ME7Hint $ME7NoteHint
    ${ElseIf} $ME7Optional > 0
      ${NSD_SetText} $ME7Hint "$(me7HintSomeOptional)"
    ${EndIf}
    ${If} $ME7Retryable = 1
      ShowWindow $ME7RetryBtn ${SW_SHOW}
    ${EndIf}
  ${Else}
    SetCtlColors $ME7Summary ${ME7_BAD} SYSCLR:15
    SendMessage $0 ${WM_SETTEXT} 0 "STR:$(me7NeedsAttention)"
    ${NSD_SetText} $ME7Summary "$(me7NeedsWebView2)"
    ReadINIStr $1 $ME7Ini "webview2" "state"
    ${If} $1 != "failed"
    ${AndIf} $1 != "missing"
      ${NSD_SetText} $ME7Summary "$(me7SomethingNeeds)"
    ${EndIf}
    ${If} $ME7FirstHint != ""
      ${NSD_SetText} $ME7Hint $ME7FirstHint
    ${Else}
      ${NSD_SetText} $ME7Hint "$(me7HintRetryOrLog)"
    ${EndIf}
    ${If} $ME7Retryable = 1
      ShowWindow $ME7RetryBtn ${SW_SHOW}
    ${EndIf}
  ${EndIf}
  ; What the page showed, for support.
  ReadINIStr $1 $ME7Ini "webview2" "state"
  ReadINIStr $2 $ME7Ini "powershell" "state"
  ReadINIStr $3 $ME7Ini "Microsoft.Graph.Authentication" "state"
  ReadINIStr $4 $ME7Ini "ExchangeOnlineManagement" "state"
  ${ME7Log} "Getting your PC ready finished: WebView2 $1, PowerShell 7 $2, Graph module $3, Exchange Online module $4."
  Call ME7CloseProc
  GetDlgItem $0 $HWNDPARENT 1
  EnableWindow $0 1
FunctionEnd

Function ME7Retry
  Pop $0
  ShowWindow $ME7RetryBtn ${SW_HIDE}
  GetDlgItem $0 $HWNDPARENT 1038
  SendMessage $0 ${WM_SETTEXT} 0 "STR:$(me7PrereqsChecking)"
  Call ME7Launch
FunctionEnd

; The script's log, or the log folder when the script never wrote one.
Function ME7OpenLog
  Pop $0
  ${If} ${FileExists} "$LOCALAPPDATA\ME7LabHydrator\logs\prerequisites.log"
    ExecShell "open" "$LOCALAPPDATA\ME7LabHydrator\logs\prerequisites.log"
  ${Else}
    CreateDirectory "$LOCALAPPDATA\ME7LabHydrator\logs"
    ExecShell "open" "$LOCALAPPDATA\ME7LabHydrator\logs"
  ${EndIf}
FunctionEnd
