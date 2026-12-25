<#
.SYNOPSIS
  Prepares a Windows PC (Intel/AMD or ARM) to build and run Microsoft ME7 Lab Hydrator from source.

.DESCRIPTION
  Installs what is missing with winget: Git, Node.js LTS, Rust (rustup, MSVC toolchain),
  Visual Studio 2022 Build Tools with the C++ workload, the WebView2 runtime,
  PowerShell 7 (used by tenant setup) and, on ARM, LLVM (clang). Then installs the
  npm packages and builds the Rust side once. Safe to run again.

  Run from the repository folder:
    powershell -ExecutionPolicy Bypass -File scripts\bootstrap-dev.ps1
#>
[CmdletBinding()]
param([switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$arm = $env:PROCESSOR_ARCHITECTURE -eq 'ARM64' -or $env:PROCESSOR_ARCHITEW6432 -eq 'ARM64'
$target = if ($arm) { 'aarch64-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }

function Step($text) { Write-Host "`n==> $text" -ForegroundColor Cyan }
function Have($cmd) { [bool](Get-Command $cmd -ErrorAction SilentlyContinue) }
function Refresh-Path {
  $env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User') + ";$env:USERPROFILE\.cargo\bin"
}
function Winget($id, [string[]]$extra = @()) {
  winget install --id $id --exact --silent --accept-package-agreements --accept-source-agreements @extra
  if ($LASTEXITCODE -ne 0 -and $LASTEXITCODE -ne -1978335189) { throw "winget could not install $id (exit $LASTEXITCODE)." }  # -1978335189: already installed
}

if (-not (Have winget)) { throw 'winget is missing. Install "App Installer" from the Microsoft Store, then run this again.' }

Step 'Git';            if (-not (Have git))  { Winget 'Git.Git' }
Step 'Node.js LTS';    if (-not (Have node)) { Winget 'OpenJS.NodeJS.LTS' }
Step 'PowerShell 7';   if (-not (Have pwsh)) { Winget 'Microsoft.PowerShell' }
Step 'WebView2 runtime'
$wv = Get-ItemProperty 'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}' -ErrorAction SilentlyContinue
if (-not $wv) { Winget 'Microsoft.EdgeWebView2Runtime' } else { Write-Host 'already installed' }

Step 'Visual Studio 2022 Build Tools (C++)'
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$hasCpp = (Test-Path $vswhere) -and (& $vswhere -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath)
if (-not $hasCpp) {
  $components = '--add Microsoft.VisualStudio.Workload.VCTools --add Microsoft.VisualStudio.Component.Windows11SDK.22621 --includeRecommended'
  if ($arm) { $components += ' --add Microsoft.VisualStudio.Component.VC.Tools.ARM64' }
  Winget 'Microsoft.VisualStudio.2022.BuildTools' @('--override', "--wait --passive $components")
} else { Write-Host 'already installed' }

if ($arm) { Step 'LLVM (clang, needed to build on Windows on ARM)'; if (-not (Test-Path "$env:ProgramFiles\LLVM\bin\clang.exe")) { Winget 'LLVM.LLVM' } else { Write-Host 'already installed' } }

Step "Rust ($target)"
Refresh-Path
if (-not (Have rustup)) { Winget 'Rustlang.Rustup'; Refresh-Path }
rustup toolchain install stable --profile minimal --component clippy
rustup default stable
rustup target add $target

Refresh-Path
if ($arm) { $env:Path = "$env:ProgramFiles\LLVM\bin;$env:Path" }

Push-Location $repo
try {
  Step 'npm packages'; npm ci
  if (-not $SkipBuild) {
    Step 'First build of the Rust side (a few minutes)'
    cargo build --manifest-path src-tauri/Cargo.toml --target $target
  }
} finally { Pop-Location }

Write-Host "`nReady." -ForegroundColor Green
Write-Host 'Open a NEW terminal in the repository folder (so PATH changes apply), then:'
Write-Host '  npm run desktop                                   # run the app from source'
Write-Host "  npx tauri build --target $target --bundles nsis   # build the installer"
Write-Host '  npm test; npm run test:rust                       # tests'
