# Tries the Windows installer the way the people who get it use it, on a
# clean machine, before a release is drafted (release.yml, install-test):
#
#   fresh        install, first start, close, second start, close while
#                minimized, uninstall
#   no-admin     the same without administrator rights (a standard user)
#   gallery      the PowerShell Gallery blocked, as on many company networks:
#                the install still finishes and the app starts
#   renamed      an update from 1.0.61, when the app was "E7 Lab Hydrator":
#                one app is left, under today's name, with the labs it had
#   no-webview2  WebView2 taken away, where Windows allows it: the installer
#                adds it back and the app starts
#
# Each case starts from nothing (no app, no app data) and uninstalls at the
# end. Screenshots and the app's logs go to -Out. It changes the machine (the
# hosts file, PowerShell modules, WebView2), so it runs only on a GitHub
# Actions runner, which is thrown away afterwards.
param(
    [Parameter(Mandatory)] [string]$Setup,
    [Parameter(Mandatory)] [string]$Version,
    [string]$Out = 'install-test'
)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true') { throw 'This test changes the machine (hosts file, modules, WebView2): it runs only on a GitHub Actions runner.' }

$Product = 'Microsoft ME7 Lab Hydrator'
$UninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$Product"
$Data = Join-Path $env:LOCALAPPDATA 'ME7LabHydrator'
$WebViewData = Join-Path $env:LOCALAPPDATA 'com.me7labs.hydrator'
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Out = (Resolve-Path $Out).Path
$Results = [System.Collections.Generic.List[object]]::new()

Add-Type -AssemblyName System.Drawing, System.Windows.Forms
Add-Type -Namespace E7 -Name Win -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
[DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hWnd);
'@

function Note([string]$Text) { Write-Host "  $Text" }

function Installed {
    $key = Get-ItemProperty $UninstallKey -ErrorAction SilentlyContinue
    if (-not $key) { return $null }
    $dir = "$($key.InstallLocation)".Trim('"')
    $exe = Join-Path $dir 'me7-lab-hydrator.exe'
    [pscustomobject]@{ Version = $key.DisplayVersion; Dir = $dir; Exe = $exe; Cmd = (Join-Path $dir 'me7lab.cmd') }
}

# Waits for every setup process this test started to end (the two-chip setup
# starts the one for this PC's chip).
function Wait-Setups([int]$Minutes) {
    $deadline = (Get-Date).AddMinutes($Minutes)
    do {
        Start-Sleep -Seconds 3
        $left = @(Get-Process | Where-Object { $_.ProcessName -like 'ME7-Lab-Hydrator*setup*' -or $_.ProcessName -like '*_setup' })
    } while ($left.Count -and (Get-Date) -lt $deadline)
    if ($left.Count) { throw "The installer was still running after $Minutes minutes." }
}

# A command with administrator rights taken away: runas /trustlevel:0x20000
# (Basic User) gives the same account a token without the Administrators group.
# The command goes in a .cmd file, so runas needs no quotes of its own.
function Start-Basic([string]$CommandLine) {
    $script = Join-Path $env:TEMP ('e7-basic-' + [guid]::NewGuid().ToString('N').Substring(0, 8) + '.cmd')
    if ($script -match ' ') { throw "The temporary folder's path has a space: $script" }
    Set-Content -Path $script -Value "@echo off`r`n$CommandLine`r`n" -Encoding ascii
    # Waits for runas alone: Start-Process -Wait waits for everything it
    # starts too, so an app started this way would hold the test until it ends.
    $p = Start-Process runas.exe -ArgumentList '/trustlevel:0x20000', $script -NoNewWindow -PassThru
    $null = $p.Handle
    if (-not $p.WaitForExit(60000)) { throw "runas did not return within 60 s for $CommandLine." }
    if ($p.ExitCode) { throw "runas could not start $CommandLine (exit $($p.ExitCode))." }
}

# Runs me7lab.cmd as a person does in a terminal, with a time limit, so a
# command that never ends fails its case instead of holding the whole test.
function Invoke-ME7Lab($App, [string[]]$Arguments, [int]$Seconds = 180) {
    $job = Start-Job -ScriptBlock {
        param($Cmd, $Arguments)
        $lines = & $Cmd @Arguments 2>&1 | ForEach-Object { "$_" }
        [pscustomobject]@{ Code = $LASTEXITCODE; Lines = @($lines) }
    } -ArgumentList $App.Cmd, $Arguments
    if (-not (Wait-Job $job -Timeout $Seconds)) {
        Stop-Job $job; Remove-Job $job -Force
        throw "me7lab $($Arguments -join ' ') did not finish within $Seconds s."
    }
    $result = Receive-Job $job; Remove-Job $job
    $result
}

function Install([switch]$Basic) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    if ($Basic) {
        Start-Basic "`"$Setup`" /S"
        Start-Sleep -Seconds 5
        Wait-Setups 20
    } else {
        $p = Start-Process $Setup -ArgumentList '/S' -PassThru
        if (-not $p.WaitForExit(20 * 60 * 1000)) { throw 'The installer was still running after 20 minutes.' }
        Note "Installer exit code: $($p.ExitCode)"
        if ($p.ExitCode) { throw "The installer ended with code $($p.ExitCode)." }
        Wait-Setups 5
    }
    $app = Installed
    if (-not $app -or $app.Version -ne $Version) { throw "Expected $Version to be installed, found '$($app.Version)'." }
    if (-not (Test-Path $app.Exe)) { throw "The installed app is missing: $($app.Exe)" }
    Note ("Installed {0} in {1:n0} s at {2}" -f $app.Version, $watch.Elapsed.TotalSeconds, $app.Dir)
    $app
}

function Shot([string]$Name) {
    try {
        $bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
        $bitmap = [System.Drawing.Bitmap]::new($bounds.Width, $bounds.Height)
        $g = [System.Drawing.Graphics]::FromImage($bitmap)
        $g.CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
        $bitmap.Save((Join-Path $Out "$Name.png"), [System.Drawing.Imaging.ImageFormat]::Png)
        $g.Dispose(); $bitmap.Dispose()
    } catch { Note "No screenshot: $($_.Exception.Message)" }
}

# Starts the app as a person does and waits until its window is up and
# answering: the title with this version, WebView2 running for it, the
# command line reaching the window. Then checks it is still running.
function Start-App($App, [string]$Name, [switch]$Basic) {
    $crash = Join-Path $Data 'logs\crash.log'
    $crashBefore = if (Test-Path $crash) { (Get-Item $crash).Length } else { 0 }
    if ($Basic) { Start-Basic "start `"`" `"$($App.Exe)`"" } else { Start-Process $App.Exe | Out-Null }
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $title = "$Product $Version"
    $proc = $null
    while ($watch.Elapsed.TotalSeconds -lt 90) {
        Start-Sleep -Seconds 2
        $proc = Get-Process -Name 'me7-lab-hydrator' -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowTitle -eq $title } | Select-Object -First 1
        if ($proc) { break }
    }
    $error1 = Join-Path $Data 'logs\startup-error.txt'
    if (Test-Path $error1) { throw "The app could not start: $(Get-Content $error1 -Raw)" }
    if (-not $proc) { throw "No window titled '$title' within 90 s." }
    Note ("Window '{0}' up in {1:n1} s (pid {2})" -f $title, $watch.Elapsed.TotalSeconds, $proc.Id)
    $webview = @(Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" | Where-Object { $_.ParentProcessId -eq $proc.Id })
    if (-not $webview.Count) { throw 'The window has no WebView2 process: its page cannot show.' }
    # The command line reaches the open window (session needs it).
    $answer = Invoke-ME7Lab $App 'session' 60
    if ($answer.Code) { throw "The command line could not reach the window (exit $($answer.Code)): $($answer.Lines -join ' ')" }
    Start-Sleep -Seconds 8
    Shot $Name
    if ($proc.HasExited -or (Get-Process -Id $proc.Id -ErrorAction SilentlyContinue) -eq $null) { throw 'The app ended by itself after starting.' }
    $crashNow = if (Test-Path $crash) { (Get-Item $crash).Length } else { 0 }
    if ($crashNow -gt $crashBefore) { throw "The app wrote a crash report: $(Get-Content $crash -Tail 5)" }
    $proc
}

# Closes the window as a person does: the title bar's X or the taskbar's
# Close window (WM_SYSCOMMAND SC_CLOSE), optionally while minimized.
function Close-App($Proc, [switch]$Minimized) {
    $hwnd = $Proc.MainWindowHandle
    if ($Minimized) {
        [E7.Win]::ShowWindow($hwnd, 6) | Out-Null
        Start-Sleep -Seconds 2
        if (-not [E7.Win]::IsIconic($hwnd)) { throw 'The window did not minimize.' }
    }
    $watch = [Diagnostics.Stopwatch]::StartNew()
    [E7.Win]::PostMessage($hwnd, 0x0112, [IntPtr]0xF060, [IntPtr]::Zero) | Out-Null
    if (-not $Proc.WaitForExit(20000)) { throw ("The app did not close within 20 s{0}." -f $(if ($Minimized) { ' (minimized)' } else { '' })) }
    Start-Sleep -Seconds 2
    $left = @(Get-Process -Name 'me7-lab-hydrator' -ErrorAction SilentlyContinue)
    if ($left.Count) { throw "An app process was left behind after closing (pid $($left.Id -join ', '))." }
    Note ("Closed{0} in {1:n1} s" -f $(if ($Minimized) { ' while minimized' } else { '' }), $watch.Elapsed.TotalSeconds)
}

function Uninstall($App) {
    $p = Start-Process (Join-Path $App.Dir 'uninstall.exe') -ArgumentList '/S' -PassThru
    $p.WaitForExit(120000) | Out-Null
    $deadline = (Get-Date).AddMinutes(3)
    while ((Installed) -and (Get-Date) -lt $deadline) { Start-Sleep -Seconds 3 }
    if (Installed) { throw 'The uninstaller left the app registered.' }
    Start-Sleep -Seconds 3
    if (Test-Path $App.Exe) { throw "The uninstaller left $($App.Exe)." }
    Note 'Uninstalled.'
}

# Nothing of the app on the machine: each case is a first install.
function Clear-App {
    Get-Process -Name 'me7-lab-hydrator' -ErrorAction SilentlyContinue | Stop-Process -Force
    $app = Installed
    if ($app) { try { Uninstall $app } catch { Note "Clean-up: $($_.Exception.Message)" } }
    foreach ($dir in $Data, $WebViewData, (Join-Path $env:LOCALAPPDATA 'E7LabHydrator')) { if (Test-Path $dir) { Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue } }
}

function Save-Logs([string]$Name) {
    $logs = Join-Path $Data 'logs'
    if (Test-Path $logs) { Copy-Item $logs (Join-Path $Out "$Name-logs") -Recurse -Force -ErrorAction SilentlyContinue }
}

function Run-Case([string]$Name, [string]$What, [scriptblock]$Body) {
    Write-Host "::group::$Name - $What"
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $result = 'passed'; $detail = ''
    try { $detail = & $Body }
    catch {
        if ($_.Exception.Data['Skip']) { $result = 'skipped' } else { $result = 'FAILED' }
        $detail = $_.Exception.Message
        Write-Host ("::{0}::$Name - $detail" -f $(if ($result -eq 'skipped') { 'notice' } else { 'error' }))
    } finally {
        Save-Logs $Name
        Clear-App
    }
    Write-Host '::endgroup::'
    $Results.Add([pscustomobject]@{ Case = $Name; What = $What; Result = $result; Seconds = [int]$watch.Elapsed.TotalSeconds; Detail = "$detail" })
}

function Skip([string]$Why) { $e = [Exception]::new($Why); $e.Data['Skip'] = $true; throw $e }

$chip = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64' -or $env:PROCESSOR_ARCHITEW6432 -eq 'ARM64') { 'ARM64' } else { 'x64' }
$os = Get-CimInstance Win32_OperatingSystem
Write-Host "Windows: $($os.Caption) $($os.Version), $chip. Testing $Setup ($Version)."
Clear-App

Run-Case 'fresh' 'Install, first start, close, start again, close while minimized, uninstall' {
    $app = Install
    $v = Invoke-ME7Lab $app 'version' 60
    if ($v.Code -or "$($v.Lines)" -notmatch [regex]::Escape($Version)) { throw "me7lab version printed '$($v.Lines)' (exit $($v.Code))." }
    $shortcut = Join-Path ([Environment]::GetFolderPath('Desktop')) "$Product.lnk"
    if (-not (Test-Path $shortcut)) { Write-Host "::warning::No desktop shortcut at $shortcut" }
    $proc = Start-App $app 'fresh-first-start'
    $check = Invoke-ME7Lab $app 'prereqs', '--check-only'
    Note "Computer check (me7lab prereqs, exit $($check.Code)):"
    $check.Lines | ForEach-Object { Note "  $_" }
    Close-App $proc
    $proc = Start-App $app 'fresh-second-start'
    Close-App $proc -Minimized
    Uninstall $app
    "first start and both closes worked"
}

Run-Case 'renamed' 'Update from 1.0.61, which had another name' {
    $oldName = 'E7 Lab Hydrator'
    $oldDir = Join-Path $env:LOCALAPPDATA $oldName
    $oldData = Join-Path $env:LOCALAPPDATA 'E7LabHydrator'
    $oldSetup = Join-Path $env:TEMP 'e7-1.0.61-setup.exe'
    Invoke-WebRequest 'https://github.com/patrick-shim/ME7-LAB-HYDRATOR/releases/download/v1.0.61/E7-Lab-Hydrator-1.0.61-windows-setup.exe' -OutFile $oldSetup -UseBasicParsing
    $p = Start-Process $oldSetup -ArgumentList '/S', '/NOPREREQS' -PassThru
    if (-not $p.WaitForExit(20 * 60 * 1000) -or $p.ExitCode) { throw "1.0.61 did not install (exit $($p.ExitCode))." }
    if (-not (Test-Path (Join-Path $oldDir 'e7-lab-hydrator.exe'))) { throw "1.0.61 is not in $oldDir." }
    New-Item -ItemType Directory -Force -Path $oldData | Out-Null
    Set-Content (Join-Path $oldData 'labs.json') '[]' -NoNewline
    Set-Content (Join-Path $oldData 'kept.txt') 'kept' -NoNewline
    $desktop = [Environment]::GetFolderPath('Desktop')
    $startMenu = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
    $hadDesktop = Test-Path (Join-Path $desktop "$oldName.lnk")
    # A pin on the taskbar is a copy of the shortcut in this folder.
    $pins = Join-Path $env:APPDATA 'Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar'
    New-Item -ItemType Directory -Force -Path $pins | Out-Null
    $pin = Join-Path $pins "$oldName.lnk"
    Copy-Item (Join-Path $startMenu "$oldName.lnk") $pin
    # As the app's own updater starts it.
    $p = Start-Process $Setup -ArgumentList '/P', '/UPDATE' -PassThru
    if (-not $p.WaitForExit(20 * 60 * 1000) -or $p.ExitCode) { throw "The update ended with code $($p.ExitCode)." }
    Wait-Setups 5
    $app = Installed
    if (-not $app -or $app.Version -ne $Version) { throw "Expected $Version after the update, found '$($app.Version)'." }
    foreach ($gone in $oldDir, "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$oldName", "HKCU:\Software\Patrick Shim\$oldName", (Join-Path $startMenu "$oldName.lnk"), (Join-Path $desktop "$oldName.lnk")) {
        if (Test-Path $gone) { throw "The update left $gone." }
    }
    if (-not (Test-Path (Join-Path $startMenu "$Product.lnk"))) { throw 'No Start menu entry under the new name.' }
    if ($hadDesktop -and -not (Test-Path (Join-Path $desktop "$Product.lnk"))) { throw 'The desktop shortcut did not move to the new name.' }
    if (-not (Test-Path $pin)) { throw 'The update removed the pin on the taskbar.' }
    $opens = (New-Object -ComObject WScript.Shell).CreateShortcut($pin).TargetPath
    if (-not (Test-Path $opens) -or (Split-Path $opens -Leaf) -ne 'me7-lab-hydrator.exe') { throw "The pin on the taskbar opens $opens." }
    Remove-Item $pin
    $proc = Start-App $app 'renamed'
    if (Test-Path $oldData) { throw "The data is still in $oldData." }
    if ((Get-Content (Join-Path $Data 'kept.txt') -Raw) -ne 'kept') { throw "The data did not move to $Data." }
    Close-App $proc
    Uninstall $app
    'one app under the new name, with its data'
}

Run-Case 'no-admin' 'Install and start without administrator rights' {
    $groups = Join-Path $env:TEMP 'e7-basic-groups.txt'
    Remove-Item $groups -ErrorAction SilentlyContinue
    Start-Basic "whoami /groups > `"$groups`""
    Start-Sleep -Seconds 5
    $admins = Get-Content $groups -ErrorAction SilentlyContinue | Where-Object { $_ -match 'S-1-5-32-544' }
    if (-not $admins) { Skip 'This runner could not start a command without administrator rights (runas /trustlevel gave no output).' }
    if ($admins -notmatch 'deny only') { Skip "This runner's Basic User token still holds the Administrators group: $admins" }
    Note "Administrators group without rights: $($admins.Trim())"
    $app = Install -Basic
    $proc = Start-App $app 'no-admin' -Basic
    Close-App $proc
    Uninstall $app
    'installed and started as a standard user'
}

Run-Case 'gallery' 'PowerShell Gallery blocked: the install finishes and the app starts' {
    $hosts = "$env:WINDIR\System32\drivers\etc\hosts"
    $saved = Get-Content $hosts -Raw
    # The modules may come with the runner image: put them away so the
    # installer has to try the Gallery.
    $moved = @()
    $stash = Join-Path $env:TEMP 'e7-module-stash'
    try {
        $names = 'Microsoft.Graph.Authentication', 'ExchangeOnlineManagement'
        # Both PowerShells: the app uses PowerShell 7, which also sees the
        # Windows PowerShell module folders. A module's folder is its name,
        # with or without a version folder inside.
        $list = "Get-Module -ListAvailable $($names -join ',') | ForEach-Object { if ((Split-Path -Leaf `$_.ModuleBase) -eq `$_.Name) { `$_.ModuleBase } else { Split-Path -Parent `$_.ModuleBase } }"
        $found = foreach ($shell in 'pwsh.exe', 'powershell.exe') { & $shell -NoProfile -Command $list }
        foreach ($m in @($found | Where-Object { $_ -and (Test-Path $_) } | Sort-Object -Unique)) {
            $to = Join-Path $stash ([guid]::NewGuid().ToString('N'))
            New-Item -ItemType Directory -Force -Path $to | Out-Null
            Move-Item $m $to
            $moved += @{ from = $m; to = (Join-Path $to (Split-Path -Leaf $m)) }
        }
        $left = & pwsh.exe -NoProfile -Command "Get-Module -ListAvailable $($names -join ',') | ForEach-Object ModuleBase"
        if ($left) { throw "These modules could not be put away: $($left -join ', ')" }
        Note "Modules put away: $($moved.Count)"
        $block = @('www.powershellgallery.com', 'powershellgallery.com', 'psg-prod-eastus.azureedge.net', 'psg-prod-centralus.azureedge.net', 'onegetcdn.azureedge.net', 'az818661.vo.msecnd.net', 'cdn.powershellgallery.com') | ForEach-Object { "0.0.0.0 $_" }
        Add-Content -Path $hosts -Value ("`r`n" + ($block -join "`r`n"))
        ipconfig /flushdns | Out-Null
        $reachable = $true
        try { Invoke-WebRequest 'https://www.powershellgallery.com/api/v2' -TimeoutSec 15 -UseBasicParsing | Out-Null } catch { $reachable = $false }
        if ($reachable) { throw 'The Gallery is still reachable: the block did not work.' }
        Note 'Gallery blocked.'
        $app = Install
        $log = Join-Path $Data 'logs\prerequisites.log'
        if (Test-Path $log) { Note 'prerequisites.log:'; Get-Content $log -Tail 30 | ForEach-Object { Note "  $_" } }
        $proc = Start-App $app 'gallery-blocked'
        Close-App $proc
        Uninstall $app
        'installed and started with the Gallery blocked'
    } finally {
        Set-Content -Path $hosts -Value $saved -NoNewline
        ipconfig /flushdns | Out-Null
        foreach ($m in $moved) { if (-not (Test-Path $m.from)) { Move-Item $m.to $m.from } }
    }
}

Run-Case 'no-webview2' 'WebView2 missing: the installer adds it and the app starts' {
    function WebView2Version {
        foreach ($k in 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}', 'HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}', 'HKCU:\Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}') {
            $pv = (Get-ItemProperty $k -ErrorAction SilentlyContinue).pv
            if ($pv -and $pv -ne '0.0.0.0') { return $pv }
        }
        $null
    }
    $have = WebView2Version
    Note "WebView2 before: $have"
    if ($have) {
        $setups = @(Get-ChildItem "${env:ProgramFiles(x86)}\Microsoft\EdgeWebView\Application\*\Installer\setup.exe", "$env:ProgramFiles\Microsoft\EdgeWebView\Application\*\Installer\setup.exe" -ErrorAction SilentlyContinue)
        foreach ($s in $setups) {
            $p = Start-Process $s.FullName -ArgumentList '--uninstall', '--msedgewebview', '--system-level', '--verbose-logging', '--force-uninstall' -PassThru
            $p.WaitForExit(300000) | Out-Null
        }
        Start-Sleep -Seconds 5
        $have = WebView2Version
        if ($have) { Skip "WebView2 $have cannot be removed on this Windows (it is part of the system here), so a PC without it cannot be tried." }
        Note 'WebView2 removed.'
    }
    $app = Install
    $now = WebView2Version
    if (-not $now) { throw 'The installer did not add WebView2.' }
    Note "WebView2 after install: $now"
    $proc = Start-App $app 'no-webview2'
    Close-App $proc
    Uninstall $app
    "the installer added WebView2 $now and the app started"
}

$summary = @("### Windows $chip install test ($($os.Caption))", '', '| Case | What | Result | Time | Detail |', '|---|---|---|---|---|')
foreach ($r in $Results) { $summary += "| $($r.Case) | $($r.What) | $($r.Result) | $($r.Seconds) s | $($r.Detail -replace '\|', '/' -replace '[\r\n]+', ' ') |" }
$summary | ForEach-Object { Write-Host $_ }
if ($env:GITHUB_STEP_SUMMARY) { $summary | Add-Content -Path $env:GITHUB_STEP_SUMMARY }
$failed = @($Results | Where-Object Result -eq 'FAILED')
if ($failed.Count) { throw "$($failed.Count) install case(s) failed: $($failed.Case -join ', ')" }
