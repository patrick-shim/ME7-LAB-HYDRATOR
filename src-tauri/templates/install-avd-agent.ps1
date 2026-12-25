param([Parameter(Mandatory = $true)][string]$Token)
# Registers this VM as an Azure Virtual Desktop session host.
# Runs once through the Custom Script Extension. Download links are the
# Microsoft-documented redirects for the latest agent and boot loader:
# https://learn.microsoft.com/azure/virtual-desktop/add-session-hosts-host-pool
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$dir = 'C:\ME7Lab\avd'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
# The install log can hold the registration token: only SYSTEM and administrators read this folder.
icacls.exe $dir /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' | Out-Null
if ($LASTEXITCODE -ne 0) { throw "The folder $dir could not be limited to administrators (icacls ended with code $LASTEXITCODE)" }
$agent = Join-Path $dir 'RDAgent.msi'
$boot = Join-Path $dir 'RDAgentBootLoader.msi'
Invoke-WebRequest -UseBasicParsing -Uri 'https://go.microsoft.com/fwlink/?linkid=2310011' -OutFile $agent
Invoke-WebRequest -UseBasicParsing -Uri 'https://go.microsoft.com/fwlink/?linkid=2311028' -OutFile $boot
$p = Start-Process msiexec.exe -Wait -PassThru -ArgumentList @('/i', $agent, '/quiet', '/norestart', "REGISTRATIONTOKEN=$Token", '/l*v', (Join-Path $dir 'agent.log'))
if ($p.ExitCode -ne 0) { throw "RDAgent install failed with exit code $($p.ExitCode)" }
$p = Start-Process msiexec.exe -Wait -PassThru -ArgumentList @('/i', $boot, '/quiet', '/norestart', '/l*v', (Join-Path $dir 'bootloader.log'))
if ($p.ExitCode -ne 0) { throw "Boot loader install failed with exit code $($p.ExitCode)" }
Remove-Item $agent, $boot, (Join-Path $dir 'agent.log'), (Join-Path $dir 'bootloader.log') -Force -ErrorAction SilentlyContinue
Write-Output 'AVD agent installed.'
