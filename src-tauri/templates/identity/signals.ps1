# Microsoft ME7 Lab Hydrator: the identity signals. Run on the lab's member server as
# the lab employee's account, as an attacker who took that account over
# would, only inside the lab's own domain, with Windows' own commands:
# account enumeration, SAMR, LDAP and SMB session reconnaissance, a DNS zone
# transfer attempt, one wrong password per lab user, and a sign-in attempt
# with the decoy (honeytoken) account. Nothing is changed and nothing leaves
# the lab. Each activity says DONE= or SKIPPED= with why.
# Azure can start the run-as process without the employee's profile or the
# network sign-in of an interactive session (seen live: LDAP answered "The
# user name or password is incorrect", Add-Type found no temp folder). So
# every call that reaches the domain controller names the employee's
# account itself, with the password the app made for this one run.
param([string]$DomainName, [string]$DcName, [string]$DcIp, [string]$Honeytoken, [string]$Spray, [string]$Employee, [string]$EmployeePassword)
$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
Add-Type -AssemblyName System.DirectoryServices.AccountManagement
"ACCOUNT=$([Security.Principal.WindowsIdentity]::GetCurrent().Name)"
$context = New-Object System.DirectoryServices.AccountManagement.PrincipalContext('Domain', $DomainName)
$negotiate = [System.DirectoryServices.AccountManagement.ContextOptions]::Negotiate
function Wrong-Password { 'Wrong-' + [guid]::NewGuid().ToString('N').Substring(0, 12) + '!' }
# One line, whatever the message holds.
function Reason($failure) { ($failure.Exception.Message -replace '\s+', ' ').Trim() }
$named = [bool]($Employee -and $EmployeePassword)
# A directory object read as the employee.
function Directory([string]$path) {
    if ($named) { New-Object DirectoryServices.DirectoryEntry($path, $Employee, $EmployeePassword) } else { New-Object DirectoryServices.DirectoryEntry($path) }
}
# An SMB connection to the domain controller as the employee: the SAMR and
# session queries below go over it.
$connected = $false
if ($named) {
    try {
        $credential = New-Object System.Management.Automation.PSCredential($Employee, (ConvertTo-SecureString $EmployeePassword -AsPlainText -Force))
        [void](New-PSDrive -Name ME7LabDc -PSProvider FileSystem -Root "\\$DcName\NETLOGON" -Credential $credential -ErrorAction Stop)
        $connected = $true
    } catch {
        "NOTE=smb-connection: $(Reason $_)"
    }
}

# 1. Account enumeration: Kerberos sign-ins with names that do not exist.
$names = 'administrator2','admin1','backup','sqladmin','svc_backup','helpdesk1','jsmith','mjohnson','dbrown','swilson',
         'it.support','exchange','sharepoint','vpnuser','scanner','testuser','guest1','operator','webadmin','svc_web'
$tried = 0
foreach ($name in $names) {
    try { [void]$context.ValidateCredentials("$name-$((Get-Random -Maximum 999))", (Wrong-Password), $negotiate); $tried++ } catch { }
}
"DONE=account-enumeration ($tried names that do not exist)"

# 2. SAMR: all users and the Domain Admins group, over the WinNT provider
# and with Windows' own net commands. The WinNT read of a domain group's
# members can come back empty on a domain controller (seen live: 0 Domain
# Admins), so the counts take the larger of the two answers.
$winUsers = 0; $winAdmins = 0; $why = ''
try {
    $children = (Directory "WinNT://$DcName,computer").Children
    [void]$children.SchemaFilter.Add('user')
    $winUsers = @($children).Count
    # psbase: PowerShell's own view of a directory object would take Invoke as a directory method.
    $winAdmins = @((Directory "WinNT://$DcName/Domain Admins,group").psbase.Invoke('Members')).Count
} catch {
    $why = Reason $_
}
# net prints the names in columns between a line of dashes and "The command
# completed ..."; "completed with one or more errors" (exit code 1) can
# still follow a full list, so the names count, whatever the exit code.
function Net-List([string[]]$arguments) {
    $lines = @(& net.exe @arguments 2>&1 | ForEach-Object { "$_".Trim() } | Where-Object { $_ })
    $code = $LASTEXITCODE
    $count = 0; $listing = $false
    foreach ($line in $lines) {
        if ($line -match '^-{10,}$') { $listing = $true; continue }
        if (-not $listing) { continue }
        if ($line -match '^The command completed' -or $line -match '\.$') { break }
        $count += @($line -split '\s+' | Where-Object { $_ }).Count
    }
    $answer = if ($code -eq 0) { '' } else { ", answered $code ($(if ($lines) { $lines[-1] } else { 'no output' }))" }
    [pscustomobject]@{ Code = $code; Names = $count; Answer = $answer }
}
$netUser = Net-List @('user', '/domain')
$netGroup = Net-List @('group', 'Domain Admins', '/domain')
$users = [Math]::Max($winUsers, $netUser.Names)
$admins = [Math]::Max($winAdmins, $netGroup.Names)
$detail = "WinNT $winUsers users and $winAdmins Domain Admins; net user /domain $($netUser.Names) users$($netUser.Answer); net group ""Domain Admins"" /domain $($netGroup.Names) members$($netGroup.Answer)"
if ($users -gt 0 -or $netUser.Code -eq 0 -or $netGroup.Code -eq 0) {
    "DONE=samr ($users users and $admins Domain Admins listed: $detail)"
} else {
    "SKIPPED=samr: $why ($detail)"
}

# 3. LDAP: every user, accounts with a service principal name, admins.
try {
    $root = Directory "LDAP://$DcName"
    $found = 0
    foreach ($filter in '(&(objectCategory=person)(objectClass=user))', '(&(objectClass=user)(servicePrincipalName=*))', '(adminCount=1)', '(&(objectClass=group)(cn=Domain Admins))', '(userAccountControl:1.2.840.113556.1.4.803:=524288)') {
        $searcher = New-Object DirectoryServices.DirectorySearcher($root, $filter)
        $searcher.PageSize = 500
        $found += $searcher.FindAll().Count
    }
    "DONE=ldap ($found objects read)"
} catch {
    "SKIPPED=ldap: $(Reason $_)"
}

# 4. SMB session enumeration (NetSessionEnum) on the domain controller, with
# Windows' own net session: no compiler, no temp folder. Windows lets only
# admins list sessions, so "access denied" (error 5) is the usual answer, and
# the query still reached the domain controller.
$answer = (& net.exe session "\\$DcName" 2>&1 | Out-String)
$code = $LASTEXITCODE
if ($code -eq 0) {
    "DONE=smb-session-enumeration (listed)"
} elseif ($answer -match 'error 5 |Access is denied') {
    "DONE=smb-session-enumeration (access denied, as for anyone but an admin)"
} else {
    "SKIPPED=smb-session-enumeration: net session answered ${code}: $(($answer -replace '\s+', ' ').Trim())"
}

# 5. DNS: a zone transfer of the domain (refused, and seen).
$transfer = "ls -d $DomainName`nexit`n" | & nslookup.exe - $DcIp 2>&1 | Out-String
"DONE=dns-zone-transfer"

# 6. One wrong password per lab user, never enough to lock one out.
try {
    $threshold = [int](Directory "LDAP://$DcName").lockoutThreshold.Value
} catch {
    $threshold = -1
}
if ($threshold -eq 1 -or $threshold -eq -1) {
    "SKIPPED=password-spray: the domain's lockout threshold could not be read as safe ($threshold)."
} else {
    $users = @($Spray -split ',' | Where-Object { $_ })
    foreach ($user in $users) {
        try { [void]$context.ValidateCredentials($user, (Wrong-Password), $negotiate) } catch { }
    }
    "DONE=password-spray ($($users.Count) users, one wrong password each; lockout threshold $threshold)"
}

# 7. The decoy account: anyone signing in with it is suspicious.
try { [void]$context.ValidateCredentials($Honeytoken, (Wrong-Password), $negotiate) } catch { }
"DONE=honeytoken-sign-in"

if ($connected) { Remove-PSDrive -Name ME7LabDc -Force -ErrorAction SilentlyContinue }
