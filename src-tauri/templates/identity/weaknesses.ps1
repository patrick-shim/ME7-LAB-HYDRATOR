# Microsoft ME7 Lab Hydrator: the weak spots Defender for Identity's posture assessments
# find in the lab's domain, set up wrong on purpose: an admin whose password
# never expires, an admin nobody uses, an admin service account with a
# service principal name, and unconstrained delegation on the member server.
# Run again by Reset the scenario: what was fixed is set up wrong again.
# The accounts' passwords are random and kept nowhere.
param([string]$DomainName, [string]$MemberComputer)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Import-Module ActiveDirectory
$dn = (Get-ADDomain).DistinguishedName
$ou = "OU=ME7 Lab,$dn"
$admins = (Get-ADGroup -Identity "$((Get-ADDomain).DomainSID)-512").DistinguishedName

function New-LabSecret {
    $bytes = New-Object byte[] 24
    $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
    $rng.GetBytes($bytes)
    $rng.Dispose()
    ConvertTo-SecureString ('E7!' + ([Convert]::ToBase64String($bytes) -replace '[+/=]', 'x') + 'a9#') -AsPlainText -Force
}

function Set-LabAdmin([string]$Sam, [string]$Name, [string]$Description) {
    $user = Get-ADUser -LDAPFilter "(sAMAccountName=$Sam)"
    if (-not $user) {
        New-ADUser -Name $Name -SamAccountName $Sam -UserPrincipalName "$Sam@$DomainName" -DisplayName $Name `
            -Description $Description -Path $ou -AccountPassword (New-LabSecret) -Enabled $true
    } elseif (-not $user.Enabled) {
        Enable-ADAccount -Identity $Sam
    }
    Add-ADGroupMember -Identity $admins -Members $Sam
}

Set-LabAdmin 'me7lab-adm-noexpire' 'ME7 Lab Admin (password never expires)' 'Lab weakness: a Domain Admin whose password never expires.'
Set-ADUser -Identity 'me7lab-adm-noexpire' -PasswordNeverExpires $true
'WEAKNESS=admin-password-never-expires'

Set-LabAdmin 'me7lab-admin-unused' 'ME7 Lab Admin (unused)' 'Lab weakness: a Domain Admin nobody signs in with.'
'WEAKNESS=unused-admin'

$member = Get-ADComputer -LDAPFilter "(sAMAccountName=$MemberComputer$)" -Properties DNSHostName
$spnHost = if ($member -and $member.DNSHostName) { $member.DNSHostName } else { "$MemberComputer.$DomainName" }
Set-LabAdmin 'me7lab-svc-sql' 'ME7 Lab SQL service' 'Lab weakness: a service account in Domain Admins with a service principal name, open to Kerberoasting.'
Set-ADUser -Identity 'me7lab-svc-sql' -PasswordNeverExpires $true -ServicePrincipalNames @{ Replace = "MSSQLSvc/$($spnHost):1433" }
'WEAKNESS=admin-service-account-spn'

if ($member) {
    Set-ADComputer -Identity $member -TrustedForDelegation $true
    'WEAKNESS=unconstrained-delegation'
} else {
    "MISSING=$MemberComputer is not in the domain yet."
}
