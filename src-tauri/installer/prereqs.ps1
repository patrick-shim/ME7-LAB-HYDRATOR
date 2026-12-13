# E7 Lab Hydrator: prerequisites, run by the Windows installer.
#
# 1. PowerShell 7: installs the latest long-term release (MSI from the
#    official PowerShell repository, hash checked) when it is missing or
#    older. Windows asks for administrator approval for this one step.
# 2. The PowerShell modules tenant setup and the Purview check use, for the
#    current user only: Microsoft.Graph.Authentication and
#    ExchangeOnlineManagement, from the PowerShell Gallery.
#
# Nothing here can fail the installation: whatever is still missing, tenant
# setup installs or reports later. Everything is logged to
# %LOCALAPPDATA%\E7LabHydrator\logs\prerequisites.log (on a Mac:
# ~/Library/Application Support/E7LabHydrator/logs).
#
# Also run by `cli prereqs` (Windows and Mac). -CheckOnly installs nothing
# and only reports. The last line is E7LAB-RESULT:{json} for the app.
param([switch]$SkipPowerShell, [switch]$CheckOnly)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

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
$Result = [ordered]@{ powershell = ''; modules = [ordered]@{} }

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

# The newest stable release that ships a Windows MSI for this PC: the GitHub
# API first (it gives the SHA256); when that is refused (it allows 60 calls
# an hour per network address, easily used up behind a shared office
# connection), the long-term release named in the PowerShell repository's
# own metadata, which has no such limit (then the Microsoft signature check
# alone guards the download).
function Get-LatestMsi {
    try { $found = Get-LatestMsiFromApi } catch { $found = $null; Say "The GitHub release list did not answer ($($_.Exception.Message)); trying the PowerShell release metadata." }
    if ($found) { return $found }
    $arch = Get-Arch
    $meta = Invoke-RestMethod -Uri 'https://raw.githubusercontent.com/PowerShell/PowerShell/master/tools/metadata.json' -TimeoutSec 30
    $tag = [string](@($meta.LTSReleaseTag)[0])
    if ($tag -notmatch '^v(\d+\.\d+\.\d+)$') { throw "unexpected PowerShell release tag '$tag'" }
    $version = $Matches[1]
    $name = "PowerShell-$version-win-$arch.msi"
    return [pscustomobject]@{
        Version = [version]$version
        Url     = "https://github.com/PowerShell/PowerShell/releases/download/$tag/$name"
        Name    = $name
        Sha256  = ''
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
    if (-not $winget) { Say 'winget is not available either. Install PowerShell 7 later from https://aka.ms/powershell-release?tag=lts'; return }
    Say 'Installing PowerShell 7 with winget. Windows asks for administrator approval for this step...'
    try {
        # Windows PowerShell turns a native program's stderr into errors: not here.
        $ErrorActionPreference = 'Continue'
        & $winget.Source install --id Microsoft.PowerShell --exact --source winget --silent --accept-package-agreements --accept-source-agreements --disable-interactivity 2>&1 | Out-Null
        $code = $LASTEXITCODE
    } finally { $ErrorActionPreference = 'Stop' }
    if (Find-Pwsh) { Say 'PowerShell 7 installed with winget.' }
    else { Say "winget could not install PowerShell 7 (exit code $code). The app uses Windows PowerShell instead." }
}

function Install-PowerShell7 {
    $pwsh = Find-Pwsh
    $have = if ($pwsh) { Get-PwshVersion $pwsh } else { $null }
    if ($have) { Say "PowerShell $have found." } else { Say 'PowerShell 7 is not installed.' }
    try { $latest = Get-LatestMsi } catch { $latest = $null; Say "Could not look up the latest PowerShell 7: $($_.Exception.Message)" }
    if (-not $latest) {
        if (-not $have) { Install-WithWinget }
        return
    }
    if ($have -and $have -ge $latest.Version) { Say "PowerShell is up to date (latest with a Windows installer: $($latest.Version))."; return }

    Say "Downloading PowerShell $($latest.Version) ($($latest.Name))..."
    $dir = Join-Path $env:TEMP ('e7lab-pwsh-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    $msi = Join-Path $dir $latest.Name
    try {
        Invoke-WebRequest -Uri $latest.Url -OutFile $msi -UseBasicParsing -TimeoutSec 600
        $sig = Get-AuthenticodeSignature $msi
        if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch 'O=Microsoft Corporation') {
            throw 'the download is not signed by Microsoft'
        }
        if ($latest.Sha256 -and (Get-FileHash $msi -Algorithm SHA256).Hash -ne $latest.Sha256) {
            throw 'the download does not match its published SHA256'
        }
        Say "Installing PowerShell $($latest.Version). Windows asks for administrator approval for this step..."
        $msiArgs = @('/i', "`"$msi`"", '/passive', '/norestart', 'ADD_PATH=1', 'REGISTER_MANIFEST=1', 'USE_MU=1', 'ENABLE_MU=1')
        $p = Start-Process -FilePath 'msiexec.exe' -ArgumentList $msiArgs -Verb RunAs -Wait -PassThru
        if ($p.ExitCode -in 0, 3010) { Say "PowerShell $($latest.Version) installed." }
        else { Say "The PowerShell installer ended with code $($p.ExitCode). Install it later with: winget install --id Microsoft.PowerShell --source winget" }
    } catch {
        Say "PowerShell 7 was not installed: $($_.Exception.Message). The app can use Windows PowerShell instead; to add PowerShell 7 later run: winget install --id Microsoft.PowerShell --source winget"
    } finally {
        Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
    }
}

# Installs the modules for the current user in one PowerShell (pwsh or
# Windows PowerShell), each only if it is missing.
function Install-Modules([string]$Shell, [string]$Label) {
    $list = ($Modules | ForEach-Object { "'$_'" }) -join ','
    $checkOnly = if ($CheckOnly) { '$true' } else { '$false' }
    $code = @"
`$ErrorActionPreference = 'Stop'
`$ProgressPreference = 'SilentlyContinue'
if (`$PSStyle) { `$PSStyle.OutputRendering = 'PlainText' }
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
foreach (`$name in @($list)) {
    if (Get-Module -ListAvailable -Name `$name) { "`$name is already installed."; continue }
    if ($checkOnly) { "`$name is missing."; continue }
    try {
        if (`$PSVersionTable.PSVersion.Major -lt 6 -and -not (Get-PackageProvider -ListAvailable -Name NuGet -ErrorAction SilentlyContinue | Where-Object { `$_.Version -ge [version]'2.8.5.201' })) {
            Install-PackageProvider -Name NuGet -MinimumVersion 2.8.5.201 -Scope CurrentUser -Force | Out-Null
        }
        if (-not (Get-PSRepository -Name PSGallery -ErrorAction SilentlyContinue)) { Register-PSRepository -Default }
        Install-Module -Name `$name -Scope CurrentUser -Repository PSGallery -Force -AllowClobber
        "`$name installed."
    } catch { "`$name was not installed: `$(`$_.Exception.Message). Tenant setup tries again later." }
}
"@
    Say "Checking PowerShell modules for $Label..."
    try {
        # Encoded, so no quoting is lost between the two PowerShells.
        $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($code))
        $ErrorActionPreference = 'Continue'
        $out = & $Shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand $encoded 2>&1
        $ErrorActionPreference = 'Stop'
        foreach ($line in $out) {
            $text = "$line".Trim()
            if (-not $text) { continue }
            Say "  $text"
            foreach ($name in $Modules) {
                if ($text.StartsWith("$name is already installed")) { $Result.modules[$name] = 'present' }
                elseif ($text.StartsWith("$name installed")) { $Result.modules[$name] = 'installed' }
                elseif ($text.StartsWith("$name is missing")) { $Result.modules[$name] = 'missing' }
                elseif ($text.StartsWith("$name was not installed")) { $Result.modules[$name] = 'failed' }
            }
        }
    } catch { $ErrorActionPreference = 'Stop'; Say "  Could not check the modules: $($_.Exception.Message)" }
}

try {
    Say "E7 Lab Hydrator prerequisites check started."
    if ($OnWindows -and -not $SkipPowerShell -and -not $CheckOnly) { Install-PowerShell7 }
    $pwsh = Find-Pwsh
    if ($pwsh) {
        $version = Get-PwshVersion $pwsh
        $Result.powershell = if ($version) { "$version" } else { 'present' }
        if ($CheckOnly) { Say "PowerShell $($Result.powershell) found." }
        Install-Modules $pwsh 'PowerShell 7'
    } else {
        $Result.powershell = 'missing'
        if (-not $OnWindows) { Say 'PowerShell 7 is not installed. On a Mac, run: brew install --cask powershell (or install the Apple silicon .pkg from https://aka.ms/powershell-release?tag=lts).' }
        elseif ($CheckOnly) { Say 'PowerShell 7 is not installed; the app uses Windows PowerShell.' }
        if ($OnWindows) { Install-Modules (Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe') 'Windows PowerShell' }
    }
    Say "Prerequisites check finished. Details: $log"
} catch {
    Say "Prerequisites check stopped: $($_.Exception.Message). Tenant setup installs what it needs later."
}
Write-Output ('E7LAB-RESULT:' + ($Result | ConvertTo-Json -Compress -Depth 3))
exit 0
