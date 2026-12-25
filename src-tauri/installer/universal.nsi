; Microsoft ME7 Lab Hydrator: one Windows installer for Intel/AMD (x64) and ARM PCs.
;
; A wrapper with no pages of its own. It carries both setup programs the
; release builds (Tauri's installer for x64 and for ARM64), checks which
; processor this PC has, and runs the matching one with the same command line
; (/S, /P, /D=... and the rest pass through unchanged). The person sees that
; installer's pages, and its exit code is this program's exit code. Nothing is
; downloaded.
;
; makensis /DVERSION=1.0.3 /DX64_SETUP=<x64 setup.exe> /DARM64_SETUP=<arm64 setup.exe>
;          /DOUTFILE=<ME7-Lab-Hydrator-1.0.3-windows-setup.exe> universal.nsi

Unicode true
!include LogicLib.nsh
!include FileFunc.nsh
!include x64.nsh

!ifndef VERSION
  !error "Pass /DVERSION=x.y.z"
!endif
!ifndef X64_SETUP
  !error "Pass /DX64_SETUP=path to the x64 setup.exe"
!endif
!ifndef ARM64_SETUP
  !error "Pass /DARM64_SETUP=path to the ARM64 setup.exe"
!endif
!ifndef OUTFILE
  !define OUTFILE "ME7-Lab-Hydrator-${VERSION}-windows-setup.exe"
!endif
!ifndef ICON
  !define ICON "..\icons\icon.ico" ; makensis runs from this folder
!endif

Name "Microsoft ME7 Lab Hydrator ${VERSION}"
OutFile "${OUTFILE}"
Icon "${ICON}"
SilentInstall silent
RequestExecutionLevel user
SetCompressor /SOLID lzma
ManifestDPIAware true
; install.log, which the setup it starts writes to as well (after
; SetCompressor: the file holds functions).
!include "install-log.nsh"
!include "universal-lang.nsh"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Microsoft ME7 Lab Hydrator"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "Microsoft ME7 Lab Hydrator Setup (x64 and ARM64)"
VIAddVersionKey "CompanyName" "Patrick Shim"
VIAddVersionKey "LegalCopyright" "Copyright (c) 2026 Patrick Shim"

; Not a second copy: while Windows Security checks a new download nothing
; shows for up to a minute, and a second double-click would start a second
; setup. A silent one waits for the first instead.
Function .onInit
  System::Call 'kernel32::CreateMutexW(p 0, i 1, w "ME7LabHydratorSetupWrapper") p .r0 ?e'
  Pop $1
  ${If} $1 = 183
    ${GetParameters} $2
    ; A silent (/S) or passive (/P) run waits; only one you clicked says so.
    StrCpy $4 "interactive"
    ClearErrors
    ${GetOptions} $2 "/S" $3
    ${IfNot} ${Errors}
      StrCpy $4 "quiet"
    ${EndIf}
    ClearErrors
    ${GetOptions} $2 "/P" $3
    ${IfNot} ${Errors}
      StrCpy $4 "quiet"
    ${EndIf}
    ${If} $4 == "interactive"
      MessageBox MB_OK|MB_ICONINFORMATION "$(me7uAlready)"
      SetErrorLevel 7
      Abort
    ${EndIf}
    System::Call 'kernel32::WaitForSingleObject(p r0, i 300000) i .r2'
  ${EndIf}
FunctionEnd

Section
  ${GetParameters} $R0
  InitPluginsDir
  ClearErrors
  ${GetOptions} $R0 "/S" $R2
  ${If} ${Errors}
    StrCpy $R3 0
  ${Else}
    StrCpy $R3 1 ; silent: no banner, no message boxes
  ${EndIf}
  ${If} $R3 = 0
    Banner::show /NOUNLOAD "$(me7uStarting)"
  ${EndIf}
  ${If} ${IsNativeARM64}
    StrCpy $R4 "arm64"
    File "/oname=$PLUGINSDIR\ME7-Lab-Hydrator-setup.exe" "${ARM64_SETUP}"
  ${ElseIf} ${IsNativeAMD64}
    StrCpy $R4 "x64"
    File "/oname=$PLUGINSDIR\ME7-Lab-Hydrator-setup.exe" "${X64_SETUP}"
  ${Else}
    ${If} $R3 = 0
      Banner::destroy
    ${EndIf}
    ${ME7Log} "Two-chip setup ${VERSION}: this PC is neither x64 nor ARM64; nothing installed."
    ; 32-bit Windows, or a processor this app is not built for. Said unless
    ; the install was asked to be silent.
    ${If} $R3 = 0
      MessageBox MB_OK|MB_ICONSTOP "$(me7uNot64)"
    ${EndIf}
    SetErrorLevel 1
    Quit
  ${EndIf}
  ; The matching installer, with this command line as it was given. NSIS takes
  ; /D=<folder> off the command line and puts it in $INSTDIR (this wrapper sets
  ; no folder of its own), so it goes back on, last and unquoted as NSIS wants.
  ${If} $INSTDIR != ""
    StrCpy $R0 "$R0 /D=$INSTDIR"
  ${EndIf}
  ${ME7Log} "Two-chip setup ${VERSION}: starting the $R4 setup. Arguments: $R0"
  ${If} $R3 = 0
    Banner::destroy
  ${EndIf}
  ClearErrors
  ExecWait '"$PLUGINSDIR\ME7-Lab-Hydrator-setup.exe" $R0' $R1
  ${If} ${Errors}
    ; For example antivirus removed the setup it had just unpacked.
    ${ME7Log} "Two-chip setup ${VERSION}: the $R4 setup could not start (antivirus may have removed it)."
    ${If} $R3 = 0
      MessageBox MB_OK|MB_ICONSTOP "$(me7uNoStart)"
    ${EndIf}
    SetErrorLevel 2
  ${Else}
    ${ME7Log} "Two-chip setup ${VERSION}: the $R4 setup ended with code $R1."
    SetErrorLevel $R1
  ${EndIf}
SectionEnd
