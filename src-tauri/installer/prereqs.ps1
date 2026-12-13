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
# %LOCALAPPDATA%\E7LabHydrator\logs\prerequisites.log.
param([switch]$SkipPowerShell)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$logDir = Join-Path $env:LOCALAPPDATA 'E7LabHydrator\logs'
New-Item -ItemType Directory -Force -Path $logDir | Out-Null
$log = Join-Path $logDir 'prerequisites.log'
function Say([string]$Text) {
    Write-Output $Text
    Add-Content -Path $log -Value ('{0:u} {1}' -f (Get-Date), $Text) -ErrorAction SilentlyContinue
}

$Modules = @('Microsoft.Graph.Authentication', 'ExchangeOnlineManagement')

function Find-Pwsh {
    $candidates = @()
    $cmd = Get-Command pwsh.exe -ErrorAction SilentlyContinue
    if ($cmd) { $candidates += $cmd.Source }
    foreach ($root in @($env:ProgramW6432, $env:ProgramFiles) | Where-Object { $_ }) {
        $candidates += (Join-Path $root 'PowerShell\7\pwsh.exe')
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

# The newest stable release that ships a Windows MSI for this PC.
function Get-LatestMsi {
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

function Install-PowerShell7 {
    $pwsh = Find-Pwsh
    $have = if ($pwsh) { Get-PwshVersion $pwsh } else { $null }
    if ($have) { Say "PowerShell $have found." } else { Say 'PowerShell 7 is not installed.' }
    try { $latest = Get-LatestMsi } catch { $latest = $null }
    if (-not $latest) {
        if (-not $have) { Say 'Could not look up the latest PowerShell 7. Install it later with: winget install --id Microsoft.PowerShell --source winget' }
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
    $code = @"
`$ErrorActionPreference = 'Stop'
`$ProgressPreference = 'SilentlyContinue'
if (`$PSStyle) { `$PSStyle.OutputRendering = 'PlainText' }
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
foreach (`$name in @($list)) {
    if (Get-Module -ListAvailable -Name `$name) { "`$name is already installed."; continue }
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
        $out = & $Shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand $encoded 2>&1
        foreach ($line in $out) { if ("$line".Trim()) { Say "  $line" } }
    } catch { Say "  Could not check the modules: $($_.Exception.Message)" }
}

try {
    Say "E7 Lab Hydrator prerequisites check started."
    if (-not $SkipPowerShell) { Install-PowerShell7 }
    $pwsh = Find-Pwsh
    if ($pwsh) { Install-Modules $pwsh 'PowerShell 7' }
    else { Install-Modules (Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe') 'Windows PowerShell' }
    Say "Prerequisites check finished. Details: $log"
} catch {
    Say "Prerequisites check stopped: $($_.Exception.Message). Tenant setup installs what it needs later."
}
exit 0
