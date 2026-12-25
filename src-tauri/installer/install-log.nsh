; Microsoft ME7 Lab Hydrator: the installer's own log.
;
; %LOCALAPPDATA%\ME7LabHydrator\logs\install.log (UTF-16, for Notepad), next to
; prerequisites.log. Both the two-chip wrapper and the setup it starts write
; to it, so support can see what happened when an install did not work: the
; command line, the chip, WebView2, exit codes, and in an install someone
; watches the whole details list. Over 512 KB the old log becomes install.1.log.
;
;   ${ME7Log} "text"     one line with the date and time
;   Call ME7LogDetails    the installer page's details list (only while the
;                        install page is showing: at the end of a section, or
;                        in .onInstFailed)

!include LogicLib.nsh
!include FileFunc.nsh

!ifndef LVM_GETITEMCOUNT
  !define LVM_GETITEMCOUNT 0x1004
!endif
!ifndef LVM_GETITEMTEXTW
  !define LVM_GETITEMTEXTW 0x1073
!endif
!define ME7_LOG_DIR "$LOCALAPPDATA\ME7LabHydrator\logs"
!define ME7_LOG_FILE "$LOCALAPPDATA\ME7LabHydrator\logs\install.log"

!macro ME7_LOG_LINE TEXT
  Push `${TEXT}`
  Call ME7LogLine
!macroend
!define ME7Log `!insertmacro ME7_LOG_LINE`

; Opens install.log for appending into $R1 ("" when it cannot be opened).
Function ME7LogOpen
  CreateDirectory "${ME7_LOG_DIR}"
  ClearErrors
  FileOpen $R1 "${ME7_LOG_FILE}" a
  ${If} ${Errors}
    StrCpy $R1 ""
    Return
  ${EndIf}
  FileSeek $R1 0 END $R2
  ${If} $R2 > 524288
    FileClose $R1
    Delete "${ME7_LOG_DIR}\install.1.log"
    Rename "${ME7_LOG_FILE}" "${ME7_LOG_DIR}\install.1.log"
    ClearErrors
    FileOpen $R1 "${ME7_LOG_FILE}" w
    ${If} ${Errors}
      StrCpy $R1 ""
      Return
    ${EndIf}
    StrCpy $R2 0
  ${EndIf}
  ${If} $R2 = 0
    FileWriteWord $R1 0xFEFF ; byte order mark: Notepad reads it as Unicode
  ${EndIf}
FunctionEnd

Function ME7LogLine
  Exch $R0
  Push $R1
  Push $R2
  Push $R3
  Push $R4
  Push $R5
  Push $R6
  Push $R7
  Push $R8
  Call ME7LogOpen
  ${If} $R1 != ""
    ${GetTime} "" "L" $R2 $R3 $R4 $R5 $R6 $R7 $R8
    FileWriteUTF16LE $R1 "$R4-$R3-$R2 $R6:$R7:$R8  $R0$\r$\n"
    FileClose $R1
  ${EndIf}
  Pop $R8
  Pop $R7
  Pop $R6
  Pop $R5
  Pop $R4
  Pop $R3
  Pop $R2
  Pop $R1
  Pop $R0
FunctionEnd

; The details list of the install page, line by line.
Function ME7LogDetails
  Push $0
  Push $1
  Push $2
  Push $3
  Push $4
  Push $R1
  Push $R2
  FindWindow $0 "#32770" "" $HWNDPARENT
  ${If} $0 <> 0
    GetDlgItem $0 $0 1016
  ${EndIf}
  ${If} $0 <> 0
    SendMessage $0 ${LVM_GETITEMCOUNT} 0 0 $4
    ${If} $4 > 0
      Call ME7LogOpen
      ${If} $R1 != ""
        FileWriteUTF16LE $R1 "  Details:$\r$\n"
        System::Call '*(&w${NSIS_MAX_STRLEN})p.r3'
        System::Call '*(i 0, i 0, i 0, i 0, i 0, p r3, i ${NSIS_MAX_STRLEN}, i 0, p 0)p.r1'
        StrCpy $2 0
        ${DoWhile} $2 < $4
          System::Call 'user32::SendMessageW(p r0, i ${LVM_GETITEMTEXTW}, p r2, p r1)'
          System::Call '*$3(&w${NSIS_MAX_STRLEN} .R2)'
          FileWriteUTF16LE $R1 "    $R2$\r$\n"
          IntOp $2 $2 + 1
        ${Loop}
        System::Free $1
        System::Free $3
        FileClose $R1
      ${EndIf}
    ${EndIf}
  ${EndIf}
  Pop $R2
  Pop $R1
  Pop $4
  Pop $3
  Pop $2
  Pop $1
  Pop $0
FunctionEnd
