# Microsoft ME7 Lab Hydrator: whether this server is onboarded to Defender for Endpoint.
$ErrorActionPreference = 'Continue'
$status = Get-ItemProperty -Path 'HKLM:\SOFTWARE\Microsoft\Windows Advanced Threat Protection\Status' -ErrorAction SilentlyContinue
$sense = Get-Service -Name Sense -ErrorAction SilentlyContinue
"ONBOARDED=$([int]($status.OnboardingState -eq 1))"
"SENSE=$(if ($sense) { $sense.Status } else { 'Missing' })"
$extension = Get-ChildItem 'C:\Packages\Plugins' -Directory -ErrorAction SilentlyContinue | Where-Object { $_.Name -like '*AzureDefenderForServers*' }
"EXTENSION=$([int]($null -ne $extension))"
$os = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
"BUILD=$($os.CurrentBuild).$($os.UBR)"
