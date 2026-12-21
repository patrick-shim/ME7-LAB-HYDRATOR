# E7 Lab Hydrator: joins this member server to the lab's domain with the
# join account, whose password the app made new for this join. The app
# restarts the server afterwards.
param([string]$DomainName, [string]$NetbiosName, [string]$OuPath, [string]$JoinPassword)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$system = Get-CimInstance Win32_ComputerSystem
if ($system.PartOfDomain) {
    if ($system.Domain -ieq $DomainName) { "JOINED=$DomainName"; exit 0 }
    "This server is in $($system.Domain), not $DomainName."
    exit 3
}
# The network now names the domain controller as its DNS server: take it.
if (-not (Resolve-DnsName -Name $DomainName -Type A -ErrorAction SilentlyContinue)) {
    & ipconfig.exe /renew | Out-Null
    Clear-DnsClientCache
    Start-Sleep -Seconds 10
}
if (-not (Resolve-DnsName -Name $DomainName -Type A -ErrorAction SilentlyContinue)) {
    "DNS on this server does not find $DomainName yet."
    exit 4
}
$credential = New-Object System.Management.Automation.PSCredential("$NetbiosName\e7lab-join", (ConvertTo-SecureString $JoinPassword -AsPlainText -Force))
Add-Computer -DomainName $DomainName -Credential $credential -OUPath $OuPath -Force
'JOINED=RESTART'
