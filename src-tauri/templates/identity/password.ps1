# Microsoft ME7 Lab Hydrator: gives a lab account a new password, made by the app for
# one use and kept nowhere.
param([string]$Account, [string]$NewPassword)
$ErrorActionPreference = 'Stop'
Import-Module ActiveDirectory
Set-ADAccountPassword -Identity $Account -Reset -NewPassword (ConvertTo-SecureString $NewPassword -AsPlainText -Force)
Unlock-ADAccount -Identity $Account
Enable-ADAccount -Identity $Account
"RESET=$Account"
