# E7 Lab Hydrator: prerequisites, run by the Windows installer.
#
# 1. WebView2 (Windows): the runtime the app's window uses. Windows 11 has
#    it; when it is missing, Microsoft's installer adds it for this user.
# 2. PowerShell 7: installs the latest long-term release (MSI from the
#    official PowerShell repository, signature and hash checked) when it is
#    missing or older than 7.2; a newer one is left as it is. Windows asks
#    for administrator approval for this one step.
# 3. The PowerShell modules tenant setup and the Purview check use, for the
#    current user only: Microsoft.Graph.Authentication and
#    ExchangeOnlineManagement, from the PowerShell Gallery.
#
# Every install is checked afterwards: PowerShell 7 must start and report its
# version, and each module must load. A download or install that fails is
# tried again (3 tries, waiting longer each time); a declined administrator
# prompt is not asked again.
#
# Nothing here can fail the installation: whatever is still missing, tenant
# setup installs or reports later. Everything is logged to
# %LOCALAPPDATA%\E7LabHydrator\logs\prerequisites.log (on a Mac:
# ~/Library/Application Support/E7LabHydrator/logs).
#
# Also run by `cli prereqs` (Windows and Mac). -CheckOnly installs nothing
# and only reports. -StatusFile writes each item's state to an INI file as it
# changes, which the installer's "Getting your PC ready" page shows live. The
# last line is E7LAB-RESULT:{json} for the app.
param([switch]$SkipPowerShell, [switch]$CheckOnly, [string]$StatusFile)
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
$logDir = Join-Path $dataRoot 'E7LabHydrator/logs'
New-Item -ItemType Directory -Force -Path $logDir | Out-Null
$log = Join-Path $logDir 'prerequisites.log'
# Straight to the console, not the pipeline, so a function that reports
# progress still returns only its value.
function Say([string]$Text) {
    [Console]::Out.WriteLine($Text)
    Add-Content -Path $log -Value ('{0:u} {1}' -f (Get-Date), $Text) -ErrorAction SilentlyContinue
}

$Modules = @('Microsoft.Graph.Authentication', 'ExchangeOnlineManagement')
$Result = [ordered]@{ powershell = ''; modules = [ordered]@{}; webview2 = ''; versions = [ordered]@{}; details = [ordered]@{} }
$Tries = 3
$Waits = @(0, 4, 10)   # seconds before each try

# --- live status for the installer page ------------------------------------
# One INI section per item: state (waiting, working, present, installed,
# missing, failed, skipped; for the optional modules also optional, not
# installed, and blocked, the PowerShell Gallery is blocked) and detail (one
# line for people). [run] state is
# running until the very end, then done.
$Steps = [ordered]@{}
foreach ($key in @('webview2', 'powershell') + $Modules) { $Steps[$key] = @{ state = 'waiting'; detail = 'Waiting' } }

function Write-Status([string]$Run = 'running') {
    if (-not $StatusFile) { return }
    $lines = @('[run]', "state=$Run")
    foreach ($key in $Steps.Keys) {
        $lines += "[$key]"
        $lines += 'state=' + $Steps[$key].state
        $lines += 'detail=' + ($Steps[$key].detail -replace '[\r\n]+', ' ')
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
$Attempt = @{}

# The same change as a machine line for the app's ready check:
# E7LAB-ITEM: {"id","label","state","detail","attempt","of"}, where state is
# checking, installing, verifying, ready, failed or skipped.
function Write-Item([string]$Key, [string]$State, [string]$Detail) {
    $item = switch ($State) {
        'working' { if ($Detail -match '^(Checking that|Verifying)') { 'verifying' } elseif ($Detail -match '^(Checking|Looking)') { 'checking' } else { 'installing' } }
        'present' { 'ready' }
        'installed' { 'ready' }
        'missing' { 'failed' }
        'optional' { 'failed' }
        'blocked' { 'skipped' }
        'waiting' { return }
        default { $State }
    }
    $id = if ($Key -in $Modules) { "module:$Key" } else { $Key }
    $try = if ($Attempt[$Key]) { $Attempt[$Key] } else { 1 }
    $json = [ordered]@{ id = $id; label = $Labels[$Key]; state = $item; detail = $Detail; attempt = $try; of = $Tries } | ConvertTo-Json -Compress
    [Console]::Out.WriteLine("E7LAB-ITEM: $json")
}

function Set-Step([string]$Key, [string]$State, [string]$Detail) {
    $Steps[$Key] = @{ state = $State; detail = $Detail }
    Write-Status
    Write-Item $Key $State $Detail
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
        Set-Step 'webview2' 'missing' 'Not on this PC'
        return
    }
    Say 'WebView2 is missing; installing it from Microsoft...'
    $dir = Join-Path $env:TEMP ('e7lab-webview2-' + [guid]::NewGuid().ToString('N'))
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
        Set-Step 'webview2' 'failed' "Not installed: $reason"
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
function Get-PwshVersion([string]$Path) {
    try {
        $text = & $Path -NoProfile -NonInteractive -Command '$PSVersionTable.PSVersion.ToString()' 2>$null
        return [version](($text | Select-Object -Last 1) -replace '-.*$', '')
    } catch { return $null }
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
        $release = Invoke-RestMethod -Uri "https://api.github.com/repos/PowerShell/PowerShell/releases/tags/$tag" -Headers @{ 'User-Agent' = 'E7LabHydrator-installer' } -TimeoutSec 30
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
    $releases = Invoke-RestMethod -Uri 'https://api.github.com/repos/PowerShell/PowerShell/releases?per_page=30' -Headers @{ 'User-Agent' = 'E7LabHydrator-installer' } -TimeoutSec 30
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
    Invoke-Retry 'powershell' 'Installing with winget' {
        Set-Step 'powershell' 'working' 'Installing with winget. Approve the Windows prompt...'
        try {
            # Windows PowerShell turns a native program's stderr into errors: not here.
            $ErrorActionPreference = 'Continue'
            & $winget.Source install --id Microsoft.PowerShell --exact --source winget --silent --accept-package-agreements --accept-source-agreements --disable-interactivity 2>&1 | Out-Null
            $code = $LASTEXITCODE
        } finally { $ErrorActionPreference = 'Stop' }
        if (-not (Find-Pwsh)) { throw "winget could not install PowerShell 7 (it ended with code $code)" }
    }
}

function Install-Msi($Latest) {
    $dir = Join-Path $env:TEMP ('e7lab-pwsh-' + [guid]::NewGuid().ToString('N'))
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
        Invoke-Retry 'powershell' 'Installing' {
            Set-Step 'powershell' 'working' "Installing $($Latest.Version). Approve the Windows prompt..."
            Say "Installing PowerShell $($Latest.Version). Windows asks for administrator approval for this step..."
            $msiArgs = @('/i', "`"$msi`"", '/passive', '/norestart', 'ADD_PATH=1', 'REGISTER_MANIFEST=1', 'USE_MU=1', 'ENABLE_MU=1')
            try { $p = Start-Process -FilePath 'msiexec.exe' -ArgumentList $msiArgs -Verb RunAs -Wait -PassThru }
            catch {
                # 1223: the person chose No on the administrator prompt.
                $native = $_.Exception.InnerException
                if (($native -and $native.NativeErrorCode -eq 1223) -or $_.Exception.Message -match 'cancel') { Stop-Retrying 'administrator approval was declined' }
                throw
            }
            if ($p.ExitCode -eq 1602) { Stop-Retrying 'the PowerShell installer was cancelled' }
            if ($p.ExitCode -notin 0, 3010) {
                $why = if ($p.ExitCode -eq 1618) { 'another installation is running' } else { "the installer ended with code $($p.ExitCode)" }
                throw $why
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
    if ($have) { Say "PowerShell $have found; the app needs 7.2 or later." } else { Say 'PowerShell 7 is not installed.' }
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
# Runs a short script in another PowerShell (pwsh or Windows PowerShell);
# encoded, so no quoting is lost between the two.
function Invoke-In([string]$Shell, [string]$Code) {
    $prelude = "`$ErrorActionPreference = 'Stop'; `$ProgressPreference = 'SilentlyContinue'; if (`$PSStyle) { `$PSStyle.OutputRendering = 'PlainText' }; try { [Console]::OutputEncoding = [Text.Encoding]::UTF8 } catch { }; try { [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12 } catch { }; try { [Net.WebRequest]::DefaultWebProxy.Credentials = [Net.CredentialCache]::DefaultNetworkCredentials } catch { }; if (`$PSVersionTable.PSVersion.Major -ge 6) { try { [System.Net.Http.HttpClient]::DefaultProxy.Credentials = [Net.CredentialCache]::DefaultNetworkCredentials } catch { } }`n"
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($prelude + $Code))
    try {
        $ErrorActionPreference = 'Continue'
        $out = & $Shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand $encoded 2>&1
    } finally { $ErrorActionPreference = 'Stop' }
    return @($out | ForEach-Object { "$_".Trim() } | Where-Object { $_ })
}

# OK <version>, MISSING, or BROKEN <why>: is the module there, and does it load?
function Test-Module([string]$Shell, [string]$Name) {
    $out = Invoke-In $Shell @"
if (-not (Get-Module -ListAvailable -Name '$Name')) { 'E7MOD MISSING'; return }
try { Import-Module -Name '$Name' -ErrorAction Stop; 'E7MOD OK ' + (Get-Module -Name '$Name' | Select-Object -First 1).Version }
catch { 'E7MOD BROKEN ' + `$_.Exception.Message }
"@
    $line = $out | Where-Object { $_ -like 'E7MOD *' } | Select-Object -Last 1
    if (-not $line) { return "BROKEN $(($out | Select-Object -Last 1))" }
    return $line.Substring(6)
}

function Install-OneModule([string]$Shell, [string]$Name) {
    $out = Invoke-In $Shell @"
if (`$PSVersionTable.PSVersion.Major -lt 6 -and -not (Get-PackageProvider -ListAvailable -Name NuGet -ErrorAction SilentlyContinue | Where-Object { `$_.Version -ge [version]'2.8.5.201' })) {
    Install-PackageProvider -Name NuGet -MinimumVersion 2.8.5.201 -Scope CurrentUser -Force | Out-Null
}
# The organisation's own package feed first: a company that blocks the public
# PowerShell Gallery usually registers an approved feed instead. A feed the
# company removed is never added back.
`$repos = @(Get-PSRepository -ErrorAction SilentlyContinue)
if (-not `$repos) { 'E7MOD ERROR no package feed is registered on this PC (your organisation may have removed the PowerShell Gallery)'; return }
`$ordered = @(`$repos | Where-Object { `$_.Name -ne 'PSGallery' } | Sort-Object { `$_.InstallationPolicy -ne 'Trusted' }) + @(`$repos | Where-Object { `$_.Name -eq 'PSGallery' })
`$errors = @()
foreach (`$repo in `$ordered) {
    try {
        if (-not (Find-Module -Name '$Name' -Repository `$repo.Name -ErrorAction Stop)) { continue }
        'E7MOD FROM ' + `$repo.Name
        Install-Module -Name '$Name' -Scope CurrentUser -Repository `$repo.Name -Force -AllowClobber
        'E7MOD DONE'; return
    } catch { `$errors += "`$(`$repo.Name): `$(`$_.Exception.Message)" }
}
'E7MOD ERROR ' + `$(if (`$errors) { `$errors -join '; ' } else { 'no package feed on this PC has it' })
"@
    $from = $out | Where-Object { $_ -like 'E7MOD FROM *' } | Select-Object -Last 1
    if ($from) { Say "  $Name comes from the package feed $($from.Substring(11))." }
    $line = $out | Where-Object { $_ -like 'E7MOD *' -and $_ -notlike 'E7MOD FROM *' } | Select-Object -Last 1
    if ($line -ne 'E7MOD DONE') {
        $why = if ($line) { $line.Substring(12) } else { ($out | Select-Object -Last 1) }
        if (-not $why) { $why = 'the PowerShell Gallery did not answer' }
        # Blocked by the organisation: trying again cannot help.
        if ($why -match $BlockedPattern) { Stop-Retrying $why }
        throw $why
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
$DownPattern = 'resolve package source|no match was found|could not be resolved|unable to connect|timed out|did not answer'
$script:GalleryDown = ''

function Set-ModuleNotInstalled([string]$Name, [string]$Reason) {
    $Result.modules[$Name] = 'failed'
    if ($script:GalleryBlocked) {
        $Result.details[$Name] = $GalleryBlockedText
        Say "  $Name was not installed: $GalleryBlockedText"
        Set-Step $Name 'blocked' 'Blocked by your organisation. Optional'
    } else {
        $Result.details[$Name] = $Reason
        Say "  $Name was not installed: $($Reason.TrimEnd('.')). It is optional; tenant setup works without it."
        Set-Step $Name 'optional' "Not installed (optional): $Reason"
    }
}

function Install-Modules([string]$Shell, [string]$Label) {
    Say "Checking PowerShell modules for $Label..."
    foreach ($name in $Modules) {
        Set-Step $name 'working' 'Checking...'
        try {
            $state = Test-Module $Shell $name
            if ($state -like 'OK *') {
                $version = $state.Substring(3)
                Say "  $name $version is already installed and loads."
                $Result.modules[$name] = 'present'; $Result.versions[$name] = $version
                Set-Step $name 'present' "Already there - $version"
                continue
            }
            $why = if ($state -like 'BROKEN *') { "does not load: $($state.Substring(7))" } else { 'is missing' }
            if ($CheckOnly) {
                Say "  $name $why."
                if ($state -eq 'MISSING') { $Result.modules[$name] = 'missing'; Set-Step $name 'optional' 'Not on this PC (optional)' }
                else { $Result.modules[$name] = 'failed'; $Result.details[$name] = $why; Set-Step $name 'optional' 'Does not load (optional)' }
                continue
            }
            # The Gallery already failed for the module before: the same answer, without the wait.
            if ($script:GalleryBlocked -or $script:GalleryDown) { Set-ModuleNotInstalled $name $script:GalleryDown; continue }
            Say "  $name $why; installing it for your user from your package feed or the PowerShell Gallery..."
            Invoke-Retry $name 'Installing' {
                Set-Step $name 'working' 'Installing for your user...'
                Install-OneModule $Shell $name
                # The check that it worked: the module loads.
                Set-Step $name 'working' 'Checking that it loads...'
                $after = Test-Module $Shell $name
                if ($after -notlike 'OK *') { throw $(if ($after -like 'BROKEN *') { "it does not load: $($after.Substring(7))" } else { 'it is still missing after the install' }) }
                $script:LastVersion = $after.Substring(3)
            }
            Say "  $name $script:LastVersion installed and loads."
            $Result.modules[$name] = 'installed'; $Result.versions[$name] = $script:LastVersion
            Set-Step $name 'installed' "Installed - $script:LastVersion"
        } catch {
            $reason = $_.Exception.Message
            if ($reason -match $BlockedPattern) { Say "  $name : $reason"; $script:GalleryBlocked = $true }
            elseif ($reason -match $DownPattern) { $script:GalleryDown = $reason }
            Set-ModuleNotInstalled $name $reason
        }
    }
}

try {
    Say "E7 Lab Hydrator prerequisites check started."
    Write-Status
    if ($OnWindows) { Install-WebView2 } else { Set-Step 'webview2' 'skipped' 'Not needed on a Mac' }
    if ($OnWindows -and -not $SkipPowerShell -and -not $CheckOnly) { Install-PowerShell7 }
    $pwsh = Find-Pwsh
    if ($pwsh) {
        $version = Get-PwshVersion $pwsh
        $Result.powershell = if ($version) { "$version" } else { 'present' }
        if ($CheckOnly) { Say "PowerShell $($Result.powershell) found." }
        $note = if ($Result.details['powershell']) { " (update not installed: $($Result.details['powershell']))" } else { '' }
        if ($script:PwshInstalled) { Set-Step 'powershell' 'installed' "Installed - $($Result.powershell)" }
        elseif ($version -and $version -lt [version]'7.2') { Set-Step 'powershell' 'failed' "Version $($Result.powershell) is older than 7.2, which the app needs$note. Run the installer again, or: winget install --id Microsoft.PowerShell --source winget" }
        else { Set-Step 'powershell' 'present' "Already there - $($Result.powershell)$note" }
        Install-Modules $pwsh 'PowerShell 7'
    } else {
        $Result.powershell = 'missing'
        if (-not $OnWindows) {
            Say 'PowerShell 7 is not installed. On a Mac, install the Apple silicon .pkg (osx-arm64) from https://aka.ms/powershell-release?tag=lts, or with Homebrew run: brew install powershell. It is optional: only the Purview check uses it.'
            Set-Step 'powershell' 'missing' 'Not on this Mac'
        } elseif ($CheckOnly) {
            Say 'PowerShell 7 is not installed; the app uses Windows PowerShell.'
            Set-Step 'powershell' 'missing' 'Not on this PC; the app uses Windows PowerShell'
        } elseif ($SkipPowerShell) {
            Set-Step 'powershell' 'skipped' 'Not installed by an unattended install; the app uses Windows PowerShell'
        } else {
            Set-Step 'powershell' 'failed' "Not installed: $($Result.details['powershell']). The app uses Windows PowerShell"
        }
        if ($OnWindows) { Install-Modules (Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe') 'Windows PowerShell' }
        else { foreach ($name in $Modules) { Set-Step $name 'skipped' 'Needs PowerShell 7 first' } }
    }
    Say "Prerequisites check finished. Details: $log"
} catch {
    Say "Prerequisites check stopped: $($_.Exception.Message). Tenant setup installs what it needs later."
}
# Anything still marked as running did not finish.
foreach ($key in @($Steps.Keys)) { if ($Steps[$key].state -in 'waiting', 'working') { $Steps[$key] = @{ state = 'failed'; detail = 'Not finished; see the log' } } }
Write-Status 'done'
Write-Output ('E7LAB-RESULT:' + ($Result | ConvertTo-Json -Compress -Depth 3))
exit 0
