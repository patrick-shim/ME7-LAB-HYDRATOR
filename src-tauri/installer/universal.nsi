; E7 Lab Hydrator: one Windows installer for Intel/AMD (x64) and ARM PCs.
;
; A wrapper with no pages of its own. It carries both setup programs the
; release builds (Tauri's installer for x64 and for ARM64), checks which
; processor this PC has, and runs the matching one with the same command line
; (/S, /P, /D=... and the rest pass through unchanged). The person sees that
; installer's pages, and its exit code is this program's exit code. Nothing is
; downloaded.
;
; makensis /DVERSION=1.0.3 /DX64_SETUP=<x64 setup.exe> /DARM64_SETUP=<arm64 setup.exe>
;          /DOUTFILE=<E7-Lab-Hydrator-1.0.3-windows-setup.exe> universal.nsi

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
  !define OUTFILE "E7-Lab-Hydrator-${VERSION}-windows-setup.exe"
!endif
!ifndef ICON
  !define ICON "..\icons\icon.ico" ; makensis runs from this folder
!endif

Name "E7 Lab Hydrator ${VERSION}"
OutFile "${OUTFILE}"
Icon "${ICON}"
SilentInstall silent
RequestExecutionLevel user
SetCompressor /SOLID lzma
ManifestDPIAware true
; install.log, which the setup it starts writes to as well (after
; SetCompressor: the file holds functions).
!include "install-log.nsh"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "E7 Lab Hydrator"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "E7 Lab Hydrator Setup (x64 and ARM64)"
VIAddVersionKey "CompanyName" "Patrick Shim"
VIAddVersionKey "LegalCopyright" "Copyright (c) 2026 Patrick Shim"

; Not a second copy: while Windows Security checks a new download nothing
; shows for up to a minute, and a second double-click would start a second
; setup. A silent one waits for the first instead.
Function .onInit
  System::Call 'kernel32::CreateMutexW(p 0, i 1, w "E7LabHydratorSetupWrapper") p .r0 ?e'
  Pop $1
  ${If} $1 = 183
    ${GetParameters} $2
    ClearErrors
    ${GetOptions} $2 "/S" $3
    ${If} ${Errors}
      MessageBox MB_OK|MB_ICONINFORMATION "E7 Lab Hydrator setup is already starting. Wait for its window: it can take up to a minute while Windows Security checks it."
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
    Banner::show /NOUNLOAD "Starting E7 Lab Hydrator setup..."
  ${EndIf}
  ${If} ${IsNativeARM64}
    StrCpy $R4 "arm64"
    File "/oname=$PLUGINSDIR\E7-Lab-Hydrator-setup.exe" "${ARM64_SETUP}"
  ${ElseIf} ${IsNativeAMD64}
    StrCpy $R4 "x64"
    File "/oname=$PLUGINSDIR\E7-Lab-Hydrator-setup.exe" "${X64_SETUP}"
  ${Else}
    ${If} $R3 = 0
      Banner::destroy
    ${EndIf}
    ${E7Log} "Two-chip setup ${VERSION}: this PC is neither x64 nor ARM64; nothing installed."
    ; 32-bit Windows, or a processor this app is not built for. Said unless
    ; the install was asked to be silent.
    ${If} $R3 = 0
      MessageBox MB_OK|MB_ICONSTOP "E7 Lab Hydrator needs 64-bit Windows on an Intel, AMD or ARM processor."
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
  ${E7Log} "Two-chip setup ${VERSION}: starting the $R4 setup. Arguments: $R0"
  ${If} $R3 = 0
    Banner::destroy
  ${EndIf}
  ClearErrors
  ExecWait '"$PLUGINSDIR\E7-Lab-Hydrator-setup.exe" $R0' $R1
  ${If} ${Errors}
    ; For example antivirus removed the setup it had just unpacked.
    ${E7Log} "Two-chip setup ${VERSION}: the $R4 setup could not start (antivirus may have removed it)."
    ${If} $R3 = 0
      MessageBox MB_OK|MB_ICONSTOP "The setup for this processor could not start. Your antivirus may have stopped it.$\r$\n$\r$\nDownload the setup for your processor instead from the release page: E7-Lab-Hydrator-windows-x64-setup.exe (Intel or AMD) or E7-Lab-Hydrator-windows-arm64-setup.exe (ARM).$\r$\n$\r$\nNot sure which? Settings > System > About > System type says $\"x64-based processor$\" (choose x64) or $\"ARM-based processor$\" (choose arm64)."
    ${EndIf}
    SetErrorLevel 2
  ${Else}
    ${E7Log} "Two-chip setup ${VERSION}: the $R4 setup ended with code $R1."
    SetErrorLevel $R1
  ${EndIf}
SectionEnd
