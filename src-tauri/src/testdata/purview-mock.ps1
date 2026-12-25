param([string]$Script, [string]$Mode = 'direct')
# Stand-ins for the module and the admin services. No module is installed,
# so the script installs it from the registered feeds (all of which refuse
# here) and then reads through the services directly.
$global:Calls = [System.Collections.Generic.List[string]]::new()
$global:Mode = $Mode
function global:Get-Module {
    if ($args -notcontains 'ExchangeOnlineManagement') { return }
    # An old module that cannot sign in with a token: as good as none.
    if ($global:Mode -eq 'old') { return [pscustomobject]@{ Name = 'ExchangeOnlineManagement'; Version = [version]'3.5.0'; Path = 'old.psd1' } }
}
function global:Import-Module { throw 'the module is not installed' }
function global:Get-PackageProvider { [pscustomobject]@{ Name = 'NuGet'; Version = [version]'2.8.5.208' } }
function global:Install-PackageProvider { throw 'the NuGet provider is already there' }
function global:Get-PSRepository {
    if ($global:Mode -eq 'nofeed' -and -not $global:Registered) { return }
    if ($global:Mode -eq 'nofeed') { return [pscustomobject]@{ Name = 'PSGallery'; InstallationPolicy = 'Untrusted' } }
    # The public Gallery listed first, as a script of ours once added it back.
    @([pscustomobject]@{ Name = 'PSGallery'; InstallationPolicy = 'Untrusted' }, [pscustomobject]@{ Name = 'other-feed'; InstallationPolicy = 'Untrusted' }, [pscustomobject]@{ Name = 'company-feed'; InstallationPolicy = 'Trusted' })
}
function global:Register-PSRepository { $global:Calls.Add('REGISTER'); $global:Registered = $true }
function global:Install-Module {
    [CmdletBinding()]
    param([string]$Name, [string]$Scope, [string]$Repository, [string]$MinimumVersion, [string]$MaximumVersion, [switch]$Force, [switch]$AllowClobber)
    $global:Calls.Add("INSTALL $Repository")
    if ($Repository -eq 'PSGallery') { throw "Package '$Name' failed to download." }
    throw "No match was found for the specified search criteria and module name '$Name'."
}
function global:Invoke-RestMethod {
    param([string]$Method, [string]$Uri, $Headers, $Body, [string]$ContentType, [switch]$UseBasicParsing, [int]$TimeoutSec)
    $sent = [Text.Encoding]::UTF8.GetString($Body) | ConvertFrom-Json
    $cmdlet = $sent.CmdletInput.CmdletName
    $global:Calls.Add("POST $Uri $cmdlet")
    if ($Method -ne 'POST') { throw 'only POST' }
    if ($Headers['X-AnchorMailbox'] -ne 'UPN:SystemMailbox{bb558c35-97f1-4cb9-8ff7-d53741dc928c}@lab.example') { throw 'anchor' }
    if ($Uri -match '^https://([a-z0-9]+\.)?outlook\.office365\.com/adminapi/beta/aaaaaaaa-1111-2222-3333-444444444444/InvokeCommand$') {
        if ($Headers.Authorization -ne "Bearer $global:ExchangeToken") { throw 'the Exchange call has the wrong token' }
        if ($global:Mode -eq 'refused') {
            $e = [System.Exception]::new('Response status code does not indicate success: 403 (Forbidden).'); $r = [System.Management.Automation.ErrorRecord]::new($e, 'x', 'NotSpecified', $null)
            $r.ErrorDetails = [System.Management.Automation.ErrorDetails]::new('{"error":{"code":"Forbidden","message":"Access denied.","details":[{"message":"The user isn''t assigned to any management roles."}]}}'); throw $r
        }
        if ($cmdlet -eq 'Get-AdminAuditLogConfig') { return [pscustomobject]@{ value = @([pscustomobject]@{ UnifiedAuditLogIngestionEnabled = $true }) } }
    }
    if ($Uri -match '^https://([a-z0-9]+\.)?ps\.compliance\.protection\.outlook\.com/adminapi/beta/aaaaaaaa-1111-2222-3333-444444444444/InvokeCommand$') {
        if ($Headers.Authorization -ne "Bearer $global:ComplianceToken") { throw 'the compliance call has the wrong token' }
        if ($cmdlet -eq 'Get-DlpCompliancePolicy') { return [pscustomobject]@{ value = @([pscustomobject]@{ Name = 'DSPM for AI: Detect sensitive info added to AI sites'; Mode = 'Enable'; Enabled = $true }) } }
        if ($cmdlet -eq 'Get-FeatureConfiguration' -and $sent.CmdletInput.Parameters.FeatureScenario -eq 'KnowYourData') { return [pscustomobject]@{ value = @([pscustomobject]@{ Name = 'DSPM for AI - Capture interactions for Copilot experiences'; Mode = 'Enable' }) } }
    }
    throw "unexpected $Method $Uri $cmdlet"
}
function Get-FakeToken([string]$Audience) {
    $payload = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes("{`"tid`":`"aaaaaaaa-1111-2222-3333-444444444444`",`"aud`":`"$Audience`"}")).TrimEnd('=').Replace('+', '-').Replace('/', '_')
    "eyJhbGciOiJub25lIn0.$payload.sig-$($Audience.Length)"
}
$global:ExchangeToken = Get-FakeToken 'https://outlook.office365.com'
$global:ComplianceToken = Get-FakeToken 'https://ps.compliance.protection.outlook.com'
$env:ME7LAB_EXCHANGE_TOKEN = $global:ExchangeToken
$env:ME7LAB_COMPLIANCE_TOKEN = $global:ComplianceToken
& $Script -Organization lab.example
foreach ($call in $global:Calls) { "CALL: $call" }
