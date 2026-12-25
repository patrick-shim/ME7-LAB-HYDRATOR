# Removes what is left of a Microsoft ME7 Lab Hydrator install whose files are gone,
# so setup no longer offers to "uninstall" a version it cannot find.
# Keeps the lab list (%LOCALAPPDATA%\ME7LabHydrator) and the stored sign-in.
$uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Microsoft ME7 Lab Hydrator'
# Tauri's install record: Software\<publisher>\<product>.
$productKey = 'HKCU:\Software\Patrick Shim\Microsoft ME7 Lab Hydrator'
$appDir = Join-Path $env:LOCALAPPDATA 'Microsoft ME7 Lab Hydrator'

Write-Host "Before:"
Write-Host "  uninstall record : $(Test-Path $uninstallKey)"
Write-Host "  install record   : $(Test-Path $productKey)"
Write-Host "  program folder   : $(Test-Path $appDir)"
Write-Host "  uninstaller      : $(Test-Path (Join-Path $appDir 'uninstall.exe'))"

if (Get-Process -Name 'me7-lab-hydrator' -ErrorAction SilentlyContinue) {
    Write-Host "Microsoft ME7 Lab Hydrator is running. Close it and run this again."
    exit 1
}

$uninstaller = Join-Path $appDir 'uninstall.exe'
if (Test-Path $uninstaller) {
    # A real install: let its own uninstaller remove it, and wait for it.
    Start-Process $uninstaller -ArgumentList '/S' -Wait
    while (Get-Process | Where-Object { $_.Path -like "$env:TEMP*" -and $_.ProcessName -like 'Un*' }) { Start-Sleep 1 }
    Start-Sleep 2
}
foreach ($key in $uninstallKey, $productKey) {
    if (Test-Path $key) { Remove-Item $key -Recurse -Force }
}
if ((Test-Path $appDir) -and -not (Test-Path $uninstaller)) { Remove-Item $appDir -Recurse -Force }
foreach ($link in (Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Microsoft ME7 Lab Hydrator.lnk'), (Join-Path ([Environment]::GetFolderPath('Desktop')) 'Microsoft ME7 Lab Hydrator.lnk')) {
    if (Test-Path $link) { Remove-Item $link -Force }
}

Write-Host "After:"
Write-Host "  uninstall record : $(Test-Path $uninstallKey)"
Write-Host "  install record   : $(Test-Path $productKey)"
Write-Host "  program folder   : $(Test-Path $appDir)"
Write-Host "  lab data kept    : $(Test-Path (Join-Path $env:LOCALAPPDATA 'ME7LabHydrator\labs.json'))"
