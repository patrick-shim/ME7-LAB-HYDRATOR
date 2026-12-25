# Microsoft ME7 Lab Hydrator: joins this member server to the lab's domain with the
# join account, whose password the app made new for this join. The app
# restarts the server afterwards.
param([string]$DomainName, [string]$NetbiosName, [string]$OuPath, [string]$JoinPassword)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$system = Get-CimInstance Win32_ComputerSystem
# Written when this server is joined: until it restarts, Windows already
# names the domain, but the server does not work as a member yet.
$waiting = Join-Path $env:ProgramData 'me7lab-join-restart'
if ($system.PartOfDomain) {
    if ($system.Domain -ieq $DomainName) {
        $marker = Get-Item -LiteralPath $waiting -ErrorAction SilentlyContinue
        if ($marker -and $marker.LastWriteTime -gt (Get-CimInstance Win32_OperatingSystem).LastBootUpTime) { 'JOINED=RESTART'; exit 0 }
        if ($marker) { Remove-Item -LiteralPath $waiting -ErrorAction SilentlyContinue }
        "JOINED=$DomainName"
        exit 0
    }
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
$credential = New-Object System.Management.Automation.PSCredential("$NetbiosName\me7lab-join", (ConvertTo-SecureString $JoinPassword -AsPlainText -Force))
Add-Computer -DomainName $DomainName -Credential $credential -OUPath $OuPath -Force
Set-Content -LiteralPath $waiting -Value $DomainName
'JOINED=RESTART'
