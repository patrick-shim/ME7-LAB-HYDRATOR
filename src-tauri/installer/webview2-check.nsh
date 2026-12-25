; Microsoft ME7 Lab Hydrator: is the WebView2 runtime on this PC?
;
; !insertmacro ME7_WEBVIEW2_VERSION sets $0 to the installed version, or ""
; when it is not installed (also when Edge Update left "0.0.0.0" behind).
; Used by webview2-me7.nsh, the "Getting your PC ready" page and the finish
; page. Needs x64.nsh and LogicLib.nsh.

!ifndef ME7_WEBVIEW2_CHECK_INCLUDED
!define ME7_WEBVIEW2_CHECK_INCLUDED
!define ME7_WEBVIEW2_GUID "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

!macro ME7_WEBVIEW2_VERSION
  ${If} ${RunningX64}
    ReadRegStr $0 HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\${ME7_WEBVIEW2_GUID}" "pv"
  ${Else}
    ReadRegStr $0 HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\${ME7_WEBVIEW2_GUID}" "pv"
  ${EndIf}
  ${If} $0 == ""
  ${OrIf} $0 == "0.0.0.0"
    ReadRegStr $0 HKCU "SOFTWARE\Microsoft\EdgeUpdate\Clients\${ME7_WEBVIEW2_GUID}" "pv"
  ${EndIf}
  ${If} $0 == "0.0.0.0"
    StrCpy $0 ""
  ${EndIf}
!macroend
!endif
