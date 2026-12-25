# Runs a Microsoft ME7 Lab Hydrator command and waits for it, printing its output here.
# Example: .\me7lab.ps1 status --lab abc123
# It calls me7lab.cmd in the folder the app is installed in (the installer
# records it; the default is %LOCALAPPDATA%\Microsoft ME7 Lab Hydrator). Each argument is
# quoted for cmd, so spaces and & | < > ^ (for example in a --url with a query
# string) stay part of the argument, and the exit code is the command's.
# One limit: cmd still expands %NAME% inside an argument when NAME is a
# variable that is set, so write such text another way.
$dir = $null
foreach ($root in 'HKCU:', 'HKLM:') {
    $dir = (Get-ItemProperty -Path "$root\Software\Patrick Shim\Microsoft ME7 Lab Hydrator" -ErrorAction SilentlyContinue).'(default)'
    if ($dir) { break }
}
if (-not $dir) { $dir = Join-Path $env:LOCALAPPDATA 'Microsoft ME7 Lab Hydrator' }
$cmd = Join-Path $dir 'me7lab.cmd'
if (-not (Test-Path $cmd)) { Write-Error "Microsoft ME7 Lab Hydrator is not installed ($cmd was not found)."; exit 1 }

# Quote one argument for cmd and for the app's own parser: backslashes before
# a quote (and at the end) are doubled, and an embedded quote is written "".
function Quote-Argument([string]$value) {
    $value = $value -replace '(\\*)"', '$1$1""'
    $value = $value -replace '(\\+)$', '$1$1'
    '"' + $value + '"'
}

$line = (@("`"$cmd`"") + @($args | ForEach-Object { Quote-Argument "$_" })) -join ' '
# Started directly, so PowerShell's own argument rules (which differ between
# 5.1 and 7) do not touch the line. The output goes to this window.
$start = New-Object System.Diagnostics.ProcessStartInfo
$start.FileName = Join-Path $env:SystemRoot 'System32\cmd.exe'
$start.Arguments = "/d /s /c `"$line`""
$start.UseShellExecute = $false
$process = [System.Diagnostics.Process]::Start($start)
$process.WaitForExit()
exit $process.ExitCode
