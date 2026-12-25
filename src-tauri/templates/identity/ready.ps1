# Microsoft ME7 Lab Hydrator: waits, after the domain controller's restart, until Active
# Directory answers, and says what it found.
param([string]$DomainName)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$deadline = (Get-Date).AddMinutes(15)
while ($true) {
    try {
        Import-Module ActiveDirectory
        $domain = Get-ADDomain -Server localhost
        if ($domain.DNSRoot -ine $DomainName) {
            "This domain controller serves $($domain.DNSRoot), not $DomainName."
            exit 3
        }
        $zone = Get-DnsServerZone -Name $DomainName -ErrorAction SilentlyContinue
        if ($zone) {
            Remove-Item 'C:\ProgramData\ME7Lab\identity-promoted.txt' -ErrorAction SilentlyContinue
            "DOMAIN=$($domain.DNSRoot)"
            "NETBIOS=$($domain.NetBIOSName)"
            "DN=$($domain.DistinguishedName)"
            exit 0
        }
    } catch {
        # Active Directory Web Services start a few minutes after Windows.
    }
    if ((Get-Date) -gt $deadline) {
        "Active Directory did not answer within 15 minutes of the restart."
        exit 4
    }
    Start-Sleep -Seconds 20
}
