# Microsoft ME7 Lab Hydrator: sets up the lab's domain on its domain controller: names
# outside the domain resolved through Azure, an OU with the lab's users and
# groups, and the Windows auditing Defender for Identity reads. Safe to run
# again: what is there already is kept. Every password is random and kept
# nowhere, except the join account's, which the app sends each time.
param([string]$DomainName, [string]$JoinPassword)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Import-Module ActiveDirectory
$domain = Get-ADDomain
$dn = $domain.DistinguishedName

function New-LabSecret {
    $bytes = New-Object byte[] 24
    $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
    $rng.GetBytes($bytes)
    $rng.Dispose()
    ConvertTo-SecureString ('E7!' + ([Convert]::ToBase64String($bytes) -replace '[+/=]', 'x') + 'a9#') -AsPlainText -Force
}

# Names outside the domain go to Azure's resolver.
$forwarders = @((Get-DnsServerForwarder).IPAddress | ForEach-Object { "$_" })
if ($forwarders -notcontains '168.63.129.16') {
    Set-DnsServerForwarder -IPAddress 168.63.129.16 | Out-Null
}
'FORWARDER=168.63.129.16'

$ouName = 'ME7 Lab'
$ou = "OU=$ouName,$dn"
if (-not (Get-ADOrganizationalUnit -LDAPFilter "(ou=$ouName)" -SearchBase $dn -SearchScope OneLevel)) {
    New-ADOrganizationalUnit -Name $ouName -Path $dn -ProtectedFromAccidentalDeletion $false
}
"OU=$ou"

function Set-LabUser([string]$Sam, [string]$Name, [string]$Description, [securestring]$Password) {
    $user = Get-ADUser -LDAPFilter "(sAMAccountName=$Sam)"
    if (-not $user) {
        New-ADUser -Name $Name -SamAccountName $Sam -UserPrincipalName "$Sam@$DomainName" -DisplayName $Name `
            -Description $Description -Path $ou -AccountPassword $Password -Enabled $true -ChangePasswordAtLogon $false
        return 1
    }
    if (-not $user.Enabled) { Enable-ADAccount -Identity $user }
    return 0
}

$made = 0
$join = ConvertTo-SecureString $JoinPassword -AsPlainText -Force
$made += Set-LabUser 'me7lab-join' 'ME7 Lab domain join' 'Joins the lab member server to the domain. Its password is new each time the lab uses it.' $join
# A new password each time: the app forgets it once the member server has joined.
Set-ADAccountPassword -Identity 'me7lab-join' -Reset -NewPassword $join
$made += Set-LabUser 'me7lab-employee' 'ME7 Lab Employee' 'The employee whose account the lab signals use, as an attacker who took it over would.' (New-LabSecret)
$made += Set-LabUser 'me7lab-honeytoken' 'ME7 Lab Honeytoken' 'A decoy account nobody uses: any sign-in with it is suspicious.' (New-LabSecret)
foreach ($n in 1..10) {
    $sam = 'me7lab-user{0:D2}' -f $n
    $made += Set-LabUser $sam ('ME7 Lab User {0:D2}' -f $n) 'A lab user.' (New-LabSecret)
}
if (-not (Get-ADGroup -LDAPFilter '(sAMAccountName=ME7 Lab Staff)')) {
    New-ADGroup -Name 'ME7 Lab Staff' -SamAccountName 'ME7 Lab Staff' -GroupScope Global -GroupCategory Security -Path $ou -Description 'The lab users.'
}
$staff = @('me7lab-employee') + (1..10 | ForEach-Object { 'me7lab-user{0:D2}' -f $_ })
Add-ADGroupMember -Identity 'ME7 Lab Staff' -Members $staff
"USERS=$made new"

# Advanced audit policy Defender for Identity reads on domain controllers
# (subcategories by GUID, so any Windows language works).
$subcategories = @(
    '{0CCE923F-69AE-11D9-BED3-505054503030}', # Credential Validation
    '{0CCE9242-69AE-11D9-BED3-505054503030}', # Kerberos Authentication Service
    '{0CCE9240-69AE-11D9-BED3-505054503030}', # Kerberos Service Ticket Operations
    '{0CCE9236-69AE-11D9-BED3-505054503030}', # Computer Account Management
    '{0CCE9238-69AE-11D9-BED3-505054503030}', # Distribution Group Management
    '{0CCE9237-69AE-11D9-BED3-505054503030}', # Security Group Management
    '{0CCE9235-69AE-11D9-BED3-505054503030}', # User Account Management
    '{0CCE923B-69AE-11D9-BED3-505054503030}', # Directory Service Access
    '{0CCE923C-69AE-11D9-BED3-505054503030}', # Directory Service Changes
    '{0CCE9211-69AE-11D9-BED3-505054503030}'  # Security System Extension
)
foreach ($guid in $subcategories) {
    & auditpol.exe /set /subcategory:$guid /success:enable /failure:enable | Out-Null
    if ($LASTEXITCODE -ne 0) { "auditpol could not set $guid (exit code $LASTEXITCODE)."; exit 6 }
}
# NTLM auditing (events 8004 and the like).
$netlogon = 'HKLM:\SYSTEM\CurrentControlSet\Services\Netlogon\Parameters'
$msv = 'HKLM:\SYSTEM\CurrentControlSet\Control\Lsa\MSV1_0'
Set-ItemProperty -Path $netlogon -Name AuditNTLMInDomain -Type DWord -Value 7
Set-ItemProperty -Path $msv -Name AuditReceivingNTLMTraffic -Type DWord -Value 2
Set-ItemProperty -Path $msv -Name RestrictSendingNTLMTraffic -Type DWord -Value 1
'AUDIT=policy'

# Auditing on the domain's users, groups, computers and service accounts
# (event 4662), as Defender for Identity's documentation sets it.
try {
    $everyone = New-Object System.Security.Principal.SecurityIdentifier 'S-1-1-0'
    $rights = [System.DirectoryServices.ActiveDirectoryRights]'CreateChild, DeleteChild, Self, WriteProperty, DeleteTree, ExtendedRight, Delete, WriteDacl, WriteOwner'
    $descendents = [System.DirectoryServices.ActiveDirectorySecurityInheritance]::Descendents
    $acl = Get-Acl -Path "AD:$dn" -Audit
    $classes = @(
        'bf967aba-0de6-11d0-a285-00aa003049e2', # user
        'bf967a86-0de6-11d0-a285-00aa003049e2', # computer
        'bf967a9c-0de6-11d0-a285-00aa003049e2', # group
        '7b8b558a-93a5-4af7-adca-c017e67f1057', # msDS-GroupManagedServiceAccount
        'ce206244-5827-4a86-ba1c-1c0c386c1b64'  # msDS-ManagedServiceAccount
    )
    foreach ($class in $classes) {
        $acl.AddAuditRule((New-Object System.DirectoryServices.ActiveDirectoryAuditRule($everyone, $rights, 'Success', $descendents, [guid]$class)))
    }
    Set-Acl -Path "AD:$dn" -AclObject $acl
    'AUDIT=objects'
} catch {
    # Defender for Identity can set this itself (automatic Windows auditing).
    "AUDIT_OBJECTS=not set: $($_.Exception.Message)"
}
