# Read-only check of the unified audit log and the Purview DSPM for AI
# policies. With the ExchangeOnlineManagement module (3.8.0 or later,
# installed first, at most once a day, if it is missing), each session is
# limited to the Get-* cmdlets it needs. Without a module this PowerShell can
# use, the script makes the same read-only Get-* calls the module makes,
# straight to the Exchange Online and Security & Compliance admin services.
# Nothing can be changed either way. Tokens come from the app in the
# environment and are never printed. Output: one JSON line.
param([Parameter(Mandatory)][string]$Organization)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
if ($PSVersionTable.PSVersion.Major -lt 6) {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
}
$out = [ordered]@{}

# The module, where this PowerShell can use it: 3.8.0 or later signs in with
# the app's token (Connect-IPPSSession -AccessToken). 3.10.0 and later need
# PowerShell 7.6, 3.5.0 to 3.9.2 need 7.4, and Windows PowerShell loads any.
$shellVersion = $PSVersionTable.PSVersion
$exoMax = if ($shellVersion.Major -lt 6 -or $shellVersion -ge [version]'7.6') { $null } elseif ($shellVersion -ge [version]'7.4') { [version]'3.9.2' } else { [version]'0.0' }
function Get-UsableExo {
    @(Get-Module -ListAvailable ExchangeOnlineManagement | Where-Object { $_.Version -ge [version]'3.8.0' -and (-not $exoMax -or $_.Version -le $exoMax) } | Sort-Object Version -Descending)
}

# An install is tried at most once a day: a blocked feed or a slow network
# then costs one slow read, not every read (the read has four minutes in all).
$stateDir = if ($env:ME7LAB_STATE_DIR) { $env:ME7LAB_STATE_DIR } else { Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'ME7LabHydrator' }
$marker = Join-Path $stateDir 'exo-install-tried.txt'
$triedToday = (Test-Path -LiteralPath $marker) -and (((Get-Date) - (Get-Item -LiteralPath $marker).LastWriteTime).TotalHours -lt 24)

if ((Get-UsableExo).Count -eq 0 -and $exoMax -ne [version]'0.0' -and $triedToday) {
    $out.moduleInstallSkipped = 'an install was tried in the last 24 hours'
} elseif ((Get-UsableExo).Count -eq 0 -and $exoMax -ne [version]'0.0') {
    # The installer or the computer check normally put it here; if not, add it
    # for this user. It comes from the package feeds this PC's own setup
    # registered: a company feed first, the public Gallery after it. A feed
    # the company removed is never added back: the read then runs without it.
    try {
        [void][IO.Directory]::CreateDirectory($stateDir)
        [IO.File]::WriteAllText($marker, (Get-Date -Format o))
    } catch { }
    try {
        if ($shellVersion.Major -lt 6) {
            if (-not (Get-PackageProvider -ListAvailable -Name NuGet -ErrorAction SilentlyContinue | Where-Object { $_.Version -ge [version]'2.8.5.201' })) {
                Install-PackageProvider -Name NuGet -MinimumVersion 2.8.5.201 -Scope CurrentUser -Force | Out-Null
            }
        }
        $feeds = @(Get-PSRepository -ErrorAction SilentlyContinue)
        $feeds = @($feeds | Where-Object { $_.Name -ne 'PSGallery' -and $_.InstallationPolicy -eq 'Trusted' }) + @($feeds | Where-Object { $_.Name -ne 'PSGallery' -and $_.InstallationPolicy -ne 'Trusted' }) + @($feeds | Where-Object { $_.Name -eq 'PSGallery' })
        $refused = @()
        $range = @{}
        if ($exoMax) { $range.MaximumVersion = [string]$exoMax }
        foreach ($feed in $feeds) {
            try {
                Install-Module -Name ExchangeOnlineManagement -Scope CurrentUser -Repository $feed.Name -MinimumVersion 3.8.0 @range -Force -AllowClobber -ErrorAction Stop
                $out.moduleInstalled = $true
                $out.moduleFeed = [string]$feed.Name
                break
            } catch { $refused += "$($feed.Name): $($_.Exception.Message)" }
        }
        if ($out.moduleInstalled) { try { [IO.File]::Delete($marker) } catch { } }
        else { $out.moduleInstallError = $(if ($refused) { $refused -join ' | ' } else { 'no package feed is registered' }) }
    } catch { $out.moduleInstallError = [string]$_.Exception.Message }
}

# --- Without the module: the admin services' own read calls ---------------

# The mailbox that anchors organisation-wide reads.
$Anchor = "UPN:SystemMailbox{bb558c35-97f1-4cb9-8ff7-d53741dc928c}@$Organization"

# The tenant id, from the token's claims.
function Get-TokenTenant([string]$Token) {
    $part = $Token.Split('.')[1].Replace('-', '+').Replace('_', '/')
    switch ($part.Length % 4) { 2 { $part += '==' } 3 { $part += '=' } }
    [string](ConvertFrom-Json ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($part)))).tid
}

# The regional host that serves this tenant. The service answers a discovery
# request with a redirect whose host name starts with the region (nam13b and
# the like); when it does not, the main host serves the call.
function Resolve-AdminApi([string]$ServiceHost, [string]$Token, [string]$Tenant) {
    $main = "https://$ServiceHost/adminapi/beta/$Tenant/InvokeCommand"
    $handler = $null; $client = $null; $request = $null; $response = $null
    try {
        Add-Type -AssemblyName System.Net.Http -ErrorAction SilentlyContinue
        $handler = [System.Net.Http.HttpClientHandler]::new()
        $handler.AllowAutoRedirect = $false
        $client = [System.Net.Http.HttpClient]::new($handler)
        $client.Timeout = [TimeSpan]::FromSeconds(15)
        $request = [System.Net.Http.HttpRequestMessage]::new([System.Net.Http.HttpMethod]::Get, "https://$ServiceHost/AdminApi/v1.0/$Tenant/EXOModuleFile")
        [void]$request.Headers.TryAddWithoutValidation('Authorization', "Bearer $Token")
        [void]$request.Headers.TryAddWithoutValidation('X-AnchorMailbox', $Anchor)
        $response = $client.SendAsync($request).GetAwaiter().GetResult()
        $code = [int]$response.StatusCode
        $location = $response.Headers.Location
        if ($code -ge 300 -and $code -lt 400 -and $location) {
            if (-not $location.IsAbsoluteUri) { $location = [Uri]::new([Uri]::new("https://$ServiceHost"), $location) }
            $region = $location.Host.Split('.')[0]
            if ($location.Host -ne $ServiceHost -and $location.Host -match '\.(office365|outlook)\.com$' -and $region -match '^[a-z]{2,6}[0-9]{1,4}[a-z]?$') {
                return @("https://$region.$ServiceHost/adminapi/beta/$Tenant/InvokeCommand", $main)
            }
        }
    } catch {
    } finally {
        foreach ($item in @($response, $request, $client, $handler)) { if ($item) { $item.Dispose() } }
    }
    return @($main)
}

# Runs one Get-* cmdlet through the service and returns its objects. The
# reason the service gives is kept for the error; the token never is.
function Invoke-AdminCmdlet([string[]]$Endpoints, [string]$Token, [string]$Cmdlet, [hashtable]$Parameters = @{}) {
    if ($Cmdlet -notlike 'Get-*') { throw "Only Get-* cmdlets are read here, not $Cmdlet." }
    $body = [Text.Encoding]::UTF8.GetBytes((@{ CmdletInput = @{ CmdletName = $Cmdlet; Parameters = $Parameters } } | ConvertTo-Json -Depth 5 -Compress))
    $headers = @{ Authorization = "Bearer $Token"; 'X-AnchorMailbox' = $Anchor; 'X-ResponseFormat' = 'json'; Prefer = 'odata.maxpagesize=1000' }
    $last = $null
    foreach ($endpoint in $Endpoints) {
        try {
            $response = Invoke-RestMethod -Method POST -Uri $endpoint -Headers $headers -Body $body -ContentType 'application/json' -UseBasicParsing -TimeoutSec 90
            return @($response.value)
        } catch {
            $reason = $null
            if ($_.ErrorDetails -and $_.ErrorDetails.Message) {
                try { $err = (ConvertFrom-Json $_.ErrorDetails.Message).error; $reason = @($err.details | ForEach-Object { $_.message } | Where-Object { $_ })[0]; if (-not $reason) { $reason = $err.message } } catch { }
            }
            $last = if ($reason) { "$Cmdlet was refused: $reason" } else { "$Cmdlet failed: $($_.Exception.Message)" }
        }
    }
    throw $last
}

# The admin services' read calls, as the module makes them.
function Read-Direct {
    $out.via = 'direct'
    foreach ($key in 'audit', 'auditError', 'policies', 'complianceError', 'featureError') { $out.Remove($key) }
    try {
        $tenant = Get-TokenTenant $env:ME7LAB_EXCHANGE_TOKEN
        $exchange = Resolve-AdminApi 'outlook.office365.com' $env:ME7LAB_EXCHANGE_TOKEN $tenant
        $config = Invoke-AdminCmdlet $exchange $env:ME7LAB_EXCHANGE_TOKEN 'Get-AdminAuditLogConfig' | Select-Object -First 1
        if ($null -eq $config -or $null -eq $config.UnifiedAuditLogIngestionEnabled) { throw 'Get-AdminAuditLogConfig gave no audit setting.' }
        $out.audit = [bool]$config.UnifiedAuditLogIngestionEnabled
    } catch { $out.auditError = [string]$_.Exception.Message }
    try {
        $tenant = Get-TokenTenant $env:ME7LAB_COMPLIANCE_TOKEN
        $compliance = Resolve-AdminApi 'ps.compliance.protection.outlook.com' $env:ME7LAB_COMPLIANCE_TOKEN $tenant
        $out.policies = @(Invoke-AdminCmdlet $compliance $env:ME7LAB_COMPLIANCE_TOKEN 'Get-DlpCompliancePolicy' | ForEach-Object { [ordered]@{ name = [string]$_.Name; mode = [string]$_.Mode; enabled = [bool]$_.Enabled } })
        try {
            $out.policies += @(Invoke-AdminCmdlet $compliance $env:ME7LAB_COMPLIANCE_TOKEN 'Get-FeatureConfiguration' @{ FeatureScenario = 'KnowYourData' } | ForEach-Object { [ordered]@{ name = [string]$_.Name; mode = [string]$_.Mode; enabled = ([string]$_.Mode -ne 'Disable') } })
        } catch { $out.featureError = [string]$_.Exception.Message }
    } catch { $out.complianceError = [string]$_.Exception.Message }
}

# The newest module this PowerShell loads; otherwise (none, too old, or left
# broken by a blocked or cut-off install) the direct calls.
$useModule = $false
foreach ($exo in Get-UsableExo) {
    try {
        Import-Module $exo.Path -WarningAction SilentlyContinue -ErrorAction Stop
        $useModule = $true
        $out.moduleVersion = [string]$exo.Version
        break
    } catch { $out.moduleError = [string]$_.Exception.Message }
}
if ($useModule) {
    $out.via = 'module'
    try {
        Connect-ExchangeOnline -AccessToken $env:ME7LAB_EXCHANGE_TOKEN -Organization $Organization -ShowBanner:$false -CommandName Get-AdminAuditLogConfig -WarningAction SilentlyContinue | Out-Null
        $out.audit = [bool](Get-AdminAuditLogConfig).UnifiedAuditLogIngestionEnabled
    } catch { $out.auditError = [string]$_.Exception.Message }
    try { Disconnect-ExchangeOnline -Confirm:$false -WarningAction SilentlyContinue | Out-Null } catch {}
    try {
        Connect-IPPSSession -AccessToken $env:ME7LAB_COMPLIANCE_TOKEN -Organization $Organization -ShowBanner:$false -CommandName Get-DlpCompliancePolicy, Get-FeatureConfiguration -WarningAction SilentlyContinue | Out-Null
        $out.policies = @(Get-DlpCompliancePolicy | ForEach-Object { [ordered]@{ name = [string]$_.Name; mode = [string]$_.Mode; enabled = [bool]$_.Enabled } })
        try {
            $out.policies += @(Get-FeatureConfiguration -FeatureScenario KnowYourData | ForEach-Object { [ordered]@{ name = [string]$_.Name; mode = [string]$_.Mode; enabled = ([string]$_.Mode -ne 'Disable') } })
        } catch { $out.featureError = [string]$_.Exception.Message }
    } catch { $out.complianceError = [string]$_.Exception.Message }
    try { Disconnect-ExchangeOnline -Confirm:$false -WarningAction SilentlyContinue | Out-Null } catch {}
    # Neither read worked through the module (a sign-in it could not make):
    # the direct calls may still work, and say why when they do not.
    if ($out.Contains('auditError') -and $out.Contains('complianceError')) {
        $out.moduleReadError = "$($out.auditError) | $($out.complianceError)"
        Read-Direct
    }
} else {
    Read-Direct
}
Write-Output ('ME7LAB-RESULT:' + ($out | ConvertTo-Json -Compress -Depth 4))
