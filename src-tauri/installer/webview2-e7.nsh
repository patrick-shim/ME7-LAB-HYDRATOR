; E7 Lab Hydrator: installs the WebView2 runtime the app's window uses.
;
; A copy of Tauri's webview2.nsh (tauri-bundler 2.11) with one change: a
; WebView2 that cannot be downloaded or installed never stops the install.
; Tauri's own file calls Abort there, so nothing at all was installed and the
; person only saw "Installation Aborted". Here the app's files install anyway,
; $E7WebView2Failed is set, and "Getting your PC ready" tries again with
; Windows' own networking (system proxy and PAC file) and shows the reason and
; what to do on its WebView2 row. The finish page then does not start the app.
;
; The release uses embedBootstrapper (tauri.conf.json): Microsoft's small
; bootstrapper is inside the setup, so nothing is downloaded with NSIS's own
; downloader (HTTP only, no proxy sign-in, no PAC file).
;
; Sections run in the order they are declared, so this file has to be
; included above `Section Install`.

!define WEBVIEW2APPGUID "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

; Version of the installed runtime, empty if it is not installed
Var Webview2Version

; Values the `webview2DownloadError` and `webview2InstallError` language
; strings interpolate, declared whatever the install mode (NSIS prints the
; variable name when a language string uses a variable the build never declares)
Var Webview2DownloadResult
Var Webview2InstallExitCode

; 1 when WebView2 is missing and could not be installed here.
Var E7WebView2Failed

!if "${INSTALLWEBVIEW2MODE}" != ""
  ; Path of the bootstrapper or offline installer to run
  Var Webview2InstallerPath
!endif

!if "${MINIMUMWEBVIEW2VERSION}" != ""
  Var Webview2VersionCompare
  Var EdgeUpdatePath
!endif

!include "${TAURIDIR}\installer\webview2-check.nsh"

Section WebView2
  StrCpy $Webview2DownloadResult ""
  StrCpy $Webview2InstallExitCode ""
  StrCpy $E7WebView2Failed 0

  !insertmacro E7_WEBVIEW2_VERSION
  StrCpy $Webview2Version $0

  ${If} $Webview2Version == ""
    ; Not on this PC. An app update skips this: the app already runs here.
    ${If} $UpdateMode <> 1
      !if "${INSTALLWEBVIEW2MODE}" == "downloadBootstrapper"
        Delete "$TEMP\MicrosoftEdgeWebview2Setup.exe"
        DetailPrint "$(webview2Downloading)"
        NSISdl::download "https://go.microsoft.com/fwlink/p/?LinkId=2124703" "$TEMP\MicrosoftEdgeWebview2Setup.exe"
        Pop $Webview2DownloadResult
        StrCpy $0 "$Webview2DownloadResult"
        ${If} $Webview2DownloadResult == "success"
          DetailPrint "$(webview2DownloadSuccess)"
        ${Else}
          DetailPrint "$(webview2DownloadError)"
          StrCpy $E7WebView2Failed 1
        ${EndIf}
        StrCpy $Webview2InstallerPath "$TEMP\MicrosoftEdgeWebview2Setup.exe"
      !else if "${INSTALLWEBVIEW2MODE}" == "embedBootstrapper"
        Delete "$TEMP\MicrosoftEdgeWebview2Setup.exe"
        File "/oname=$TEMP\MicrosoftEdgeWebview2Setup.exe" "${WEBVIEW2BOOTSTRAPPERPATH}"
        StrCpy $Webview2InstallerPath "$TEMP\MicrosoftEdgeWebview2Setup.exe"
      !else if "${INSTALLWEBVIEW2MODE}" == "offlineInstaller"
        Delete "$TEMP\MicrosoftEdgeWebView2RuntimeInstaller.exe"
        File "/oname=$TEMP\MicrosoftEdgeWebView2RuntimeInstaller.exe" "${WEBVIEW2INSTALLERPATH}"
        StrCpy $Webview2InstallerPath "$TEMP\MicrosoftEdgeWebView2RuntimeInstaller.exe"
      !endif

      !if "${INSTALLWEBVIEW2MODE}" != ""
        ${If} $E7WebView2Failed <> 1
          DetailPrint "$(installingWebview2)"
          ClearErrors
          ExecWait '"$Webview2InstallerPath" ${WEBVIEW2INSTALLERARGS} /install' $Webview2InstallExitCode
          ${If} ${Errors}
            ; Antivirus removed it, or a policy does not let it start.
            StrCpy $Webview2InstallExitCode "it could not start"
          ${EndIf}
          StrCpy $1 "$Webview2InstallExitCode"
          !insertmacro E7_WEBVIEW2_VERSION
          ${If} $0 != ""
            DetailPrint "$(webview2InstallSuccess)"
          ${Else}
            DetailPrint "$(webview2InstallError)"
            StrCpy $E7WebView2Failed 1
          ${EndIf}
        ${EndIf}
        Delete "$Webview2InstallerPath"
      !endif
      ${If} $E7WebView2Failed = 1
        DetailPrint "WebView2 is not installed yet. The app's files are installed anyway; the next page tries again and says what to do."
      ${EndIf}
    ${EndIf}
  ${Else}
    ; Installed, but maybe older than the app needs: the Edge updater brings
    ; it up to date. A failure is noted, never a stop.
    !if "${MINIMUMWEBVIEW2VERSION}" != ""
      ${VersionCompare} "${MINIMUMWEBVIEW2VERSION}" "$Webview2Version" $Webview2VersionCompare
      ${If} $Webview2VersionCompare = 1
        DetailPrint "$(installingWebview2)"
        ${If} ${RunningX64}
          ReadRegStr $EdgeUpdatePath HKLM "SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate" "path"
        ${Else}
          ReadRegStr $EdgeUpdatePath HKLM "SOFTWARE\Microsoft\EdgeUpdate" "path"
        ${EndIf}
        ${If} $EdgeUpdatePath == ""
          ReadRegStr $EdgeUpdatePath HKCU "SOFTWARE\Microsoft\EdgeUpdate" "path"
        ${EndIf}
        ${If} $EdgeUpdatePath != ""
          ExecWait `"$EdgeUpdatePath" /install appguid=${WEBVIEW2APPGUID}&needsadmin=true` $Webview2InstallExitCode
          StrCpy $1 "$Webview2InstallExitCode"
          ${If} $Webview2InstallExitCode = 0
            DetailPrint "$(webview2InstallSuccess)"
          ${Else}
            DetailPrint "$(webview2InstallError)"
          ${EndIf}
        ${EndIf}
      ${EndIf}
    !endif
  ${EndIf}
SectionEnd
