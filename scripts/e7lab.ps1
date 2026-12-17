# Runs an E7 Lab Hydrator command and waits for it, printing its output here.
# Example: .\e7lab.ps1 status --lab abc123
# It calls e7lab.cmd in the folder the app is installed in (the installer
# records it; the default is %LOCALAPPDATA%\E7 Lab Hydrator), so arguments
# with spaces stay whole and the exit code is the command's.
$dir = $null
foreach ($root in 'HKCU:', 'HKLM:') {
    $dir = (Get-ItemProperty -Path "$root\Software\Patrick Shim\E7 Lab Hydrator" -ErrorAction SilentlyContinue).'(default)'
    if ($dir) { break }
}
if (-not $dir) { $dir = Join-Path $env:LOCALAPPDATA 'E7 Lab Hydrator' }
$cmd = Join-Path $dir 'e7lab.cmd'
if (-not (Test-Path $cmd)) { Write-Error "E7 Lab Hydrator is not installed ($cmd was not found)."; exit 1 }
& $cmd @args
exit $LASTEXITCODE
