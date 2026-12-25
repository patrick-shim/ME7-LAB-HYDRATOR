# Microsoft ME7 Lab Hydrator: onboards this server to Defender for Endpoint with the
# onboarding package Defender for Cloud keeps for the subscription, when
# Defender for Servers has not done it by itself yet.
param([string]$Package)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$status = Get-ItemProperty -Path 'HKLM:\SOFTWARE\Microsoft\Windows Advanced Threat Protection\Status' -ErrorAction SilentlyContinue
if ($status.OnboardingState -eq 1) { 'ONBOARDED=1'; exit 0 }
# The Sense service may be starting or stopping, as right after a restart or
# while Defender for Servers works on this server: the onboarding script fails
# then (exit code 15), so let it settle first.
for ($i = 0; $i -lt 12; $i++) {
    $sense = Get-Service -Name Sense -ErrorAction SilentlyContinue
    if (-not $sense -or "$($sense.Status)" -notlike '*Pending') { break }
    Start-Sleep -Seconds 10
}
$folder = 'C:\ProgramData\ME7Lab\mde-onboarding'
Remove-Item $folder -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $folder | Out-Null
$bytes = [Convert]::FromBase64String($Package)
if ($bytes.Length -gt 1 -and $bytes[0] -eq 0x50 -and $bytes[1] -eq 0x4B) {
    $zip = Join-Path $folder 'package.zip'
    [IO.File]::WriteAllBytes($zip, $bytes)
    Expand-Archive -Path $zip -DestinationPath $folder -Force
    $script = Get-ChildItem $folder -Recurse -Filter *.cmd | Select-Object -First 1
    if (-not $script) { 'The onboarding package holds no script.'; exit 3 }
    $path = $script.FullName
} else {
    $path = Join-Path $folder 'onboarding.cmd'
    [IO.File]::WriteAllBytes($path, $bytes)
}
# The script asks for Y before it changes anything.
$output = 'Y' | & cmd.exe /c "`"$path`"" 2>&1 | Out-String
$code = $LASTEXITCODE
Remove-Item $folder -Recurse -Force -ErrorAction SilentlyContinue
if ($code -ne 0) {
    # Said, not thrown: the app tries again in a while.
    $sense = Get-Service -Name Sense -ErrorAction SilentlyContinue
    "SCRIPT=$code"
    "SENSE=$(if ($sense) { $sense.Status } else { 'Missing' })"
    'ONBOARDED=0'
    exit 0
}
for ($i = 0; $i -lt 18; $i++) {
    $status = Get-ItemProperty -Path 'HKLM:\SOFTWARE\Microsoft\Windows Advanced Threat Protection\Status' -ErrorAction SilentlyContinue
    if ($status.OnboardingState -eq 1) { 'ONBOARDED=1'; exit 0 }
    Start-Sleep -Seconds 10
}
'ONBOARDED=0'
