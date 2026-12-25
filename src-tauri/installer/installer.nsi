Target {{installer_target}}
Unicode {{unicode}}
ManifestDPIAware true
; Add in `dpiAwareness` `PerMonitorV2` to manifest for Windows 10 1607+ (note this should not affect lower versions since they should be able to ignore this and pick up `dpiAware` `true` set by `ManifestDPIAware true`)
; Currently undocumented on NSIS's website but is in the Docs folder of source tree, see
; https://github.com/kichik/nsis/blob/5fc0b87b819a9eec006df4967d08e522ddd651c9/Docs/src/attributes.but#L286-L300
; https://github.com/tauri-apps/tauri/pull/10106
ManifestDPIAwareness PerMonitorV2

!if "{{compression}}" == "none"
  SetCompress off
!else
  ; Set the compression algorithm. We default to LZMA.
  SetCompressor /SOLID "{{compression}}"
!endif

; Keep above !include to stay ahead of any plugin command
; see https://github.com/tauri-apps/tauri/pull/15422#discussion_r3289239624
{{#if signed_plugins_path}}
!addplugindir "{{signed_plugins_path}}"
{{else}}
{{#each additional_plugins_paths}}
!addplugindir "{{this}}"
{{/each}}
{{/if}}

!include MUI2.nsh
!include FileFunc.nsh
!include x64.nsh
!include WordFunc.nsh
!include "FileAssociation.nsh"
!include "Win\COM.nsh"
!include "Win\Propkey.nsh"
!include "Win\RestartManager.nsh"
!include "StrFunc.nsh"
${StrCase}
${StrLoc}

; The tauri directory, i.e. the one holding `tauri.conf.json`. Defined here
; rather than with the other defines below because the installer hooks are
; included on the next line and a hook can only use what is already defined,
; and pointing at a file kept next to the config is what a hook needs it for:
;   !define MUI_UNICON "${TAURIDIR}\nsis\uninstall.ico"
{{#if tauri_dir}}
!define TAURIDIR "{{tauri_dir}}"
{{/if}}

{{#if installer_hooks}}
!include "{{installer_hooks}}"
{{/if}}

!define MANUFACTURER "{{manufacturer}}"
!define PRODUCTNAME "{{product_name}}"
!define VERSION "{{version}}"
!define VERSIONWITHBUILD "{{version_with_build}}"
!define HOMEPAGE "{{homepage}}"
!define INSTALLMODE "{{install_mode}}"
!define LICENSE "{{license}}"
!define INSTALLERICON "{{installer_icon}}"
!define SIDEBARIMAGE "{{sidebar_image}}"
!define HEADERIMAGE "{{header_image}}"
!define UNINSTALLERICON "{{uninstaller_icon}}"
!define UNINSTALLERHEADERIMAGE "{{uninstaller_header_image}}"
!define MAINBINARYNAME "{{main_binary_name}}"
!define MAINBINARYSRCPATH "{{main_binary_path}}"
!define BUNDLEID "{{bundle_id}}"
!define COPYRIGHT "{{copyright}}"
!define OUTFILE "{{out_file}}"
!define ARCH "{{arch}}"
!define ALLOWDOWNGRADES "{{allow_downgrades}}"
!define DISPLAYLANGUAGESELECTOR "{{display_language_selector}}"
!define INSTALLWEBVIEW2MODE "{{install_webview2_mode}}"
!define WEBVIEW2INSTALLERARGS "{{webview2_installer_args}}"
!define WEBVIEW2BOOTSTRAPPERPATH "{{webview2_bootstrapper_path}}"
!define WEBVIEW2INSTALLERPATH "{{webview2_installer_path}}"
!define MINIMUMWEBVIEW2VERSION "{{minimum_webview2_version}}"
!define WINDOWSUNINSTKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall"
!define UNINSTKEY "${WINDOWSUNINSTKEY}\${PRODUCTNAME}"
!define MANUKEY "Software\${MANUFACTURER}"
!define MANUPRODUCTKEY "${MANUKEY}\${PRODUCTNAME}"
!define UNINSTALLERSIGNCOMMAND "{{uninstaller_sign_cmd}}"
!define ESTIMATEDSIZE "{{estimated_size}}"
!define STARTMENUFOLDER "{{start_menu_folder}}"

# additional plugins
;
; Keep above the includes below, they use plugin commands
!addplugindir "${ADDITIONALPLUGINSPATH}"

; Command line flags, set to 1 when the flag was passed to the installer
Var PassiveMode    ; /P
Var UpdateMode     ; /UPDATE
Var NoShortcutMode ; /NS

; Start menu folder picked in the start menu page,
; also used by the uninstaller to find the shortcut to delete
Var AppStartMenuFolder

; Uninstall registry key of a previous WiX installation,
; empty when we are not migrating away from WiX
Var WixUninstallKey

; Install directory of a previous installation, read from the registry
Var PreviousInstallDir

; Main binary name of a previous installation, read from the registry.
; We used to use the product name as main binary name,
; so this is not necessarily `${MAINBINARYNAME}.exe`
Var OldMainBinaryName

; Install directory passed with `/D=`, empty if there is none.
; Kept because `MULTIUSER_INIT` overwrites $INSTDIR when install mode is `both`
Var CmdLineInstallDir

; Version of a previous installation, empty if there is none
Var ExistingVersion

; How ${VERSION} compares to the version of a previous installation,
; 0 if equal, 1 if we are upgrading and -1 if we are downgrading
Var VersionCompareResult

; Macros and variables only, with no instructions and no dependency on installer
; state, so that they stay safe to include from anywhere in a template
!include "console.nsh"
!include "context.nsh"
!include "dpi.nsh"
!include "process.nsh"
!include "shell.nsh"

; Functions built on top of the macros above
!include "shortcuts.nsh"

Name "${PRODUCTNAME}"
BrandingText "${COPYRIGHT}"
OutFile "${OUTFILE}"

; We don't actually use this value as default install path,
; it's just for nsis to append the product name folder in the directory selector
; https://nsis.sourceforge.io/Reference/InstallDir
!define PLACEHOLDER_INSTALL_DIR "placeholder\${PRODUCTNAME}"
InstallDir "${PLACEHOLDER_INSTALL_DIR}"

VIProductVersion "${VERSIONWITHBUILD}"
VIAddVersionKey "ProductName" "${PRODUCTNAME}"
VIAddVersionKey "FileDescription" "${PRODUCTNAME}"
VIAddVersionKey "LegalCopyright" "${COPYRIGHT}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

; Uninstaller signing command
!if "${UNINSTALLERSIGNCOMMAND}" != ""
  !uninstfinalize '${UNINSTALLERSIGNCOMMAND}'
!endif

; Handle install mode, `perUser`, `perMachine` or `both`
!if "${INSTALLMODE}" == "perMachine"
  RequestExecutionLevel admin
!endif

!if "${INSTALLMODE}" == "currentUser"
  RequestExecutionLevel user
!endif

!if "${INSTALLMODE}" == "both"
  !define MULTIUSER_MUI
  !define MULTIUSER_INSTALLMODE_INSTDIR "${PRODUCTNAME}"
  !define MULTIUSER_INSTALLMODE_COMMANDLINE
  !if "${ARCH}" == "x64"
    !define MULTIUSER_USE_PROGRAMFILES64
  !else if "${ARCH}" == "arm64"
    !define MULTIUSER_USE_PROGRAMFILES64
  !endif
  !define MULTIUSER_INSTALLMODE_DEFAULT_REGISTRY_KEY "${UNINSTKEY}"
  !define MULTIUSER_INSTALLMODE_DEFAULT_REGISTRY_VALUENAME "CurrentUser"
  !define MULTIUSER_INSTALLMODEPAGE_SHOWUSERNAME
  !define MULTIUSER_INSTALLMODE_FUNCTION SetMultiUserInstallLocation
  !define MULTIUSER_EXECUTIONLEVEL Highest
  !include MultiUser.nsh
!endif

; Installer icon, unless an installer hook already defined one
!if "${INSTALLERICON}" != ""
  !ifndef MUI_ICON
    !define MUI_ICON "${INSTALLERICON}"
  !endif
!endif

; Installer sidebar image
!if "${SIDEBARIMAGE}" != ""
  !define MUI_WELCOMEFINISHPAGE_BITMAP "${SIDEBARIMAGE}"
!endif

; Enable header images for installer and uninstaller pages when either image is configured.
!if "${HEADERIMAGE}" != ""
  !define MUI_HEADERIMAGE
!else if "${UNINSTALLERHEADERIMAGE}" != ""
  !define MUI_HEADERIMAGE
!endif

; Installer header image (Microsoft ME7 Lab Hydrator: on the right, next to the page title)
!if "${HEADERIMAGE}" != ""
  !define MUI_HEADERIMAGE_BITMAP "${HEADERIMAGE}"
  !define MUI_HEADERIMAGE_RIGHT
!endif

; Uninstaller header image
!if "${UNINSTALLERHEADERIMAGE}" != ""
  !define MUI_HEADERIMAGE_UNBITMAP "${UNINSTALLERHEADERIMAGE}"
!endif

; Uninstaller icon, unless an installer hook already defined one
!if "${UNINSTALLERICON}" != ""
  !ifndef MUI_UNICON
    !define MUI_UNICON "${UNINSTALLERICON}"
  !endif
!endif

; Define registry key to store installer language
!define MUI_LANGDLL_REGISTRY_ROOT "HKCU"
!define MUI_LANGDLL_REGISTRY_KEY "${MANUPRODUCTKEY}"
!define MUI_LANGDLL_REGISTRY_VALUENAME "Installer Language"
; Microsoft ME7 Lab Hydrator: the language screen shows every time someone watches the
; install (the last choice preselected), so it can also change the window's
; language (lang.nsh, Install section).
!define MUI_LANGDLL_ALWAYSSHOW

; Installer pages, must be ordered as they appear
; 1. Welcome Page
!define MUI_WELCOMEPAGE_TITLE "$(me7WelcomeTitle)"
!define MUI_WELCOMEPAGE_TEXT "$(me7WelcomeText)"
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!insertmacro MUI_PAGE_WELCOME

; 2. License Page (if defined)
!if "${LICENSE}" != ""
  !define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
  !insertmacro MUI_PAGE_LICENSE "${LICENSE}"
!endif

; 3. Install mode (if it is set to `both`)
!if "${INSTALLMODE}" == "both"
  !define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
  !insertmacro MULTIUSER_PAGE_INSTALLMODE
!endif

; 4. Custom page to ask user if he wants to reinstall/uninstall
;    only if a previous installation was detected
!include "pages\reinstall.nsh"
; Microsoft ME7 Lab Hydrator: an upgrade installs over the existing copy in place, with
; no "Already Installed / uninstall first" question. Install rewrites the
; files and the registry entries, so a missing or broken old uninstaller
; never matters. App data and the stored sign-in are left alone.
Page custom SkipReinstallPage
Function SkipReinstallPage
  Abort
  Call PageReinstall ; never reached; keeps the stock page functions referenced
FunctionEnd

; 5. Choose install directory page
; Microsoft ME7 Lab Hydrator: a folder this setup cannot write to (it runs as you), or
; one OneDrive syncs, is refused with what to choose instead (ME7CheckDir).
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE ME7CheckDir
!insertmacro MUI_PAGE_DIRECTORY

; 6. Start menu shortcut page
!if "${STARTMENUFOLDER}" != ""
  !define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
  !define MUI_STARTMENUPAGE_DEFAULTFOLDER "${STARTMENUFOLDER}"
!else
  !define MUI_PAGE_CUSTOMFUNCTION_PRE Skip
!endif
!insertmacro MUI_PAGE_STARTMENU Application $AppStartMenuFolder

; 7. Installation page
!insertmacro MUI_PAGE_INSTFILES

; Microsoft ME7 Lab Hydrator: 7b. Getting your PC ready (prereqs-page.nsh): PowerShell 7,
; the modules and WebView2, checked and installed live, with Retry.
!include "${TAURIDIR}\installer\webview2-check.nsh"
!include "${TAURIDIR}\installer\install-log.nsh"
!include "${TAURIDIR}\installer\earlier-name.nsh"
!include "${TAURIDIR}\installer\prereqs-page.nsh"
Page custom ME7PrereqsPageCreate ME7PrereqsPageLeave

; 8. Finish page
;
; Microsoft ME7 Lab Hydrator: the installation page goes straight on to "Getting your PC
; ready", which shows what happens next.
!define MUI_FINISHPAGE_TITLE "$(me7FinishTitle)"
!define MUI_FINISHPAGE_TEXT "$(me7FinishText)"
; Use show readme button in the finish page as a button create a desktop shortcut
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "$(createDesktop)"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION CreateOrUpdateDesktopShortcut
; Microsoft ME7 Lab Hydrator: off unless ticked. The Start menu entry is enough, and a
; Desktop that OneDrive syncs would carry the shortcut to other PCs.
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
; Show run app after installation.
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION RunMainBinary
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipIfPassive
; Microsoft ME7 Lab Hydrator: without WebView2 the app's window cannot open, so the
; page says what to do instead of starting it.
!define MUI_PAGE_CUSTOMFUNCTION_SHOW ME7FinishShow
; Allow hooks to `!undef` or redefine the finish page defines above
!ifmacrodef NSIS_HOOK_PREFINISHPAGE
  !insertmacro NSIS_HOOK_PREFINISHPAGE
!endif
!insertmacro MUI_PAGE_FINISH

Function RunMainBinary
  nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" ""
FunctionEnd


; Uninstaller Pages
; 1. Confirm uninstall page
!include "pages\uninstall-confirm.nsh"
!define MUI_PAGE_CUSTOMFUNCTION_SHOW un.ConfirmShow
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE un.ConfirmLeave
!define MUI_PAGE_CUSTOMFUNCTION_PRE un.SkipIfPassive
!insertmacro MUI_UNPAGE_CONFIRM

; 2. Uninstalling Page
!insertmacro MUI_UNPAGE_INSTFILES

;Languages
; PageReinstall reads the misspelled `choowHowToInstall` as a fallback, and makensis warns
; about a language string that is read but never set, so default it to an empty string for
; every language. This runs before the language files are included, so a custom language
; file that only defines the old spelling overrides the default and the fallback shows its
; text. `0` as the language id means the language inserted right above.
; TODO: remove the `choowHowToInstall` fallback in a future major version
{{#each languages}}
!insertmacro MUI_LANGUAGE "{{this}}"
LangString choowHowToInstall 0 ""
{{/each}}
!insertmacro MUI_RESERVEFILE_LANGDLL
{{#each language_files}}
  !include "{{this}}"
{{/each}}
; Microsoft ME7 Lab Hydrator: our own pages' text in each language.
!include "${TAURIDIR}\installer\lang.nsh"

Function .onInit
  ${GetOptions} $CMDLINE "/P" $PassiveMode
  ${IfNot} ${Errors}
    StrCpy $PassiveMode 1
  ${EndIf}

  ${GetOptions} $CMDLINE "/NS" $NoShortcutMode
  ${IfNot} ${Errors}
    StrCpy $NoShortcutMode 1
  ${EndIf}

  ${GetOptions} $CMDLINE "/UPDATE" $UpdateMode
  ${IfNot} ${Errors}
    StrCpy $UpdateMode 1
  ${EndIf}

  ; Microsoft ME7 Lab Hydrator: one setup at a time. While Windows Security checks a new
  ; download nothing shows for a while, and a second double-click would start
  ; a second setup (two copies, two administrator prompts). An unattended one
  ; (or the app's own update) waits up to 5 minutes for the other instead.
  System::Call 'kernel32::CreateMutexW(p 0, i 1, w "ME7LabHydratorSetup") p .r0 ?e'
  Pop $1
  ${If} $1 = 183
    ${If} ${Silent}
    ${OrIf} $PassiveMode = 1
      System::Call 'kernel32::WaitForSingleObject(p r0, i 300000) i .r2'
    ${Else}
      MessageBox MB_OK|MB_ICONINFORMATION "$(me7SetupRunning)"
      SetErrorLevel 7
      Abort
    ${EndIf}
  ${EndIf}

  !if "${DISPLAYLANGUAGESELECTOR}" == "true"
    ; Not in an unattended install or the app's own update: no one to ask.
    ${IfNot} ${Silent}
    ${AndIf} $PassiveMode <> 1
    ${AndIf} $UpdateMode <> 1
      !insertmacro MUI_LANGDLL_DISPLAY
    ${EndIf}
  !endif

  !insertmacro SetContext
  Call ME7FindEarlier

  ${If} $INSTDIR != "${PLACEHOLDER_INSTALL_DIR}"
    ; Remember the install dir passed with `/D=`,
    ; `MULTIUSER_INIT` overwrites $INSTDIR when install mode is `both`
    StrCpy $CmdLineInstallDir $INSTDIR
  ${Else}
    ; Set default install location
    !if "${INSTALLMODE}" == "perMachine"
      ${If} ${RunningX64}
        !if "${ARCH}" == "x64"
          StrCpy $INSTDIR "$PROGRAMFILES64\${PRODUCTNAME}"
        !else if "${ARCH}" == "arm64"
          StrCpy $INSTDIR "$PROGRAMFILES64\${PRODUCTNAME}"
        !else
          StrCpy $INSTDIR "$PROGRAMFILES32\${PRODUCTNAME}"
        !endif
      ${Else}
        StrCpy $INSTDIR "$PROGRAMFILES\${PRODUCTNAME}"
      ${EndIf}
    !else if "${INSTALLMODE}" == "currentUser"
      StrCpy $INSTDIR "$LOCALAPPDATA\${PRODUCTNAME}"
    !endif

    Call RestorePreviousInstallLocation
  ${EndIf}

  !if "${INSTALLMODE}" == "both"
    !insertmacro MULTIUSER_INIT
  !endif

  ; Abort downgrades if they are disabled, in the modes that skip the reinstall page choice:
  ; silent, passive and update
  !if "${ALLOWDOWNGRADES}" == "false"
  ${If} ${Silent}
  ${OrIf} $PassiveMode = 1
  ${OrIf} $UpdateMode = 1
    ; Compare with the same installation the reinstall page would: a WiX one first
    Call FindWixInstall
    ${If} $WixSearchResult != ""
      ReadRegStr $ExistingVersion HKLM "$WixSearchResult" "DisplayVersion"
    ${Else}
      ReadRegStr $ExistingVersion SHCTX "${UNINSTKEY}" "DisplayVersion"
    ${EndIf}
    nsis_tauri_utils::SemverCompare "${VERSION}" $ExistingVersion
    Pop $VersionCompareResult
    ; If downgrading
    ${If} $VersionCompareResult = -1
      ${If} ${Silent}
        !insertmacro WriteErrorToConsole "$(silentDowngrades)"
      ${Else}
        MessageBox MB_ICONSTOP "$(silentDowngrades)"
      ${EndIf}
      Abort
    ${EndIf}
  ${EndIf}
  !endif
FunctionEnd

; Sections run in the order they are declared,
; so this has to stay above `Section Install`. Microsoft ME7 Lab Hydrator: our own copy,
; which never stops the install over WebView2 (see the file).
!include "${TAURIDIR}\installer\webview2-me7.nsh"

; Size of the installation in KB and the amount of files and directories
; it contains, only the size is used but `${GetSize}` needs all three
Var InstalledSize
Var InstalledFileCount
Var InstalledDirCount

; Sets $R7 to 1 while a lab run (Hydrate, Dehydrate or a cleanup, in the
; window or the command line) holds its lab's lock file open, in the data
; folder DATA. A .running note whose .lock opens alone was left by a crash: it
; is removed, so it never warns again.
!macro ME7_LAB_RUN_HELD DATA
  ClearErrors
  FindFirst $R5 $R6 "${DATA}\locks\*.running"
  ${DoUntil} ${Errors}
    ${If} $R6 != ""
      StrCpy $R8 $R6 -8
      System::Call 'kernel32::CreateFileW(w "${DATA}\locks\$R8.lock", i 0x40000000, i 0, p 0, i 3, i 0x80, p 0) p .R9 ?e'
      Pop $R4
      ${If} $R9 == -1
        ${If} $R4 == 2
          Delete "${DATA}\locks\$R6"
        ${Else}
          StrCpy $R7 1
        ${EndIf}
      ${Else}
        System::Call 'kernel32::CloseHandle(p R9)'
        Delete "${DATA}\locks\$R6"
      ${EndIf}
    ${EndIf}
    ClearErrors
    FindNext $R5 $R6
  ${Loop}
  FindClose $R5
!macroend

; Waits up to 20 seconds for the program EXE to end. Windows does not let
; anyone write to a program that runs (error 32); any other answer, such as no
; such file, needs no waiting.
!macro ME7_WAIT_UNTIL_CLOSED EXE
  ${For} $R8 1 80
    System::Call 'kernel32::CreateFileW(w "${EXE}", i 0x40000000, i 1, p 0, i 3, i 0x80, p 0) p .R9 ?e'
    Pop $R4
    ${If} $R9 != -1
      System::Call 'kernel32::CloseHandle(p R9)'
      ${ExitFor}
    ${EndIf}
    ${If} $R4 <> 32
      ${ExitFor}
    ${EndIf}
    Sleep 250
  ${Next}
  ${If} $R8 > 1
    ${ME7Log} "Waited for ${EXE} to close (check $R8 of 80)."
  ${EndIf}
!macroend

; Never cuts a lab run off: asks when someone watches, else stops (exit code 5).
!macro ME7_LAB_RUN_CHECK WHAT
  StrCpy $R7 0
  !insertmacro ME7_LAB_RUN_HELD "$LOCALAPPDATA\ME7LabHydrator"
  !insertmacro ME7_LAB_RUN_HELD "${EARLIER_DATA}"
  ${If} $R7 == 1
    ${If} ${Silent}
    ${OrIf} $PassiveMode = 1
      DetailPrint "$(me7LabRunUnattended)"
      SetErrorLevel 5
      Abort
    ${EndIf}
    MessageBox MB_YESNO|MB_ICONEXCLAMATION|MB_DEFBUTTON2 "$(${WHAT})" IDYES +2
    Abort
  ${EndIf}
!macroend

Section Install
  SetOutPath $INSTDIR
  ${ME7Log} "Setup ${VERSION} (${ARCH}) started. Folder: $INSTDIR. Command line: $CMDLINE"
  ${If} $ME7WebView2Failed = 1
    ${ME7Log} "WebView2 is missing and could not be installed (installer result: $Webview2InstallExitCode$Webview2DownloadResult). The files install anyway."
  ${EndIf}

  !ifmacrodef NSIS_HOOK_PREINSTALL
    !insertmacro NSIS_HOOK_PREINSTALL
  !endif

  ; A Hydrate, Dehydrate or cleanup that runs now (in the window or the
  ; command line) would be cut off in the middle of a change when the app is
  ; closed below. Asked when someone watches the install; a silent or
  ; passive install (the updater's) stops instead, and leaves the app as it is.
  !insertmacro ME7_LAB_RUN_CHECK me7LabRunInstall


  ; The updater starts this setup and only then ends the app. An app that is
  ; still on its way out cannot be closed by anyone else, so an update that
  ; looked too early stopped with "could not close the app".
  ${If} $UpdateMode = 1
    !insertmacro ME7_WAIT_UNTIL_CLOSED "$INSTDIR\${MAINBINARYNAME}.exe"
    ${If} $EarlierDir != ""
      !insertmacro ME7_WAIT_UNTIL_CLOSED "$EarlierDir\${EARLIER_EXE}"
    ${EndIf}
  ${EndIf}
  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
  ${If} $EarlierDir != ""
    !insertmacro CheckIfAppIsRunning "$EarlierDir\${EARLIER_EXE}" "${EARLIER_NAME}"
  ${EndIf}

  ; Microsoft ME7 Lab Hydrator: the language chosen on the first screen is the window's
  ; language too (the app reads ui-language; it can be changed in the app).
  ; An update or an unattended install keeps the one there.
  ${If} $UpdateMode <> 1
  ${AndIf} $PassiveMode <> 1
  ${AndIfNot} ${Silent}
    ; Windows language ids (Korean 1042, Japanese 1041), as on the
    ; "Getting your PC ready" page (prereqs-page.nsh).
    StrCpy $R9 "en"
    ${If} $LANGUAGE = 1042
      StrCpy $R9 "ko"
    ${ElseIf} $LANGUAGE = 1041
      StrCpy $R9 "ja"
    ${EndIf}
    CreateDirectory "$LOCALAPPDATA\ME7LabHydrator"
    ClearErrors
    FileOpen $R8 "$LOCALAPPDATA\ME7LabHydrator\ui-language" w
    ${IfNot} ${Errors}
      FileWrite $R8 $R9
      FileClose $R8
    ${EndIf}
    ${ME7Log} "Window language chosen in setup: $R9."
  ${EndIf}

  ; Copy main executable
  File "${MAINBINARYSRCPATH}"

  ; Copy resources
  {{#each resources_dirs}}
    CreateDirectory "$INSTDIR\\{{this}}"
  {{/each}}
  {{#each resources}}
    File /a "/oname={{this.[1]}}" "{{no-escape @key}}"
  {{/each}}

  ; Copy external binaries
  {{#each binaries}}
    File /a "/oname={{this}}" "{{no-escape @key}}"
  {{/each}}

  ; Create file associations
  {{#each file_associations as |association| ~}}
    {{#each association.ext as |ext| ~}}
       !insertmacro APP_ASSOCIATE "{{ext}}" "{{or association.name ext}}" "{{association-description association.description ext}}" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\",0" "Open with ${PRODUCTNAME}" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
    {{/each}}
  {{/each}}

  ; Register deep links
  {{#each deep_link_protocols as |protocol| ~}}
    WriteRegStr SHCTX "Software\Classes\\{{protocol}}" "URL Protocol" ""
    WriteRegStr SHCTX "Software\Classes\\{{protocol}}" "" "URL:${BUNDLEID} protocol"
    WriteRegStr SHCTX "Software\Classes\\{{protocol}}\DefaultIcon" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\",0"
    WriteRegStr SHCTX "Software\Classes\\{{protocol}}\shell\open\command" "" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
  {{/each}}

  ; Create uninstaller
  WriteUninstaller "$INSTDIR\uninstall.exe"

  ; Save $INSTDIR in registry for future installations
  WriteRegStr SHCTX "${MANUPRODUCTKEY}" "" $INSTDIR

  !if "${INSTALLMODE}" == "both"
    ; Save install mode to be selected by default for the next installation such as updating
    ; or when uninstalling
    WriteRegStr SHCTX "${UNINSTKEY}" $MultiUser.InstallMode 1
  !endif

  ; Remove old main binary if it doesn't match new main binary name
  ReadRegStr $OldMainBinaryName SHCTX "${UNINSTKEY}" "MainBinaryName"
  ${If} $OldMainBinaryName != ""
  ${AndIf} $OldMainBinaryName != "${MAINBINARYNAME}.exe"
    Delete "$INSTDIR\$OldMainBinaryName"
  ${EndIf}

  ; Save current MAINBINARYNAME for future updates
  WriteRegStr SHCTX "${UNINSTKEY}" "MainBinaryName" "${MAINBINARYNAME}.exe"

  ; Registry information for add/remove programs
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayName" "${PRODUCTNAME}"
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayIcon" "$\"$INSTDIR\${MAINBINARYNAME}.exe$\""
  WriteRegStr SHCTX "${UNINSTKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr SHCTX "${UNINSTKEY}" "Publisher" "${MANUFACTURER}"
  WriteRegStr SHCTX "${UNINSTKEY}" "InstallLocation" "$\"$INSTDIR$\""
  WriteRegStr SHCTX "${UNINSTKEY}" "UninstallString" "$\"$INSTDIR\uninstall.exe$\""
  WriteRegDWORD SHCTX "${UNINSTKEY}" "NoModify" "1"
  WriteRegDWORD SHCTX "${UNINSTKEY}" "NoRepair" "1"

  ${GetSize} "$INSTDIR" "/M=uninstall.exe /S=0K /G=0" $InstalledSize $InstalledFileCount $InstalledDirCount
  IntOp $InstalledSize $InstalledSize + ${ESTIMATEDSIZE}
  IntFmt $InstalledSize "0x%08X" $InstalledSize
  WriteRegDWORD SHCTX "${UNINSTKEY}" "EstimatedSize" "$InstalledSize"

  !if "${HOMEPAGE}" != ""
    WriteRegStr SHCTX "${UNINSTKEY}" "URLInfoAbout" "${HOMEPAGE}"
    WriteRegStr SHCTX "${UNINSTKEY}" "URLUpdateInfo" "${HOMEPAGE}"
    WriteRegStr SHCTX "${UNINSTKEY}" "HelpLink" "${HOMEPAGE}"
  !endif

  ; Create start menu shortcut
  !insertmacro MUI_STARTMENU_WRITE_BEGIN Application
    Call CreateOrUpdateStartMenuShortcut
  !insertmacro MUI_STARTMENU_WRITE_END

  ; Create desktop shortcut for silent and passive installers
  ; because finish page will be skipped. Microsoft ME7 Lab Hydrator: not on a Desktop
  ; that OneDrive syncs (it would show up, broken, on the person's other PCs).
  ${If} $PassiveMode = 1
  ${OrIf} ${Silent}
    Call ME7DesktopOnOneDrive
    ${If} $R9 = 1
    ${AndIf} $UpdateMode <> 1
      DetailPrint "$(me7NoShortcutOneDrive)"
    ${Else}
      Call CreateOrUpdateDesktopShortcut
    ${EndIf}
  ${EndIf}

  Call ME7RemoveEarlier

  ; PowerShell 7 and the optional PowerShell modules, installed
  ; when missing (prereqs.ps1). It never fails the installation. Skip it
  ; with /NOPREREQS. Unattended installs run it here; an install someone
  ; watches runs it on the "Getting your PC ready" page (prereqs-page.nsh).
  ; An app update (the app's own updater, /UPDATE) skips it: the app checks
  ; this computer itself when it starts, and the update stays quick.
  ClearErrors
  ${GetOptions} $CMDLINE "/NOPREREQS" $R9
  ${If} ${Errors}
  ${AndIf} $UpdateMode <> 1
  ${AndIf} ${FileExists} "$INSTDIR\prereqs.ps1"
    DetailPrint "$(me7CheckingExtras)"
    ; 64-bit Windows PowerShell where there is one (this installer is 32-bit).
    StrCpy $R8 "$WINDIR\System32\WindowsPowerShell\v1.0\powershell.exe"
    ${If} ${FileExists} "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
      StrCpy $R8 "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
    ${EndIf}
    ; Silent and passive installs must not show a prompt: they get the
    ; modules only, never the PowerShell 7 install (which asks Windows for
    ; administrator approval).
    ${If} $PassiveMode = 1
    ${OrIf} ${Silent}
      DetailPrint "$(me7UnattendedNoPwsh)"
      nsExec::ExecToLog '"$R8" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$INSTDIR\prereqs.ps1" -SkipPowerShell'
      Pop $R7
      ${ME7Log} "Prerequisites check (unattended) ended: $R7. Details: prerequisites.log"
    ${Else}
      ; An install someone watches runs it on the next page, live, with Retry.
      DetailPrint "$(me7ExtrasNextPage)"
    ${EndIf}
  ${EndIf}

  !ifmacrodef NSIS_HOOK_POSTINSTALL
    !insertmacro NSIS_HOOK_POSTINSTALL
  !endif

  ${ME7Log} "Files installed."
  ; An install someone watches: its details list too (the page is still open).
  Call ME7LogDetails

  ; Auto close this page for passive mode
  ${If} $PassiveMode = 1
    SetAutoClose true
  ${EndIf}
SectionEnd

; Arguments passed with the `/ARGS` flag,
; forwarded to the app when it is started by the installer
Var LaunchArgs

; A failed install (for example a lab run held the app, or antivirus stopped a
; file) leaves its reason in install.log for support.
Function .onInstFailed
  GetErrorLevel $0
  ${ME7Log} "Setup ${VERSION} did not finish (exit code $0)."
  Call ME7LogDetails
FunctionEnd

Function .onInstSuccess
  ; Check for `/R` flag only in silent and passive installers because
  ; GUI installer has a toggle for the user to (re)start the app
  ${If} $PassiveMode = 1
  ${OrIf} ${Silent}
    ${GetOptions} $CMDLINE "/R" $LaunchArgs
    ${IfNot} ${Errors}
      ${GetOptions} $CMDLINE "/ARGS" $LaunchArgs
      nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" "$LaunchArgs"
    ${EndIf}
  ${EndIf}
FunctionEnd

Function un.onInit
  !insertmacro SetContext

  !if "${INSTALLMODE}" == "both"
    !insertmacro MULTIUSER_UNINIT
  !endif

  !insertmacro MUI_UNGETLANGUAGE

  ${GetOptions} $CMDLINE "/P" $PassiveMode
  ${IfNot} ${Errors}
    StrCpy $PassiveMode 1
  ${EndIf}

  ${GetOptions} $CMDLINE "/UPDATE" $UpdateMode
  ${IfNot} ${Errors}
    StrCpy $UpdateMode 1
  ${EndIf}

  ; Delete app data without user interaction (e.g. in silent or passive mode),
  ; also pre-checks the `Delete app data` check box in interactive mode
  ${GetOptions} $CMDLINE "/DELETEAPPDATA" $DeleteAppDataCheckboxState
  ${IfNot} ${Errors}
    StrCpy $DeleteAppDataCheckboxState 1
  ${EndIf}
FunctionEnd

{{#if deep_link_protocols}}
; Command a deep link protocol is registered to open,
; used to check whether the protocol belongs to this app
Var DeepLinkCommand
{{/if}}

Var ME7KeepLabs

Section Uninstall

  !ifmacrodef NSIS_HOOK_PREUNINSTALL
    !insertmacro NSIS_HOOK_PREUNINSTALL
  !endif

  ${If} $UpdateMode <> 1
    !insertmacro ME7_LAB_RUN_CHECK me7LabRunUninstall
  ${EndIf}

  !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"

  ; Deleting the app's data: the remembered sign-ins go too (they live in
  ; Credential Manager, not in the data folder), while the app is still here
  ; to remove them. Labs still saved on this computer are kept unless you say
  ; otherwise: their record is what Dehydrate undoes the tenant from.
  StrCpy $ME7KeepLabs 0
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    nsExec::Exec '"$INSTDIR\${MAINBINARYNAME}.exe" cli forget-sign-ins'
    Pop $R0
    ${If} ${FileExists} "$LOCALAPPDATA\ME7LabHydrator\labs.json"
    ${OrIf} ${FileExists} "${EARLIER_DATA}\labs.json"
      ${If} ${Silent}
      ${OrIf} $PassiveMode = 1
        ; No one to ask: keep them, as the question below does by default,
        ; unless /DELETELABS says otherwise.
        ClearErrors
        ${GetOptions} $CMDLINE "/DELETELABS" $R1
        ${If} ${Errors}
          StrCpy $ME7KeepLabs 1
        ${EndIf}
      ${Else}
        MessageBox MB_YESNO|MB_ICONEXCLAMATION|MB_DEFBUTTON2 "$(me7KeepLabs)" IDYES +2
        StrCpy $ME7KeepLabs 1
      ${EndIf}
    ${EndIf}
  ${EndIf}

  ; Delete the app directory and its content from disk
  ; Copy main executable
  Delete "$INSTDIR\${MAINBINARYNAME}.exe"

  ; Delete resources
  {{#each resources}}
    Delete "$INSTDIR\\{{this.[1]}}"
  {{/each}}

  ; Delete external binaries
  {{#each binaries}}
    Delete "$INSTDIR\\{{this}}"
  {{/each}}

  ; Delete app associations
  {{#each file_associations as |association| ~}}
    {{#each association.ext as |ext| ~}}
      !insertmacro APP_UNASSOCIATE "{{ext}}" "{{or association.name ext}}"
    {{/each}}
  {{/each}}

  ; Delete deep links
  {{#each deep_link_protocols as |protocol| ~}}
    ReadRegStr $DeepLinkCommand SHCTX "Software\Classes\\{{protocol}}\shell\open\command" ""
    ${If} $DeepLinkCommand == "$\"$INSTDIR\${MAINBINARYNAME}.exe$\" $\"%1$\""
      DeleteRegKey SHCTX "Software\Classes\\{{protocol}}"
    ${EndIf}
  {{/each}}


  ; Delete uninstaller
  Delete "$INSTDIR\uninstall.exe"

  {{#each resources_ancestors}}
  RMDir /REBOOTOK "$INSTDIR\\{{this}}"
  {{/each}}
  RMDir "$INSTDIR"

  ; Remove shortcuts if not updating
  ${If} $UpdateMode <> 1
    !insertmacro DeleteAppUserModelId

    ; Remove start menu shortcut
    !insertmacro MUI_STARTMENU_GETFOLDER Application $AppStartMenuFolder
    !insertmacro IsShortcutTarget "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    Pop $ShortcutTargetMatches
    ${If} $ShortcutTargetMatches = 1
      !insertmacro UnpinShortcut "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
      Delete "$SMPROGRAMS\$AppStartMenuFolder\${PRODUCTNAME}.lnk"
      RMDir "$SMPROGRAMS\$AppStartMenuFolder"
    ${EndIf}
    !insertmacro IsShortcutTarget "$SMPROGRAMS\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    Pop $ShortcutTargetMatches
    ${If} $ShortcutTargetMatches = 1
      !insertmacro UnpinShortcut "$SMPROGRAMS\${PRODUCTNAME}.lnk"
      Delete "$SMPROGRAMS\${PRODUCTNAME}.lnk"
    ${EndIf}

    ; Remove desktop shortcuts
    !insertmacro IsShortcutTarget "$DESKTOP\${PRODUCTNAME}.lnk" "$INSTDIR\${MAINBINARYNAME}.exe"
    Pop $ShortcutTargetMatches
    ${If} $ShortcutTargetMatches = 1
      !insertmacro UnpinShortcut "$DESKTOP\${PRODUCTNAME}.lnk"
      Delete "$DESKTOP\${PRODUCTNAME}.lnk"
    ${EndIf}
  ${EndIf}

  ; Remove registry information for add/remove programs
  !if "${INSTALLMODE}" == "both"
    DeleteRegKey SHCTX "${UNINSTKEY}"
  !else if "${INSTALLMODE}" == "perMachine"
    DeleteRegKey HKLM "${UNINSTKEY}"
  !else
    DeleteRegKey HKCU "${UNINSTKEY}"
  !endif

  ; Removes the Autostart entry for ${PRODUCTNAME} from the HKCU Run key if it exists.
  ; This ensures the program does not launch automatically after uninstallation if it exists.
  ; If it doesn't exist, it does nothing.
  ; We do this when not updating (to preserve the registry value on updates)
  ${If} $UpdateMode <> 1
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCTNAME}"
  ${EndIf}

  ; Delete app data if the checkbox is selected
  ; and if not updating
  ${If} $DeleteAppDataCheckboxState = 1
  ${AndIf} $UpdateMode <> 1
    ; Clear the install location $INSTDIR from registry
    DeleteRegKey SHCTX "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty SHCTX "${MANUKEY}"

    ; Clear the install language from registry
    DeleteRegValue HKCU "${MANUPRODUCTKEY}" "Installer Language"
    DeleteRegKey /ifempty HKCU "${MANUPRODUCTKEY}"
    DeleteRegKey /ifempty HKCU "${MANUKEY}"

    SetShellVarContext current
    RmDir /r "$APPDATA\${BUNDLEID}"
    RmDir /r "$LOCALAPPDATA\${BUNDLEID}"
    ; Labs and their journal live here (profiles.rs data_dir)
    ${If} $ME7KeepLabs <> 1
      RmDir /r "$LOCALAPPDATA\ME7LabHydrator"
      RmDir /r "${EARLIER_DATA}"
    ${EndIf}
  ${EndIf}

  !ifmacrodef NSIS_HOOK_POSTUNINSTALL
    !insertmacro NSIS_HOOK_POSTUNINSTALL
  !endif

  ; Auto close if passive mode or updating
  ${If} $PassiveMode = 1
  ${OrIf} $UpdateMode = 1
    SetAutoClose true
  ${EndIf}
SectionEnd

!if "${INSTALLMODE}" == "both"
Function SetMultiUserInstallLocation
  ; MultiUser defaults to the installer's Program Files folder. Use the app's
  ; architecture when a native x64 installer contains a 32-bit application.
  !if "${ARCH}" == "x86"
    ${If} $MultiUser.InstallMode == "AllUsers"
      StrCpy $INSTDIR "$PROGRAMFILES32\${PRODUCTNAME}"
    ${EndIf}
  !endif

  Call RestorePreviousInstallLocation
FunctionEnd
!endif

Function RestorePreviousInstallLocation
  ; Install dir passed with `/D=` takes precedence
  ${If} $CmdLineInstallDir != ""
    StrCpy $INSTDIR $CmdLineInstallDir
    Return
  ${EndIf}

  ReadRegStr $PreviousInstallDir SHCTX "${MANUPRODUCTKEY}" ""
  ; Microsoft ME7 Lab Hydrator: a folder chosen for the app under its earlier
  ; name is kept too; the standard one had that name and is not.
  ${If} $PreviousInstallDir == ""
  ${AndIf} $EarlierDir != "$LOCALAPPDATA\${EARLIER_NAME}"
    StrCpy $PreviousInstallDir $EarlierDir
  ${EndIf}
  StrCmp $PreviousInstallDir "" +2 0
    StrCpy $INSTDIR $PreviousInstallDir
FunctionEnd

Function Skip
  Abort
FunctionEnd

Function SkipIfPassive
  ${IfThen} $PassiveMode = 1  ${|} Abort ${|}
FunctionEnd
Function un.SkipIfPassive
  ${IfThen} $PassiveMode = 1  ${|} Abort ${|}
FunctionEnd

; Microsoft ME7 Lab Hydrator: $R9 = 1 when the Desktop is in a OneDrive folder.
Function ME7DesktopOnOneDrive
  StrCpy $R9 0
  ${StrCase} $R8 "$DESKTOP" "L"
  ${StrLoc} $R7 "$R8" "\onedrive" ">"
  ${If} $R7 != ""
    StrCpy $R9 1
  ${EndIf}
FunctionEnd

; Microsoft ME7 Lab Hydrator: $R9 = 1 when $INSTDIR is the folder $R8 or inside it.
Function ME7IsUnder
  StrCpy $R9 0
  ${If} $R8 != ""
    StrLen $R7 "$R8\"
    StrCpy $R6 "$INSTDIR\" $R7
    ${If} $R6 == "$R8\"
      StrCpy $R9 1
    ${EndIf}
  ${EndIf}
FunctionEnd

; Microsoft ME7 Lab Hydrator: leave check of the folder page. This setup runs as the
; person (no administrator), and the app updates itself in place, so the
; folder must be one they can write to and one OneDrive does not sync.
Function ME7CheckDir
  StrCpy $R5 ""
  StrCpy $R8 "$PROGRAMFILES"
  Call ME7IsUnder
  ${If} $R9 = 1
    StrCpy $R5 "admin"
  ${EndIf}
  StrCpy $R8 "$PROGRAMFILES64"
  Call ME7IsUnder
  ${If} $R9 = 1
    StrCpy $R5 "admin"
  ${EndIf}
  StrCpy $R8 "$WINDIR"
  Call ME7IsUnder
  ${If} $R9 = 1
    StrCpy $R5 "admin"
  ${EndIf}
  ${If} $R5 == ""
    ${StrCase} $R8 "$INSTDIR\" "L"
    ${StrLoc} $R7 "$R8" "\onedrive" ">"
    ${If} $R7 != ""
      StrCpy $R5 "onedrive"
    ${EndIf}
  ${EndIf}
  ${If} $R5 == ""
    ; Can this account write there? A test file, then gone again.
    StrCpy $R4 0
    ${IfNot} ${FileExists} "$INSTDIR\*.*"
      StrCpy $R4 1
      ClearErrors
      CreateDirectory "$INSTDIR"
    ${EndIf}
    ClearErrors
    FileOpen $R3 "$INSTDIR\me7-write-test.tmp" w
    ${If} ${Errors}
      StrCpy $R5 "write"
    ${Else}
      FileClose $R3
      Delete "$INSTDIR\me7-write-test.tmp"
    ${EndIf}
    ${If} $R4 = 1
      RMDir "$INSTDIR"
    ${EndIf}
  ${EndIf}
  ${If} $R5 == "admin"
    MessageBox MB_OK|MB_ICONEXCLAMATION "$(me7DirAdmin)"
    Abort
  ${ElseIf} $R5 == "onedrive"
    MessageBox MB_OK|MB_ICONEXCLAMATION "$(me7DirOneDrive)"
    Abort
  ${ElseIf} $R5 == "write"
    MessageBox MB_OK|MB_ICONEXCLAMATION "$(me7DirWrite)"
    Abort
  ${EndIf}
FunctionEnd

; Microsoft ME7 Lab Hydrator: the finish page when WebView2 is still missing.
Function ME7FinishShow
  !insertmacro ME7_WEBVIEW2_VERSION
  ${If} $0 == ""
    SendMessage $mui.FinishPage.Run ${BM_SETCHECK} 0 0
    EnableWindow $mui.FinishPage.Run 0
    SendMessage $mui.FinishPage.Text ${WM_SETTEXT} 0 "STR:$(me7FinishNoWebView2)"
  ${EndIf}
FunctionEnd
