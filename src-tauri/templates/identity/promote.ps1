# Microsoft ME7 Lab Hydrator: makes this server the first domain controller of the lab's
# own forest. Safe to run again: a server that is the domain controller
# already, or waits for its restart, is left as it is.
param([string]$DomainName, [string]$NetbiosName)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$marker = 'C:\ProgramData\ME7Lab\identity-promoted.txt'

$system = Get-CimInstance Win32_ComputerSystem
# DomainRole 4 or 5: a domain controller.
if ($system.DomainRole -ge 4) {
    if ($system.Domain -ieq $DomainName) {
        Remove-Item $marker -ErrorAction SilentlyContinue
        'STATE=PROMOTED'
        exit 0
    }
    "This server is already a domain controller of $($system.Domain), not $DomainName."
    exit 3
}
if (Test-Path $marker) {
    # Promoted before: it becomes a domain controller at its next start.
    'STATE=RESTART'
    exit 0
}
if (-not (Get-WindowsFeature AD-Domain-Services).Installed) {
    $installed = Install-WindowsFeature AD-Domain-Services, DNS -IncludeManagementTools
    if (-not $installed.Success) {
        "Windows could not add Active Directory Domain Services: $($installed.ExitCode)"
        exit 4
    }
}
Import-Module ADDSDeployment

# Directory Services Restore Mode password: random, made here, kept nowhere.
$bytes = New-Object byte[] 24
$rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
$rng.GetBytes($bytes)
$rng.Dispose()
$restore = ConvertTo-SecureString ('E7!' + ([Convert]::ToBase64String($bytes) -replace '[+/=]', 'x') + 'a9#') -AsPlainText -Force

$result = Install-ADDSForest -DomainName $DomainName -DomainNetbiosName $NetbiosName -InstallDns `
    -SafeModeAdministratorPassword $restore -NoRebootOnCompletion -Force -WarningAction SilentlyContinue
if ($result.Status -ne 'Success') {
    "The forest was not made: $($result.Message)"
    exit 5
}
New-Item -ItemType Directory -Force -Path (Split-Path $marker) | Out-Null
Set-Content -Path $marker -Value (Get-Date -Format o)
'STATE=RESTART'
