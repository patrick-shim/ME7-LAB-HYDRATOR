# Read-only check of the unified audit log and the Purview DSPM for AI
# policies. Each session is limited to the Get-* cmdlets it needs, so nothing
# can be changed. Tokens come from the app in the environment and are never
# printed. Output: one JSON line.
param([Parameter(Mandatory)][string]$Organization)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
$out = [ordered]@{}
if (-not (Get-Module -ListAvailable ExchangeOnlineManagement)) {
    # The installer normally put it here; if not, add it for this user once.
    try {
        if ($PSVersionTable.PSVersion.Major -lt 6) {
            [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
            if (-not (Get-PackageProvider -ListAvailable -Name NuGet -ErrorAction SilentlyContinue | Where-Object { $_.Version -ge [version]'2.8.5.201' })) {
                Install-PackageProvider -Name NuGet -MinimumVersion 2.8.5.201 -Scope CurrentUser -Force | Out-Null
            }
        }
        Install-Module -Name ExchangeOnlineManagement -Scope CurrentUser -Repository PSGallery -Force -AllowClobber
        $out.moduleInstalled = $true
    } catch {}
}
if (-not (Get-Module -ListAvailable ExchangeOnlineManagement)) {
    $out.moduleMissing = $true
    Write-Output ('E7LAB-RESULT:' + ($out | ConvertTo-Json -Compress))
    exit 0
}
Import-Module ExchangeOnlineManagement -WarningAction SilentlyContinue
try {
    Connect-ExchangeOnline -AccessToken $env:E7LAB_EXCHANGE_TOKEN -Organization $Organization -ShowBanner:$false -CommandName Get-AdminAuditLogConfig -WarningAction SilentlyContinue | Out-Null
    $out.audit = [bool](Get-AdminAuditLogConfig).UnifiedAuditLogIngestionEnabled
} catch { $out.auditError = [string]$_.Exception.Message }
try { Disconnect-ExchangeOnline -Confirm:$false -WarningAction SilentlyContinue | Out-Null } catch {}
try {
    Connect-IPPSSession -AccessToken $env:E7LAB_COMPLIANCE_TOKEN -Organization $Organization -ShowBanner:$false -CommandName Get-DlpCompliancePolicy, Get-FeatureConfiguration -WarningAction SilentlyContinue | Out-Null
    $out.policies = @(Get-DlpCompliancePolicy | ForEach-Object { [ordered]@{ name = [string]$_.Name; mode = [string]$_.Mode; enabled = [bool]$_.Enabled } })
    try {
        $out.policies += @(Get-FeatureConfiguration -FeatureScenario KnowYourData | ForEach-Object { [ordered]@{ name = [string]$_.Name; mode = [string]$_.Mode; enabled = ([string]$_.Mode -ne 'Disable') } })
    } catch { $out.featureError = [string]$_.Exception.Message }
} catch { $out.complianceError = [string]$_.Exception.Message }
try { Disconnect-ExchangeOnline -Confirm:$false -WarningAction SilentlyContinue | Out-Null } catch {}
Write-Output ('E7LAB-RESULT:' + ($out | ConvertTo-Json -Compress -Depth 4))
