# E7 Lab Hydrator: the identity signals. Run on the lab's member server as
# the lab employee's account, as an attacker who took that account over
# would, only inside the lab's own domain, with Windows' own commands:
# account enumeration, SAMR, LDAP and SMB session reconnaissance, a DNS zone
# transfer attempt, one wrong password per lab user, and a sign-in attempt
# with the decoy (honeytoken) account. Nothing is changed and nothing leaves
# the lab. Each activity says DONE= or SKIPPED= with why.
# Without the run-as account (SYSTEM), the app passes the employee's
# password so the LDAP queries still use that account.
param([string]$DomainName, [string]$DcName, [string]$DcIp, [string]$Honeytoken, [string]$Spray, [string]$Employee, [string]$EmployeePassword)
$ErrorActionPreference = 'Continue'
$ProgressPreference = 'SilentlyContinue'
Add-Type -AssemblyName System.DirectoryServices.AccountManagement
"ACCOUNT=$([Security.Principal.WindowsIdentity]::GetCurrent().Name)"
$context = New-Object System.DirectoryServices.AccountManagement.PrincipalContext('Domain', $DomainName)
$negotiate = [System.DirectoryServices.AccountManagement.ContextOptions]::Negotiate
function Wrong-Password { 'Wrong-' + [guid]::NewGuid().ToString('N').Substring(0, 12) + '!' }

# 1. Account enumeration: Kerberos sign-ins with names that do not exist.
$names = 'administrator2','admin1','backup','sqladmin','svc_backup','helpdesk1','jsmith','mjohnson','dbrown','swilson',
         'it.support','exchange','sharepoint','vpnuser','scanner','testuser','guest1','operator','webadmin','svc_web'
$tried = 0
foreach ($name in $names) {
    try { [void]$context.ValidateCredentials("$name-$((Get-Random -Maximum 999))", (Wrong-Password), $negotiate); $tried++ } catch { }
}
"DONE=account-enumeration ($tried names that do not exist)"

# 2. SAMR: all users and the Domain Admins group.
& net.exe user /domain 2>&1 | Out-Null
& net.exe group "Domain Admins" /domain 2>&1 | Out-Null
"DONE=samr (net user /domain, net group ""Domain Admins"" /domain)"

# 3. LDAP: every user, accounts with a service principal name, admins.
try {
    $root = if ($EmployeePassword) { New-Object DirectoryServices.DirectoryEntry("LDAP://$DcName", $Employee, $EmployeePassword) } else { New-Object DirectoryServices.DirectoryEntry("LDAP://$DcName") }
    $found = 0
    foreach ($filter in '(&(objectCategory=person)(objectClass=user))', '(&(objectClass=user)(servicePrincipalName=*))', '(adminCount=1)', '(&(objectClass=group)(cn=Domain Admins))', '(userAccountControl:1.2.840.113556.1.4.803:=524288)') {
        $searcher = New-Object DirectoryServices.DirectorySearcher($root, $filter)
        $searcher.PageSize = 500
        $found += $searcher.FindAll().Count
    }
    "DONE=ldap ($found objects read)"
} catch {
    "SKIPPED=ldap: $($_.Exception.Message)"
}

# 4. SMB session enumeration (NetSessionEnum) on the domain controller.
try {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class E7LabNet {
    [DllImport("netapi32.dll", CharSet = CharSet.Unicode)]
    public static extern int NetSessionEnum(string server, string client, string user, int level, out IntPtr buffer, int max, out int read, out int total, ref int resume);
    [DllImport("netapi32.dll")]
    public static extern int NetApiBufferFree(IntPtr buffer);
}
'@
    $buffer = [IntPtr]::Zero; $read = 0; $total = 0; $resume = 0
    $status = [E7LabNet]::NetSessionEnum("\\$DcName", $null, $null, 10, [ref]$buffer, -1, [ref]$read, [ref]$total, [ref]$resume)
    if ($buffer -ne [IntPtr]::Zero) { [void][E7LabNet]::NetApiBufferFree($buffer) }
    # 5 (access denied) still reaches the domain controller: Windows lets only admins list sessions.
    "DONE=smb-session-enumeration (answer $status)"
} catch {
    "SKIPPED=smb-session-enumeration: $($_.Exception.Message)"
}

# 5. DNS: a zone transfer of the domain (refused, and seen).
$transfer = "ls -d $DomainName`nexit`n" | & nslookup.exe - $DcIp 2>&1 | Out-String
"DONE=dns-zone-transfer"

# 6. One wrong password per lab user, never enough to lock one out.
try {
    $threshold = [int]([ADSI]"LDAP://$DcName").lockoutThreshold.Value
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
