# Microsoft ME7 Lab Hydrator: prerequisites, run by the Windows installer.
#
# 1. WebView2 (Windows): the runtime the app's window uses, and the only
#    thing here the app needs. Windows 11 has it; when it is missing,
#    Microsoft's installer adds it.
# 2. PowerShell 7 (optional): installs the latest long-term release (MSI from
#    the official PowerShell repository, signature and hash checked) when it
#    is missing or older than 7.2; a newer one is left as it is. Windows asks
#    for administrator approval for this one step, so it is skipped where
#    Windows would refuse anyway (a standard user on a PC that denies
#    elevation). When it cannot be installed it is a note, never a failure:
#    the app runs tenant setup itself and uses Windows PowerShell otherwise.
# 3. Two optional PowerShell modules, for the current user only:
#    ExchangeOnlineManagement (the app's Purview check) and
#    Microsoft.Graph.Authentication (bootstrap.ps1, for people who set up a
#    tenant by hand), from the organisation's own feed or the PowerShell
#    Gallery.
#
# Every install is checked afterwards: PowerShell 7 must start and report its
# version, and each module must load. A download or install that fails is
# tried again (3 tries, waiting longer each time); a declined administrator
# prompt is not asked again.
#
# Nothing here can fail the installation: whatever is still missing, the app
# reports when it starts. Each item has a short detail for the installer's
# row and a hint: one or two sentences that say why and what to do. Everything is logged to
# %LOCALAPPDATA%\ME7LabHydrator\logs\prerequisites.log (on a Mac:
# ~/Library/Application Support/ME7LabHydrator/logs).
#
# Also run by `cli prereqs` (Windows and Mac). -CheckOnly installs nothing
# and only reports. -StatusFile writes each item's state to an INI file as it
# changes, which the installer's "Getting your PC ready" page shows live,
# in the installer's language with -Lang ko or ja (prereqs-text.json next to
# this script; the console, the log and the app's lines stay in English). The
# last line is ME7LAB-RESULT:{json} for the app.
param([switch]$SkipPowerShell, [switch]$CheckOnly, [string]$StatusFile, [string]$Lang = '')
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
# Each of these can be refused where a policy limits PowerShell (constrained
# language); the check still runs without them.
# UTF-8 output, so a name such as a user folder with accents reaches the app intact.
try { [Console]::OutputEncoding = [Text.Encoding]::UTF8 } catch { }
try { [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12 } catch { }
# A company proxy that asks for the Windows sign-in gets it.
try { [Net.WebRequest]::DefaultWebProxy.Credentials = [Net.CredentialCache]::DefaultNetworkCredentials } catch { }
if ($PSVersionTable.PSVersion.Major -ge 6) { try { [System.Net.Http.HttpClient]::DefaultProxy.Credentials = [Net.CredentialCache]::DefaultNetworkCredentials } catch { } }

$OnWindows = $env:OS -eq 'Windows_NT'
$dataRoot = if ($env:LOCALAPPDATA) { $env:LOCALAPPDATA } elseif ($HOME) { Join-Path $HOME 'Library/Application Support' } else { [IO.Path]::GetTempPath() }
$logDir = Join-Path $dataRoot 'ME7LabHydrator/logs'
New-Item -ItemType Directory -Force -Path $logDir | Out-Null
$log = Join-Path $logDir 'prerequisites.log'
# Straight to the console, not the pipeline, so a function that reports
# progress still returns only its value.
function Say([string]$Text) {
    [Console]::Out.WriteLine($Text)
    Add-Content -Path $log -Value ('{0:u} {1}' -f (Get-Date).ToUniversalTime(), $Text) -ErrorAction SilentlyContinue
}

$Modules = @('Microsoft.Graph.Authentication', 'ExchangeOnlineManagement')
$Result = [ordered]@{ powershell = ''; modules = [ordered]@{}; webview2 = ''; versions = [ordered]@{}; details = [ordered]@{} }
$Tries = 3
$Waits = @(0, 4, 10)   # seconds before each try

# --- live status for the installer page ------------------------------------
# One INI section per item: state (waiting, working, present, installed,
# missing, failed, skipped; for the optional items also optional, not
# installed, and blocked, the PowerShell Gallery is blocked), detail (a few
# words for the row), hint (one or two sentences: why, and what to do) and
# retry (1 when trying again can help, 0 when it cannot). [run] state is
# running until the very end, then done.
$Steps = [ordered]@{}
foreach ($key in @('webview2', 'powershell') + $Modules) { $Steps[$key] = @{ state = 'waiting'; detail = 'Waiting...'; hint = ''; retry = '' } }

# The installer page's text in its language: prereqs-text.json maps each
# English text, or template with {0}, {1}..., to Korean and Japanese. Text
# with no match stays English. Operators only, so it works where a policy
# limits PowerShell (constrained language).
$script:TrExact = @{}
$script:TrTemplates = @()
if ($StatusFile -and $Lang -in 'ko', 'ja') {
    try {
        $all = Get-Content -Raw -Encoding UTF8 -Path (Join-Path $PSScriptRoot 'prereqs-text.json') | ConvertFrom-Json
        foreach ($p in $all.$Lang.PSObject.Properties) {
            if ($p.Name -match '\{\d+\}') {
                $pieces = $p.Name -split '\{\d+\}'
                $escaped = foreach ($piece in $pieces) { ($piece -replace '\{\{', '{' -replace '\}\}', '}') -replace '([\\.*+?^$(){}|\[\]])', '\$1' }
                $script:TrTemplates += @{ pattern = '^' + ($escaped -join '([\s\S]*?)') + '$'; text = $p.Value; literal = ($pieces -join '').Length }
            } else {
                $script:TrExact[$p.Name] = $p.Value
            }
        }
        # The most specific template first.
        $script:TrTemplates = @($script:TrTemplates | Sort-Object -Property @{ Expression = { $_.literal }; Descending = $true })
    } catch { $script:TrExact = @{}; $script:TrTemplates = @() }
}

function Tr([string]$Text, [int]$Depth = 0) {
    $core = $Text.Trim()
    if (-not $core -or $Depth -gt 3 -or ($script:TrExact.Count -eq 0 -and $script:TrTemplates.Count -eq 0)) { return $Text }
    $lead = if ($Text -match '^\s+') { $Matches[0] } else { '' }
    $tail = if ($Text -match '\s+$') { $Matches[0] } else { '' }
    if ($script:TrExact.ContainsKey($core)) { return $lead + $script:TrExact[$core] + $tail }
    foreach ($t in $script:TrTemplates) {
        if ($core -match $t.pattern) {
            $found = $Matches.Clone()
            $out = $t.text
            for ($i = 1; $found.ContainsKey($i); $i++) { $out = $out -replace ('\{' + ($i - 1) + '\}'), ((Tr $found[$i] ($Depth + 1)) -replace '\$', '$$$$') }
            return $lead + ($out -replace '\{\{', '{' -replace '\}\}', '}') + $tail
        }
    }
    # Several sentences: each one on its own.
    $parts = $core -split '(?<=[.!?:)])\s+(?=[A-Z"(])'
    if ($parts.Count -lt 2) { return $Text }
    $joined = ''
    foreach ($part in $parts) {
        $one = Tr $part ($Depth + 1)
        $joined = if (-not $joined) { $one } elseif ($Lang -eq 'ja' -and $joined -match '[\u3002\u300D\uFF09]$') { $joined + $one } else { $joined + ' ' + $one }
    }
    return $lead + $joined + $tail
}

function Write-Status([string]$Run = 'running') {
    if (-not $StatusFile) { return }
    $lines = @('[run]', "state=$Run")
    foreach ($key in $Steps.Keys) {
        $lines += "[$key]"
        $lines += 'state=' + $Steps[$key].state
        $lines += 'detail=' + ((Tr $Steps[$key].detail) -replace '[\r\n]+', ' ')
        $lines += 'hint=' + ((Tr $Steps[$key].hint) -replace '[\r\n]+', ' ')
        $lines += 'retry=' + $Steps[$key].retry
    }
    # Written whole, then moved into place, so the page never reads half a file.
    $tmp = "$StatusFile.tmp"
    for ($i = 0; $i -lt 5; $i++) {
        try {
            Set-Content -Path $tmp -Value $lines -Encoding Unicode
            Move-Item -Path $tmp -Destination $StatusFile -Force
            return
        } catch { Start-Sleep -Milliseconds 100 }
    }
}

$Labels = @{ webview2 = 'WebView2 runtime'; powershell = 'PowerShell 7'; 'Microsoft.Graph.Authentication' = 'Microsoft Graph module'; ExchangeOnlineManagement = 'Exchange Online module' }
# A module's product, for a sentence that goes on after "module" (a translation
# then finds where the name ends).
$Products = @{ 'Microsoft.Graph.Authentication' = 'Microsoft Graph'; ExchangeOnlineManagement = 'Exchange Online' }
$Attempt = @{}

# The same change as a machine line for the app's ready check:
# ME7LAB-ITEM: {"id","label","state","detail","attempt","of"}, where state is
# checking, installing, verifying, ready, failed or skipped. The app has room
# for the whole sentence, so it gets the hint when there is one.
function Write-Item([string]$Key, [string]$State, [string]$Detail, [string]$Row = '') {
    # In a check, something simply absent is "missing": Fix everything adds it.
    if ($CheckOnly -and $State -in 'optional', 'missing' -and $Row -like 'Not on this*') { $State = 'missing' }
    $item = switch ($State) {
        'working' { if ($Detail -match '^(Checking that|Verifying)') { 'verifying' } elseif ($Detail -match '^(Checking|Looking)') { 'checking' } else { 'installing' } }
        'present' { 'ready' }
        'installed' { 'ready' }
        'missing' { if ($CheckOnly) { 'missing' } else { 'failed' } }
        'optional' { 'failed' }
        'blocked' { 'skipped' }
        'waiting' { return }
        default { $State }
    }
    $id = if ($Key -in $Modules) { "module:$Key" } else { $Key }
    $try = if ($Attempt[$Key]) { $Attempt[$Key] } else { 1 }
    $json = [ordered]@{ id = $id; label = $Labels[$Key]; state = $item; detail = $Detail; attempt = $try; of = $Tries } | ConvertTo-Json -Compress
    [Console]::Out.WriteLine("ME7LAB-ITEM: $json")
}

function Set-Step([string]$Key, [string]$State, [string]$Detail, [string]$Hint = '', [string]$Retry = '') {
    $Steps[$Key] = @{ state = $State; detail = $Detail; hint = $Hint; retry = $Retry }
    Write-Status
    Write-Item $Key $State $(if ($Hint) { $Hint } else { $Detail }) $Detail
}

# The first line of an error, at most about 120 characters: for a hint.
function Short([string]$Text) {
    $line = (("$Text" -split "[\r\n]+") | Where-Object { $_.Trim() } | Select-Object -First 1)
    if (-not $line) { return 'no reason given' }
    $line = $line.Trim().TrimEnd('.')
    if ($line.Length -gt 120) { $line = $line.Substring(0, 117) + '...' }
    return $line
}

# An error that trying again cannot fix, such as a declined administrator prompt.
function Stop-Retrying([string]$Message) {
    $e = [Exception]::new($Message)
    $e.Data['NoRetry'] = $true
    throw $e
}

# Runs $Action up to $Tries times, waiting longer before each new try, and
# shows the try on the page. Returns what $Action returns; throws the last error.
function Invoke-Retry([string]$Key, [string]$What, [scriptblock]$Action) {
    for ($try = 1; $try -le $Tries; $try++) {
        $Attempt[$Key] = $try
        if ($try -gt 1) {
            Set-Step $Key 'working' "$What, try $try of $Tries..."
            Start-Sleep -Seconds $Waits[$try - 1]
        }
        try { return (& $Action) }
        catch {
            $message = $_.Exception.Message
            if ($_.Exception.Data['NoRetry'] -or $try -eq $Tries) { throw }
            Say "  $What did not work (try $try of $Tries): $message. Trying again in $($Waits[$try]) seconds."
            Set-Step $Key 'working' "$What did not work, trying again in $($Waits[$try]) s..."
        }
    }
}

# Microsoft's signature on a download, or an error.
function Assert-Microsoft([string]$Path) {
    $sig = Get-AuthenticodeSignature $Path
    if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation') {
        throw 'the download is not signed by Microsoft'
    }
}

# --- WebView2 --------------------------------------------------------------
function Get-WebView2Version {
    $id = '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
    foreach ($key in @("HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\$id", "HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients\$id", "HKCU:\Software\Microsoft\EdgeUpdate\Clients\$id")) {
        $pv = (Get-ItemProperty -Path $key -Name pv -ErrorAction SilentlyContinue).pv
        if ($pv -and $pv -ne '0.0.0.0') { return [string]$pv }
    }
    return $null
}

function Install-WebView2 {
    Set-Step 'webview2' 'working' 'Checking...'
    $have = Get-WebView2Version
    if ($have) {
        Say "WebView2 $have found."
        $Result.webview2 = $have
        Set-Step 'webview2' 'present' "Already there - $have"
        return
    }
    if ($CheckOnly) {
        Say 'WebView2 is missing.'
        $Result.webview2 = 'missing'
        Set-Step 'webview2' 'missing' 'Not on this PC' "The app's window needs the Microsoft Edge WebView2 Runtime. Fix everything (or the installer) adds it, or install it from Company Portal or https://go.microsoft.com/fwlink/p/?LinkId=2124703."
        return
    }
    Say 'WebView2 is missing; installing it from Microsoft...'
    $dir = Join-Path $env:TEMP ('me7lab-webview2-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $setup = Join-Path $dir 'MicrosoftEdgeWebview2Setup.exe'
    try {
        Invoke-Retry 'webview2' 'Installing WebView2' {
            Set-Step 'webview2' 'working' 'Downloading from Microsoft...'
            Invoke-WebRequest -Uri 'https://go.microsoft.com/fwlink/p/?LinkId=2124703' -OutFile $setup -UseBasicParsing -TimeoutSec 300
            Assert-Microsoft $setup
            Set-Step 'webview2' 'working' 'Installing...'
            $p = Start-Process -FilePath $setup -ArgumentList '/silent', '/install' -Wait -PassThru
            if (-not (Get-WebView2Version)) { throw "the WebView2 installer ended with code $($p.ExitCode)" }
        }
        $have = Get-WebView2Version
        Say "WebView2 $have installed."
        $Result.webview2 = $have
        Set-Step 'webview2' 'installed' "Installed - $have"
    } catch {
        $reason = $_.Exception.Message
        Say "WebView2 was not installed: $reason. The app needs it to open; install it from https://go.microsoft.com/fwlink/p/?LinkId=2124703"
        $Result.webview2 = 'missing'
        $Result.details['webview2'] = $reason
        Set-Step 'webview2' 'failed' 'Not installed' "The app's window needs WebView2, and it could not be installed ($(Short $reason)). Install `"Microsoft Edge WebView2 Runtime`" from Company Portal or https://go.microsoft.com/fwlink/p/?LinkId=2124703, or ask IT." '1'
    } finally {
        Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
    }
}

# --- PowerShell 7 ----------------------------------------------------------
function Find-Pwsh {
    $candidates = @()
    $cmd = Get-Command $(if ($OnWindows) { 'pwsh.exe' } else { 'pwsh' }) -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($cmd) { $candidates += $cmd.Source }
    if ($OnWindows) {
        foreach ($root in @($env:ProgramW6432, $env:ProgramFiles) | Where-Object { $_ }) {
            $candidates += (Join-Path $root 'PowerShell\7\pwsh.exe')
        }
    } else {
        $candidates += @('/usr/local/bin/pwsh', '/opt/homebrew/bin/pwsh', '/usr/local/microsoft/powershell/7/pwsh')
    }
    foreach ($path in $candidates) { if (Test-Path $path) { return $path } }
    return $null
}

# The version PowerShell 7 reports when it starts: the check that it works.
# A pwsh.exe that an AppLocker or Application Control policy refuses is noted
# ($script:PwshBlocked) and not installed again.
$script:PwshBlocked = $false
function Get-PwshVersion([string]$Path) {
    try {
        $text = & $Path -NoProfile -NonInteractive -Command '$PSVersionTable.PSVersion.ToString()' 2>$null
        return [version](($text | Select-Object -Last 1) -replace '-.*$', '')
    } catch {
        if ($_.Exception.Message -match 'group policy|Application Control|blocked by|software restriction') { $script:PwshBlocked = $true }
        return $null
    }
}

# Can Windows ask for administrator approval here? A standard user on a PC
# whose policy automatically denies elevation (the default on Windows
# Enterprise) gets "Access is denied" and no prompt, however often it is tried.
function Test-CanElevate {
    if (-not $OnWindows) { return $true }
    try { $admin = [bool]((whoami.exe /groups) -match 'S-1-5-32-544') } catch { return $true }
    if ($admin) { return $true }
    $behavior = (Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System' -Name ConsentPromptBehaviorUser -ErrorAction SilentlyContinue).ConsentPromptBehaviorUser
    return -not ($behavior -eq 0)
}

# Waits while another program installs (Windows Update, Intune, Company
# Portal), so the approval is not asked for only to hit "another
# installation is running". Up to 10 minutes.
function Wait-WindowsInstaller {
    for ($i = 0; $i -lt 120; $i++) {
        try { [Threading.Mutex]::OpenExisting('Global\_MSIExecute').Dispose() } catch { return }
        if ($i -eq 0) { Set-Step 'powershell' 'working' 'Waiting for another install...'; Say 'Another installation is running (Windows Update or Company Portal); waiting for it to finish...' }
        Start-Sleep -Seconds 5
    }
}

function Get-Arch {
    $arch = if ($env:PROCESSOR_ARCHITEW6432) { $env:PROCESSOR_ARCHITEW6432 } else { $env:PROCESSOR_ARCHITECTURE }
    switch ($arch) { 'ARM64' { 'arm64' } 'x86' { 'x86' } default { 'x64' } }
}

# The latest long-term (LTS) release with a Windows MSI for this PC, as the
# PowerShell repository's own metadata names it. The GitHub API then gives
# its SHA256; when the API is refused (it allows 60 calls an hour per network
# address, easily used up behind a shared office connection), the Microsoft
# signature check alone guards the download. Without the metadata, the
# newest stable release from the API.
function Get-LatestMsi {
    $arch = Get-Arch
    try {
        $meta = Invoke-RestMethod -Uri 'https://raw.githubusercontent.com/PowerShell/PowerShell/master/tools/metadata.json' -TimeoutSec 30
    } catch {
        Say "The PowerShell release metadata did not answer ($($_.Exception.Message)); trying the GitHub release list."
        return Get-LatestMsiFromApi
    }
    $tag = [string](@($meta.LTSReleaseTag)[0])
    if ($tag -notmatch '^v(\d+\.\d+\.\d+)$') {
        # A changed file, or a proxy page answered with 200 instead of the JSON.
        Say "The PowerShell release metadata has no usable release tag ('$tag'); trying the GitHub release list."
        return Get-LatestMsiFromApi
    }
    $version = $Matches[1]
    $name = "PowerShell-$version-win-$arch.msi"
    $sha = ''
    try {
        $release = Invoke-RestMethod -Uri "https://api.github.com/repos/PowerShell/PowerShell/releases/tags/$tag" -Headers @{ 'User-Agent' = 'ME7LabHydrator-installer' } -TimeoutSec 30
        $asset = $release.assets | Where-Object { $_.name -eq $name } | Select-Object -First 1
        if ($asset -and $asset.digest -like 'sha256:*') { $sha = $asset.digest.Substring(7).ToUpperInvariant() }
    } catch { Say "The GitHub release API did not answer ($($_.Exception.Message)); the Microsoft signature check alone guards the download." }
    return [pscustomobject]@{
        Version = [version]$version
        Url     = "https://github.com/PowerShell/PowerShell/releases/download/$tag/$name"
        Name    = $name
        Sha256  = $sha
    }
}

function Get-LatestMsiFromApi {
    $arch = Get-Arch
    $releases = Invoke-RestMethod -Uri 'https://api.github.com/repos/PowerShell/PowerShell/releases?per_page=30' -Headers @{ 'User-Agent' = 'ME7LabHydrator-installer' } -TimeoutSec 30
    foreach ($release in $releases) {
        if ($release.prerelease -or $release.draft) { continue }
        $asset = $release.assets | Where-Object { $_.name -match "-win-$arch\.msi$" } | Select-Object -First 1
        if ($asset) {
            return [pscustomobject]@{
                Version = [version]($release.tag_name.TrimStart('v'))
                Url     = $asset.browser_download_url
                Name    = $asset.name
                Sha256  = if ($asset.digest -like 'sha256:*') { $asset.digest.Substring(7).ToUpperInvariant() } else { '' }
            }
        }
    }
    return $null
}

# Last resort when the release cannot be looked up: winget, which every
# current Windows has. Windows asks for administrator approval.
function Install-WithWinget {
    $winget = Get-Command winget -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $winget) { throw 'the PowerShell release could not be looked up and winget is not available' }
    # Once: each try would ask for approval, also after it was declined.
    Set-Step 'powershell' 'working' 'Installing with winget. Approve the Windows prompt...'
    try {
        # Windows PowerShell turns a native program's stderr into errors: not here.
        $ErrorActionPreference = 'Continue'
        & $winget.Source install --id Microsoft.PowerShell --exact --source winget --silent --accept-package-agreements --accept-source-agreements --disable-interactivity 2>&1 | Out-Null
        $code = $LASTEXITCODE
    } finally { $ErrorActionPreference = 'Stop' }
    # An older PowerShell 7 that is still the only one was not updated.
    $pwsh = Find-Pwsh
    $now = if ($pwsh) { Get-PwshVersion $pwsh } else { $null }
    if (-not $now -or $now -lt [version]'7.2') { throw "winget could not install PowerShell 7 (it ended with code $code)" }
}

function Install-Msi($Latest) {
    $dir = Join-Path $env:TEMP ('me7lab-pwsh-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $msi = Join-Path $dir $Latest.Name
    try {
        Invoke-Retry 'powershell' 'Downloading' {
            Set-Step 'powershell' 'working' "Downloading $($Latest.Version)..."
            Say "Downloading PowerShell $($Latest.Version) ($($Latest.Name))..."
            Invoke-WebRequest -Uri $Latest.Url -OutFile $msi -UseBasicParsing -TimeoutSec 600
            Assert-Microsoft $msi
            if ($Latest.Sha256 -and (Get-FileHash $msi -Algorithm SHA256).Hash -ne $Latest.Sha256) {
                throw 'the download does not match its published SHA256'
            }
        }
        $msiLog = Join-Path $logDir 'powershell7-msi.log'
        Invoke-Retry 'powershell' 'Installing' {
            Wait-WindowsInstaller
            Set-Step 'powershell' 'working' 'Approve the Windows prompt...'
            Say "Installing PowerShell $($Latest.Version). Windows asks for administrator approval for this step (if no prompt shows, click the flashing shield on the taskbar)..."
            $msiArgs = @('/i', "`"$msi`"", '/passive', '/norestart', '/l*v', "`"$msiLog`"", 'ADD_PATH=1', 'REGISTER_MANIFEST=1', 'USE_MU=1', 'ENABLE_MU=1')
            # Owned by the app's window when the app runs this (Fix
            # everything), so the approval prompt comes to the front. Where a
            # policy limits PowerShell to its own commands, Start-Process.
            $info = $null
            if ($env:ME7LAB_OWNER_HWND -match '^\d+$') {
                try {
                    $info = New-Object System.Diagnostics.ProcessStartInfo 'msiexec.exe', ($msiArgs -join ' ')
                    $info.Verb = 'runas'
                    $info.UseShellExecute = $true
                    $info.ErrorDialog = $true
                    $info.ErrorDialogParentHandle = [IntPtr][long]$env:ME7LAB_OWNER_HWND
                } catch { $info = $null }
            }
            try {
                if ($info) { $p = [System.Diagnostics.Process]::Start($info); $p.WaitForExit() }
                else { $p = Start-Process -FilePath 'msiexec.exe' -ArgumentList $msiArgs -Verb RunAs -Wait -PassThru }
            }
            catch {
                # 1223: the person chose No. 5: Windows refused without asking
                # (a standard user where elevation is denied).
                $native = $_.Exception.InnerException
                if (-not $native) { $native = $_.Exception }
                $code = $native.NativeErrorCode
                if ($code -eq 1223 -or $_.Exception.Message -match 'cancel') { Stop-Retrying 'administrator approval was declined' }
                if ($code -eq 5 -or $_.Exception.Message -match 'access is denied') { Stop-Retrying 'it needs an administrator, and Windows does not allow one here' }
                throw
            }
            $code = $p.ExitCode
            # Codes a retry cannot change (Windows Installer's own numbers).
            $final = @{
                1602 = 'the PowerShell installer was cancelled'
                1603 = 'its installer stopped, often because a restart is pending; restart the PC, then try again in the app'
                1625 = 'your organisation does not allow installing programs on this PC'
                1633 = 'this installer does not fit this PC'
                1638 = 'another version of PowerShell 7 is installed'
                1639 = 'Windows Installer refused the command'
                1643 = 'your organisation does not allow installing programs on this PC'
            }
            if ($final.ContainsKey($code)) {
                Say "Windows Installer ended with code $code (details: $msiLog)."
                Stop-Retrying $final[$code]
            }
            if ($code -eq 3010) { Say 'PowerShell 7 is installed; Windows wants a restart when convenient.' }
            elseif ($code -ne 0) {
                throw $(if ($code -eq 1618) { 'another installation is running' } else { "the installer ended with code $code (details: powershell7-msi.log in the log folder)" })
            }
        }
    } finally {
        Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
    }
}

function Install-PowerShell7 {
    Set-Step 'powershell' 'working' 'Checking...'
    $pwsh = Find-Pwsh
    $have = if ($pwsh) { Get-PwshVersion $pwsh } else { $null }
    # A working PowerShell 7 is used as it is: Windows does not need a newer
    # one, and upgrading it would ask for administrator approval each time.
    if ($have -and $have -ge [version]'7.2') {
        Say "PowerShell $have found; the app uses it as it is."
        return
    }
    if ($have) { Say "PowerShell $have found; the app uses 7.2 or later." } else { Say 'PowerShell 7 is not installed.' }
    if ($script:PwshBlocked) {
        $Result.details['powershell'] = 'your organisation blocks PowerShell 7 on this PC'
        $script:PwshNoRetry = $true
        Say 'PowerShell 7 is there, but a policy blocks it; it is not installed again.'
        return
    }
    if (-not (Test-CanElevate)) {
        $Result.details['powershell'] = 'it needs an administrator, and Windows does not allow one here'
        $script:PwshNoRetry = $true
        Say 'PowerShell 7 needs an administrator to install, and this account cannot get one here (Windows denies elevation for standard users). Not downloaded. The app uses Windows PowerShell.'
        return
    }
    try {
        $latest = Invoke-Retry 'powershell' 'Looking up the latest version' {
            Set-Step 'powershell' 'working' 'Looking up the latest version...'
            Get-LatestMsi
        }
    } catch { $latest = $null; Say "Could not look up the latest PowerShell 7: $($_.Exception.Message)" }
    # Older than 7.2 without a version to compare: winget updates it.
    if ($have -and $latest -and $have -ge $latest.Version) {
        Say "PowerShell is up to date (latest with a Windows installer: $($latest.Version))."
        return
    }
    try {
        if ($latest) { Install-Msi $latest } else { Install-WithWinget }
    } catch {
        $reason = $_.Exception.Message
        $Result.details['powershell'] = $reason
        if ($_.Exception.Data['NoRetry']) { $script:PwshNoRetry = $true }
        if ($have) { Say "PowerShell 7 was not updated: $reason. PowerShell $have stays." }
        else { Say "PowerShell 7 was not installed: $reason. The app can use Windows PowerShell instead; to add PowerShell 7 later run: winget install --id Microsoft.PowerShell --source winget" }
        return
    }
    # The check that it worked: PowerShell 7 starts and reports its version.
    $pwsh = Find-Pwsh
    $now = if ($pwsh) { Get-PwshVersion $pwsh } else { $null }
    if ($now -and (-not $have -or $now -gt $have)) { Say "PowerShell $now installed and starts." ; $script:PwshInstalled = $true }
    else { $Result.details['powershell'] = 'installed, but PowerShell 7 does not start'; Say 'The PowerShell 7 installer finished, but PowerShell 7 does not start.' }
}

# --- PowerShell modules ----------------------------------------------------
# The ExchangeOnlineManagement versions each PowerShell can load (Microsoft
# Learn, "About the Exchange Online PowerShell module"): 3.10.0 and later
# need PowerShell 7.6 (.NET 10), 3.5.0 to 3.9.2 need 7.4, and Windows
# PowerShell 5.1 loads every version. The app's Purview check needs 3.8.0 or
# later (Connect-IPPSSession -AccessToken).
$ExoMinimum = '3.8.0'
function Get-ExoRange([version]$ShellVersion) {
    if ($ShellVersion.Major -lt 6 -or $ShellVersion -ge [version]'7.6') { return @{ Supported = $true; Max = '' } }
    if ($ShellVersion -ge [version]'7.4') { return @{ Supported = $true; Max = '3.9.2' } }
    return @{ Supported = $false; Max = '' }
}

$Purpose = @{
    ExchangeOnlineManagement = 'It is optional: the app reads the Purview settings with or without it.'
    'Microsoft.Graph.Authentication' = 'It is optional: only for running tenant setup by hand, outside the app.'
}

# Runs a short script in another PowerShell (pwsh or Windows PowerShell);
# encoded, so no quoting is lost between the two. -Fresh: with the module
# path a PowerShell 7 started by the app has (this script runs in Windows
# PowerShell, whose own user module folder a child would otherwise inherit).
function Invoke-In([string]$Shell, [string]$Code, [switch]$Fresh) {
    $prelude = "`$ErrorActionPreference = 'Stop'; `$ProgressPreference = 'SilentlyContinue'; if (`$PSStyle) { `$PSStyle.OutputRendering = 'PlainText' }; try { [Console]::OutputEncoding = [Text.Encoding]::UTF8 } catch { }; try { [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12 } catch { }; try { [Net.WebRequest]::DefaultWebProxy.Credentials = [Net.CredentialCache]::DefaultNetworkCredentials } catch { }; if (`$PSVersionTable.PSVersion.Major -ge 6) { try { [System.Net.Http.HttpClient]::DefaultProxy.Credentials = [Net.CredentialCache]::DefaultNetworkCredentials } catch { } }`n"
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($prelude + $Code))
    $saved = $env:PSModulePath
    try {
        if ($Fresh -and $OnWindows) {
            try { $env:PSModulePath = (@([Environment]::GetEnvironmentVariable('PSModulePath', 'User'), [Environment]::GetEnvironmentVariable('PSModulePath', 'Machine')) | Where-Object { $_ }) -join ';' } catch { }
        }
        $ErrorActionPreference = 'Continue'
        $out = & $Shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand $encoded 2>&1
    } finally { $ErrorActionPreference = 'Stop'; $env:PSModulePath = $saved }
    return @($out | ForEach-Object { "$_".Trim() } | Where-Object { $_ })
}

# Is a usable version there, and does it load? OK <version>, MISSING,
# OLD <version> (older than $Min), NEW <version> (newer than this PowerShell
# can load), or BROKEN <why>. $script:LastBase is where it loads from.
function Test-Module([string]$Shell, [string]$Name, [string]$Min = '', [string]$Max = '', [switch]$Fresh) {
    $out = Invoke-In $Shell -Fresh:$Fresh @"
try {
    `$all = @(Get-Module -ListAvailable -Name '$Name' | Sort-Object Version -Descending)
    if (-not `$all) { 'ME7MOD MISSING'; return }
    `$ok = @(`$all | Where-Object { ('$Min' -eq '' -or `$_.Version -ge [version]'$Min') -and ('$Max' -eq '' -or `$_.Version -le [version]'$Max') })
    if (-not `$ok) {
        if ('$Min' -ne '' -and `$all[0].Version -lt [version]'$Min') { 'ME7MOD OLD ' + `$all[0].Version } else { 'ME7MOD NEW ' + `$all[0].Version }
        return
    }
    Import-Module -Name `$ok[0].Path -ErrorAction Stop -WarningAction SilentlyContinue
    'ME7MOD BASE ' + `$ok[0].ModuleBase
    'ME7MOD OK ' + `$ok[0].Version
} catch { 'ME7MOD BROKEN ' + `$_.Exception.Message }
"@
    $base = $out | Where-Object { $_ -like 'ME7MOD BASE *' } | Select-Object -Last 1
    $script:LastBase = if ($base) { $base.Substring(11) } else { '' }
    $line = $out | Where-Object { $_ -like 'ME7MOD *' -and $_ -notlike 'ME7MOD BASE *' } | Select-Object -Last 1
    if (-not $line) {
        Add-Content -Path $log -Value ("  $Name check output: " + ($out -join ' | ')) -ErrorAction SilentlyContinue
        return 'BROKEN ' + 'PowerShell stopped while checking it (see the log)'
    }
    return $line.Substring(6)
}

function Install-OneModule([string]$Shell, [string]$Name, [string]$Max = '', [switch]$Fresh) {
    $maxArg = if ($Max) { " -MaximumVersion '$Max'" } else { '' }
    $range = if ($Max) { " -Version '[0.0.1, $Max]'" } else { '' }
    $out = Invoke-In $Shell -Fresh:$Fresh @"
try {
    if (`$PSVersionTable.PSVersion.Major -lt 6 -and -not (Get-PackageProvider -ListAvailable -Name NuGet -ErrorAction SilentlyContinue | Where-Object { `$_.Version -ge [version]'2.8.5.201' })) {
        try { Install-PackageProvider -Name NuGet -MinimumVersion 2.8.5.201 -Scope CurrentUser -Force | Out-Null }
        catch { 'ME7MOD ERROR the NuGet package provider could not be downloaded (' + `$_.Exception.Message + ')'; return }
    }
    # The organisation's own package feed first: a company that blocks the
    # public PowerShell Gallery usually registers an approved feed instead,
    # with PSResourceGet (newer) or PowerShellGet. A feed the company removed
    # is never added back.
    `$errors = @()
    if (Get-Command Get-PSResourceRepository -ErrorAction SilentlyContinue) {
        foreach (`$repo in @(Get-PSResourceRepository -ErrorAction SilentlyContinue | Where-Object { `$_.Name -ne 'PSGallery' })) {
            try {
                if (-not (Find-PSResource -Name '$Name' -Repository `$repo.Name$range -ErrorAction Stop)) { continue }
                'ME7MOD FROM ' + `$repo.Name
                Install-PSResource -Name '$Name' -Repository `$repo.Name$range -Scope CurrentUser -TrustRepository -Quiet -ErrorAction Stop
                'ME7MOD DONE'; return
            } catch { `$errors += "`$(`$repo.Name): `$(`$_.Exception.Message)" }
        }
    }
    `$repos = @(Get-PSRepository -ErrorAction SilentlyContinue)
    if (-not `$repos -and -not `$errors) { 'ME7MOD ERROR no package feed is registered on this PC (your organisation may have removed the PowerShell Gallery)'; return }
    `$ordered = @(`$repos | Where-Object { `$_.Name -ne 'PSGallery' } | Sort-Object { `$_.InstallationPolicy -ne 'Trusted' }) + @(`$repos | Where-Object { `$_.Name -eq 'PSGallery' })
    foreach (`$repo in `$ordered) {
        try {
            if (-not (Find-Module -Name '$Name' -Repository `$repo.Name$maxArg -ErrorAction Stop)) { continue }
            'ME7MOD FROM ' + `$repo.Name
            Install-Module -Name '$Name' -Scope CurrentUser -Repository `$repo.Name$maxArg -Force -AllowClobber
            'ME7MOD DONE'; return
        } catch { `$errors += "`$(`$repo.Name): `$(`$_.Exception.Message)" }
    }
    'ME7MOD ERROR ' + `$(if (`$errors) { `$errors -join '; ' } else { 'no package feed on this PC has it' })
} catch { 'ME7MOD ERROR ' + `$_.Exception.Message }
"@
    $from = $out | Where-Object { $_ -like 'ME7MOD FROM *' } | Select-Object -Last 1
    if ($from) { Say "  $Name comes from the package feed $($from.Substring(11))." }
    $line = $out | Where-Object { $_ -like 'ME7MOD *' -and $_ -notlike 'ME7MOD FROM *' } | Select-Object -Last 1
    if ($line -ne 'ME7MOD DONE') {
        if ($line) { $why = $line.Substring(12) }
        else {
            # Never a stray last line of output: the whole of it goes to the log.
            Add-Content -Path $log -Value ("  $Name install output: " + ($out -join ' | ')) -ErrorAction SilentlyContinue
            $why = 'PowerShell stopped while installing it (see the log)'
        }
        if (-not $why) { $why = 'the PowerShell Gallery did not answer' }
        # Blocked by the organisation: trying again cannot help.
        if ($why -match $BlockedPattern) { Stop-Retrying $why }
        throw $why
    }
}

# Module files in a Documents folder that OneDrive syncs can become
# online-only; "Always keep on this device" stops that.
function Set-KeepOnDevice([string]$Base) {
    if (-not $OnWindows -or -not $Base) { return }
    foreach ($root in @($env:OneDriveCommercial, $env:OneDrive, $env:OneDriveConsumer) | Where-Object { $_ }) {
        if ($Base.StartsWith($root, [StringComparison]::OrdinalIgnoreCase)) {
            $folder = Split-Path -Parent $Base
            try {
                $ErrorActionPreference = 'Continue'
                & attrib.exe +P -U "$folder" /S /D 2>&1 | Out-Null
                Say "  Its files are in OneDrive: marked 'Always keep on this device'."
            } catch { } finally { $ErrorActionPreference = 'Stop' }
            return
        }
    }
}

# The modules are optional: the app sets up the tenant without them. Some
# organisations block the PowerShell Gallery (a proxy, or Windows Security's
# network protection); then installing cannot work, however often it is tried.
$GalleryBlockedText = 'Your organisation blocks the PowerShell Gallery. Optional: the app works without it.'
# A proxy that asks for a sign-in (407) is not a block: the Windows sign-in is
# offered to it above, and a retry may get through.
$BlockedPattern = 'failed to download|unable to download|blocked|\(403\)|forbidden|forcibly closed|no package feed is registered'
$script:GalleryBlocked = $false
# The Gallery did not answer at all (offline, or no route to it).
$DownPattern = 'resolve package source|no match was found|could not be resolved|unable to connect|timed out|did not answer|package provider'
$script:GalleryDown = ''
# A module that installs but cannot load in this PowerShell: the same version
# would fail again.
$LoadPattern = 'could not load file or assembly|System\.Runtime|\.NET|is not supported'
$CloudPattern = 'cloud file|cloud operation|0x8007016A|0x80070185'

function Set-ModuleNotInstalled([string]$Name, [string]$Reason) {
    $Result.modules[$Name] = 'failed'
    if ($script:GalleryBlocked) {
        $Result.details[$Name] = $GalleryBlockedText
        Say "  $Name was not installed: $GalleryBlockedText"
        Set-Step $Name 'blocked' 'Blocked by your organisation' "Your organisation blocks the PowerShell Gallery, so the $($Labels[$Name]) was not installed. $($Purpose[$Name])" '0'
    } else {
        $Result.details[$Name] = $Reason
        Say "  $Name was not installed: $($Reason.TrimEnd('.')). It is optional; the app works without it."
        $hint = if ($Reason -match $CloudPattern) { "Your Documents folder is in OneDrive and the module's files are online-only. Connect to the internet and make sure OneDrive is running, then check again." }
                else { "The $($Labels[$Name]) was not installed: $(Short $Reason). $($Purpose[$Name])" }
        Set-Step $Name 'optional' 'Not installed (optional)' $hint '1'
    }
}

function Install-Modules([string]$Shell, [string]$Label, [version]$ShellVersion, [switch]$IsPwsh) {
    Say "Checking PowerShell modules for $Label $ShellVersion..."
    foreach ($name in $Modules) {
        $min = ''; $max = ''
        if ($name -eq 'ExchangeOnlineManagement') {
            $range = Get-ExoRange $ShellVersion
            if (-not $range.Supported) {
                Say "  $name needs PowerShell 7.4 or later (this is $ShellVersion); not installed."
                $Result.modules[$name] = 'failed'
                $Result.details[$name] = "The Exchange Online module needs PowerShell 7.4 or later, and this is $ShellVersion. $($Purpose[$name])"
                Set-Step $name 'optional' 'Needs PowerShell 7.4 (optional)' $Result.details[$name] '0'
                continue
            }
            $min = $ExoMinimum; $max = $range.Max
        }
        Set-Step $name 'working' 'Checking...'
        try {
            $state = Test-Module $Shell $name $min $max -Fresh:$IsPwsh
            if ($state -like 'OK *') {
                $version = $state.Substring(3)
                Say "  $name $version is already installed and loads."
                $Result.modules[$name] = 'present'; $Result.versions[$name] = $version
                Set-Step $name 'present' "Already there - $version"
                continue
            }
            $why = switch -Wildcard ($state) {
                'BROKEN *' { "does not load: $($state.Substring(7))" }
                'OLD *' { "version $($state.Substring(4)) is too old for the app's Purview check (it needs $min or later)" }
                'NEW *' { "version $($state.Substring(4)) needs a newer PowerShell than $ShellVersion" }
                default { 'is missing' }
            }
            if ($CheckOnly) {
                Say "  $name $why."
                $Result.modules[$name] = 'missing'
                if ($state -eq 'MISSING') {
                    Set-Step $name 'optional' 'Not on this PC (optional)' "Not installed. Fix everything installs it for your user account. $($Purpose[$name])"
                } else {
                    $Result.details[$name] = "The $($Products[$name]) module $why. Fix everything adds a version that works, for your user account; the one there stays as it is. $($Purpose[$name])"
                    if ($state -like 'BROKEN *' -and $state -match $CloudPattern) { $Result.details[$name] = "Your Documents folder is in OneDrive and the module's files are online-only. Connect to the internet and make sure OneDrive is running, then check again." }
                    Set-Step $name 'optional' $(if ($state -like 'BROKEN *') { 'Does not load (optional)' } else { 'Wrong version (optional)' }) $Result.details[$name]
                }
                continue
            }
            # The Gallery already failed for the module before: the same answer, without the wait.
            if ($script:GalleryBlocked -or $script:GalleryDown) { Set-ModuleNotInstalled $name $script:GalleryDown; continue }
            Say "  $name $why; installing it for your user from your package feed or the PowerShell Gallery..."
            Invoke-Retry $name 'Installing' {
                Set-Step $name 'working' 'Installing for your user...'
                Install-OneModule $Shell $name $max -Fresh:$IsPwsh
                # The check that it worked: the module loads.
                Set-Step $name 'working' 'Checking that it loads...'
                $after = Test-Module $Shell $name $min $max -Fresh:$IsPwsh
                if ($after -notlike 'OK *') {
                    $fail = if ($after -like 'BROKEN *') { "it does not load: $($after.Substring(7))" } else { 'it is still missing after the install' }
                    if ($fail -match $LoadPattern) { Stop-Retrying $fail }
                    throw $fail
                }
                $script:LastVersion = $after.Substring(3)
            }
            Say "  $name $script:LastVersion installed and loads."
            Set-KeepOnDevice $script:LastBase
            $Result.modules[$name] = 'installed'; $Result.versions[$name] = $script:LastVersion
            Set-Step $name 'installed' "Installed - $script:LastVersion"
        } catch {
            $reason = $_.Exception.Message
            if ($reason -match $BlockedPattern) { Say "  $name : $reason"; $script:GalleryBlocked = $true }
            # Kept for the next module without its name ("... and module name 'X'").
            elseif ($reason -match $DownPattern) { $script:GalleryDown = $reason -replace " and module name '[^']*'", '' }
            Set-ModuleNotInstalled $name $reason
        }
    }
}

# One check at a time: the installer page, the app's computer check and
# `cli prereqs` must not install the same thing at once. Refused where a
# policy limits PowerShell (constrained language): the check runs anyway.
$script:Lock = $null
try {
    $script:Lock = New-Object System.Threading.Mutex($false, 'Local\ME7LabHydratorPrereqs')
    $mine = $false
    try { $mine = $script:Lock.WaitOne(0) } catch [System.Threading.AbandonedMutexException] { $mine = $true }
    if (-not $mine) {
        Say 'Another check of this computer is running; waiting for it to finish (up to 15 minutes)...'
        # On the installer's page too, which takes a long silence for a blocked script.
        if ($StatusFile) { Set-Step 'webview2' 'working' 'Waiting for another check...' 'Another check of this computer is running, for example in the app. This one goes on when it ends.' }
        try { $mine = $script:Lock.WaitOne([TimeSpan]::FromMinutes(15)) } catch [System.Threading.AbandonedMutexException] { $mine = $true }
        if (-not $mine) { Say 'The other check is still running; going on.' ; $script:Lock = $null }
    }
} catch { $script:Lock = $null }

try {
    Say "Microsoft ME7 Lab Hydrator prerequisites check started."
    Write-Status
    if ($OnWindows) { Install-WebView2 } else { Set-Step 'webview2' 'skipped' 'Not needed on a Mac' }
    if ($OnWindows -and -not $SkipPowerShell -and -not $CheckOnly) { Install-PowerShell7 }
    $pwsh = Find-Pwsh
    $version = if ($pwsh) { Get-PwshVersion $pwsh } else { $null }
    $why = $Result.details['powershell']
    $retry = if ($script:PwshNoRetry) { '0' } else { '1' }
    $windowsPowerShell = if ($OnWindows) { Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe' } else { '' }
    if ($version) {
        $Result.powershell = "$version"
        if ($CheckOnly) { Say "PowerShell $version found." }
        if ($script:PwshInstalled) { Set-Step 'powershell' 'installed' "Installed - $version" }
        elseif ($version -lt [version]'7.2') {
            $note = if ($why) { " It could not be updated: $(Short $why)." } else { '' }
            Set-Step 'powershell' 'optional' "Version $version is old (optional)" "PowerShell $version is older than 7.2, so the app uses Windows PowerShell instead.$note It is optional; to update it, use Company Portal, ask IT, or run: winget install --id Microsoft.PowerShell --source winget" $retry
        }
        else { Set-Step 'powershell' 'present' "Already there - $version" }
        # The modules go where the app's Purview check runs: PowerShell 7.4
        # or later, else Windows PowerShell (which loads every version).
        if (-not $OnWindows -or $version -ge [version]'7.4') { Install-Modules $pwsh 'PowerShell' $version -IsPwsh }
        else { Install-Modules $windowsPowerShell 'Windows PowerShell' ([version]'5.1') }
    } else {
        $Result.powershell = 'missing'
        if (-not $OnWindows) {
            Say 'PowerShell 7 is not installed. On a Mac, install the Apple silicon .pkg (osx-arm64) from https://aka.ms/powershell-release?tag=lts, or with Homebrew run: brew install powershell. It is optional: only the Purview check uses it.'
            Set-Step 'powershell' 'optional' 'Not on this Mac (optional)' 'PowerShell 7 is optional: only the Purview check uses it. Fix everything in the app installs it, or with Homebrew run: brew install powershell.'
        } elseif ($script:PwshBlocked) {
            Set-Step 'powershell' 'optional' 'Blocked by your organisation' 'Your organisation blocks PowerShell 7 on this PC. It is optional: the app uses Windows PowerShell, which is built into Windows.' '0'
        } elseif ($pwsh -and -not $CheckOnly -and -not $SkipPowerShell -and -not $why) {
            Set-Step 'powershell' 'optional' 'Does not start (optional)' 'PowerShell 7 is on this PC but does not start. It is optional: the app uses Windows PowerShell. To repair it, reinstall it from Company Portal or ask IT.' '1'
        } elseif ($CheckOnly) {
            Say 'PowerShell 7 is not installed; the app uses Windows PowerShell.'
            Set-Step 'powershell' 'optional' 'Not on this PC (optional)' 'PowerShell 7 is optional: the app uses Windows PowerShell, which is built into Windows. To add it, choose Install on its row in the app''s computer check (Windows asks for administrator approval).'
        } elseif ($SkipPowerShell) {
            Set-Step 'powershell' 'skipped' 'Not installed (unattended install)' 'An unattended install does not install PowerShell 7, because it needs an approval prompt. It is optional: the app uses Windows PowerShell.'
        } else {
            $next = if ($retry -eq '1') { 'Choose Try again.' } else { 'Company Portal or IT can add it too.' }
            Set-Step 'powershell' 'optional' 'Not installed (optional)' "PowerShell 7 was not installed: $(Short $why). It is optional: the app uses Windows PowerShell, which is built into Windows. $next" $retry
        }
        if ($OnWindows) { Install-Modules $windowsPowerShell 'Windows PowerShell' ([version]'5.1') }
        else { foreach ($name in $Modules) { Set-Step $name 'skipped' 'Needs PowerShell 7 first' 'These optional modules need PowerShell 7 on a Mac.' } }
    }
    Say "Prerequisites check finished. Details: $log"
} catch {
    Say "Prerequisites check stopped: $($_.Exception.Message). The app checks again when it starts."
}
# Anything still marked as running did not finish.
foreach ($key in @($Steps.Keys)) { if ($Steps[$key].state -in 'waiting', 'working') { $Steps[$key] = @{ state = 'failed'; detail = 'Not finished'; hint = 'The check stopped before this item finished. Open the log to see why, or check again.'; retry = '1' } } }
Write-Status 'done'
Write-Output ('ME7LAB-RESULT:' + ($Result | ConvertTo-Json -Compress -Depth 3))
if ($script:Lock) { try { $script:Lock.ReleaseMutex() } catch { } }
exit 0
