# Runs an E7 Lab Hydrator command and waits for it, printing its output here.
# Example: .\e7lab.ps1 status --lab abc123
$exe = Join-Path $env:LOCALAPPDATA 'E7 Lab Hydrator\e7-lab-hydrator.exe'
$p = Start-Process -FilePath $exe -ArgumentList (@('cli') + $args) -NoNewWindow -Wait -PassThru
exit $p.ExitCode
