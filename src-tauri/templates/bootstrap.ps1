param(
    [Parameter(Mandatory = $true)][string]$TenantId,
    [string]$GraphScopes = '',
    [string]$RemoveAppId = '',
    # The client ID this lab used before. Reused only when tenant setup created
    # it (tagged) and it passes the same checks as any other tagged app.
    [string]$KnownAppId = ''
)
# Microsoft ME7 Lab Hydrator per-tenant bootstrap.
#
# Creates (or reuses) a single-tenant public-client app registration named
# "Microsoft ME7 Lab Hydrator" in YOUR tenant, and grants the delegated permissions it
# needs to YOU only (consentType Principal), not to every user in the tenant.
# The app signs the admin in and passes the token in ME7LAB_GRAPH_TOKEN; the
# script then uses plain Graph web calls. Run by hand without it, the Microsoft
# Graph PowerShell module's own sign-in is used, so no client ID has to exist
# beforehand. Run with -RemoveAppId to delete the registration.
#
# Output: one JSON line on stdout, prefixed with "ME7LAB-RESULT:".
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
# Plain text errors: the app shows them as-is, so no colour escape codes.
if ($PSStyle) { $PSStyle.OutputRendering = 'PlainText' }

function Write-Step([string]$Text) { [Console]::Error.WriteLine("ME7LAB-STEP: $Text") }

# Any failure: one clean line the app can show, with the script line number.
trap {
    $line = $_.InvocationInfo.ScriptLineNumber
    [Console]::Error.WriteLine("ME7LAB-ERROR: $($_.Exception.Message) (bootstrap.ps1 line $line)")
    exit 1
}

if ($env:ME7LAB_GRAPH_TOKEN) {
    # The app signed the admin in already (its own browser flow), so plain
    # Graph web calls do. No PowerShell module and nothing from the PowerShell
    # Gallery, which some organisations block.
    $script:GraphToken = $env:ME7LAB_GRAPH_TOKEN
    Remove-Item Env:ME7LAB_GRAPH_TOKEN
    if ($PSVersionTable.PSVersion.Major -lt 6) {
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
    }
    # The two Graph PowerShell commands this script uses, as web calls.
    function Invoke-MgGraphRequest([string]$Method = 'GET', [string]$Uri, [string]$Body) {
        $request = @{
            Method          = $Method
            Uri             = "https://graph.microsoft.com/$Uri"
            Headers         = @{ Authorization = "Bearer $script:GraphToken" }
            UseBasicParsing = $true
        }
        if ($Body) {
            $request.Body = [Text.Encoding]::UTF8.GetBytes($Body)
            $request.ContentType = 'application/json'
        }
        try {
            Invoke-RestMethod @request
        } catch {
            # Graph's own reason (for example "Insufficient privileges"), not
            # just the HTTP status. The token is never part of it.
            $reason = $null
            if ($_.ErrorDetails -and $_.ErrorDetails.Message) {
                try { $reason = (ConvertFrom-Json $_.ErrorDetails.Message).error.message } catch { }
            }
            if ($reason) { throw "Microsoft Graph refused $Method $($Uri.Split('?')[0]): $reason" }
            throw
        }
    }
    function Disconnect-MgGraph { $script:GraphToken = $null }
    # Who signed in, and the tenant the token was issued for (its claims), so
    # no Graph call is needed for either.
    $payload = $script:GraphToken.Split('.')[1].Replace('-', '+').Replace('_', '/')
    $payload += '=' * ((4 - $payload.Length % 4) % 4)
    $script:Claims = ConvertFrom-Json ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($payload)))
    $context = [pscustomobject]@{ TenantId = [string]$script:Claims.tid }
} else {
    # Run by hand, without the app: the Microsoft Graph PowerShell module signs in.
    if (-not (Get-Module -ListAvailable -Name Microsoft.Graph.Authentication)) {
        Write-Step 'Installing the Microsoft.Graph.Authentication module for the current user...'
        if ($PSVersionTable.PSVersion.Major -lt 6) {
            # Windows PowerShell 5.1 (built into Windows): needs TLS 1.2 and the
            # NuGet provider before Install-Module can run without prompting.
            [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
            if (-not (Get-PackageProvider -ListAvailable -Name NuGet -ErrorAction SilentlyContinue | Where-Object { $_.Version -ge [version]'2.8.5.201' })) {
                Write-Step 'Installing the NuGet package provider for the current user...'
                Install-PackageProvider -Name NuGet -MinimumVersion 2.8.5.201 -Scope CurrentUser -Force | Out-Null
            }
        }
        # From the package feeds this PC's own setup registered: a company feed
        # first, the public Gallery after it. A feed the company removed is
        # never added back.
        $feeds = @(Get-PSRepository -ErrorAction SilentlyContinue)
        $feeds = @($feeds | Where-Object { $_.Name -ne 'PSGallery' -and $_.InstallationPolicy -eq 'Trusted' }) + @($feeds | Where-Object { $_.Name -ne 'PSGallery' -and $_.InstallationPolicy -ne 'Trusted' }) + @($feeds | Where-Object { $_.Name -eq 'PSGallery' })
        $refused = @()
        foreach ($feed in $feeds) {
            try {
                Install-Module Microsoft.Graph.Authentication -Scope CurrentUser -Force -AllowClobber -Repository $feed.Name -ErrorAction Stop
                $refused = $null
                break
            } catch { $refused += "$($feed.Name): $($_.Exception.Message)" }
        }
        if ($null -ne $refused) {
            throw "Could not install the Microsoft Graph module ($(if ($refused) { $refused -join '; ' } else { 'no package feed is registered' })). Run tenant setup from the app instead: it needs no module."
        }
    }
    Import-Module Microsoft.Graph.Authentication
    Write-Step 'Sign in as a Global Administrator of the lab tenant in the browser window...'
    Connect-MgGraph -TenantId $TenantId -Scopes 'Application.ReadWrite.All', 'DelegatedPermissionGrant.ReadWrite.All' -NoWelcome
    $context = Get-MgContext
}
$tag = 'me7-lab-hydrator'
# The tag before 1.0.62: such a registration is reused and gets today's name and tag.
$earlierTag = 'e7-lab-hydrator'

function Get-Sp([string]$AppId) {
    (Invoke-MgGraphRequest -Method GET -Uri "v1.0/servicePrincipals?`$filter=appId eq '$AppId'&`$select=id,appId,oauth2PermissionScopes").value | Select-Object -First 1
}

# Adds a Microsoft service principal to the tenant. A new one may not be
# readable at once (the directory takes a moment), so the answer to the add
# is kept, and read again for up to 30 seconds only if it lacks its permissions.
function Add-Sp([string]$AppId) {
    $sp = Invoke-MgGraphRequest -Method POST -Uri 'v1.0/servicePrincipals' -Body (@{ appId = $AppId } | ConvertTo-Json)
    for ($i = 0; @($sp.oauth2PermissionScopes).Count -eq 0 -and $i -lt 10; $i++) {
        Start-Sleep -Seconds 3
        $read = Get-Sp $AppId
        if ($read) { $sp = $read }
    }
    $sp
}

if ($RemoveAppId) {
    $app = (Invoke-MgGraphRequest -Method GET -Uri "v1.0/applications?`$filter=appId eq '$RemoveAppId'&`$select=id,appId,displayName,tags").value | Select-Object -First 1
    $kept = ''
    if ($app -and ($app.tags -contains $tag -or $app.tags -contains $earlierTag)) {
        # The tag is public: delete only a registration you alone own.
        $meId = if ($script:Claims -and $script:Claims.oid) { [string]$script:Claims.oid } else { [string](Invoke-MgGraphRequest -Method GET -Uri 'v1.0/me?$select=id').id }
        $owners = @((Invoke-MgGraphRequest -Method GET -Uri "v1.0/applications/$($app.id)/owners?`$select=id").value | ForEach-Object { [string]$_.id })
        $why = ''
        if ($owners.Count -gt 0 -and -not ($owners -contains $meId)) { $why = 'you are not an owner, so another admin set it up and may still use it' }
        elseif (@($owners | Where-Object { $_ -ne $meId }).Count -gt 0) { $why = 'other accounts also own it' }
        if ($why) {
            # Left for its other owners, but nothing of yours stays granted on it.
            $revoked = 'Your own consent to it was removed.'
            try {
                $appSp = Get-Sp $app.appId
                if ($appSp) {
                    foreach ($grant in @((Invoke-MgGraphRequest -Method GET -Uri "v1.0/oauth2PermissionGrants?`$filter=clientId eq '$($appSp.id)' and principalId eq '$meId'").value)) {
                        Invoke-MgGraphRequest -Method DELETE -Uri "v1.0/oauth2PermissionGrants/$($grant.id)" | Out-Null
                    }
                }
            } catch { $revoked = "Your own consent to it could not be removed ($($_.Exception.Message)): remove it under Enterprise applications > Permissions." }
            $kept = "The app registration $($app.appId) ($($app.displayName)) was left in place: $why. $revoked Delete it under App registrations in the Entra admin center once nobody uses it."
            Write-Step $kept
        } else {
            Write-Step 'Deleting the lab app registration...'
            Invoke-MgGraphRequest -Method DELETE -Uri "v1.0/applications/$($app.id)" | Out-Null
            Start-Sleep -Seconds 5
            try { Invoke-MgGraphRequest -Method DELETE -Uri "v1.0/directory/deletedItems/$($app.id)" | Out-Null } catch { }
        }
    }
    Disconnect-MgGraph | Out-Null
    Write-Output ('ME7LAB-RESULT:' + (@{ removed = $true; tenantId = $context.TenantId; kept = $kept } | ConvertTo-Json -Compress))
    exit 0
}

if ($script:Claims -and $script:Claims.oid) {
    $upn = if ($script:Claims.upn) { [string]$script:Claims.upn } else { [string]$script:Claims.preferred_username }
    $me = [pscustomobject]@{ id = [string]$script:Claims.oid; userPrincipalName = $upn }
} else {
    $me = Invoke-MgGraphRequest -Method GET -Uri 'v1.0/me?$select=id,userPrincipalName'
}
$graphSp = Get-Sp '00000003-0000-0000-c000-000000000000'
$armAppId = '797f4846-ba00-4fd7-ba43-dac1f8f63013'
$armSp = Get-Sp $armAppId
if (-not $armSp) {
    Write-Step 'Adding the Azure Service Management service principal to the tenant...'
    $armSp = Add-Sp $armAppId
}

# Microsoft Foundry agents (data plane https://ai.azure.com). Optional: skipped if the tenant lacks it.
$foundryAppId = '18a66f5f-dbdf-4c17-9dd7-1634712a9cbe'
$foundrySp = Get-Sp $foundryAppId
if (-not $foundrySp) {
    try {
        $foundrySp = Add-Sp $foundryAppId
    } catch { Write-Step 'Microsoft Foundry is not available in this tenant; skipping its permission.' }
}
$foundryScope = if ($foundrySp) { @($foundrySp.oauth2PermissionScopes) | Where-Object { $_.value -eq 'user_impersonation' } | Select-Object -First 1 }
if ($foundrySp -and -not $foundryScope) {
    Write-Step 'Microsoft Foundry was just added to this tenant and its permission cannot be read yet. Choose Set up this tenant again in a minute, so the lab can create its Foundry agent.'
}

# Microsoft Defender EASM data plane, for the lab's EASM option. Optional: skipped if the tenant lacks it.
$easmAppId = 'b7faa489-a4c8-4b39-bb0c-842c3de2de6a'
$easmWanted = @('Workspace.Read.All', 'DiscoveryGroup.ReadWrite.All', 'DiscoveryRun.ReadWrite.All', 'AssetResource.ReadWrite.All', 'Task.Read.All')
$easmSp = Get-Sp $easmAppId
if (-not $easmSp) {
    try {
        $easmSp = Add-Sp $easmAppId
    } catch { Write-Step 'Microsoft Defender EASM is not available in this tenant; skipping its permission.' }
}
$easmScopes = if ($easmSp) { @(foreach ($name in $easmWanted) { @($easmSp.oauth2PermissionScopes) | Where-Object { $_.value -eq $name } | Select-Object -First 1 }) } else { @() }
if ($easmSp -and $easmScopes.Count -eq 0) {
    Write-Step 'Microsoft Defender EASM was just added to this tenant and its permissions cannot be read yet. Choose Set up this tenant again in a minute, so the lab can run EASM discovery.'
}

# Perception's MCP server (Security Copilot API), to start pen tests from the app. Optional.
$perceptionAppId = 'bb3d68c2-d09e-4455-94a0-e323996dbaa3'
$perceptionSp = Get-Sp $perceptionAppId
$perceptionScope = if ($perceptionSp) { @($perceptionSp.oauth2PermissionScopes) | Where-Object { $_.value -eq 'Perception.Operate.All' } | Select-Object -First 1 }
if (-not $perceptionScope) {
    Write-Step 'Perception is not set up in this tenant yet; the app cannot start its pen tests. Choose Set up this tenant again after you set up Perception.'
}

# Office 365 Exchange Online, Exchange.Manage: read-only checks of the audit
# log and the Purview DSPM policies. Optional: skipped if the tenant lacks it.
$exchangeAppId = '00000002-0000-0ff1-ce00-000000000000'
$exchangeSp = Get-Sp $exchangeAppId
$exchangeScope = if ($exchangeSp) { @($exchangeSp.oauth2PermissionScopes) | Where-Object { $_.value -eq 'Exchange.Manage' } | Select-Object -First 1 }
if (-not $exchangeScope) { Write-Step 'Exchange Online is not available in this tenant; the app will ask you to confirm the Purview step instead.' }

if (-not $graphSp) { throw 'Could not read the Microsoft Graph service principal in this tenant.' }
$known = @{}
foreach ($item in @($graphSp.oauth2PermissionScopes)) { if ($item.value) { $known[[string]$item.value] = [string]$item.id } }
# offline_access/openid/profile are OpenID Connect scopes; Entra grants them
# without listing them on the app, so they are not required here.
$wanted = @($GraphScopes -split '\s+' | Where-Object { $_ }) | Select-Object -Unique
$graphAccess = @()
$skipped = @()
foreach ($name in $wanted) {
    if ($known.ContainsKey($name)) { $graphAccess += @{ id = $known[$name]; type = 'Scope' } }
    else { $skipped += $name }
}
if ($skipped.Count -gt 0) {
    Write-Step ("Skipped permissions this tenant does not offer yet: " + ($skipped -join ', ') + ". The features that need them ask you to confirm by hand; choose Set up this tenant again once Microsoft offers them.")
}
if ($graphAccess.Count -eq 0) { throw "None of the requested Microsoft Graph permissions were found ($($known.Count) known in this tenant)." }
$armScope = @($armSp.oauth2PermissionScopes) | Where-Object { $_.value -eq 'user_impersonation' } | Select-Object -First 1
if (-not $armScope) { throw 'Could not find the Azure Service Management user_impersonation permission in this tenant.' }

$body = @{
    displayName            = 'Microsoft ME7 Lab Hydrator'
    signInAudience         = 'AzureADMyOrg'
    # Off: the app signs in through the browser only, never with a device code.
    isFallbackPublicClient = $false
    tags                   = @($tag)
    publicClient           = @{ redirectUris = @('http://localhost') }
    requiredResourceAccess = @(
        @{ resourceAppId = '00000003-0000-0000-c000-000000000000'; resourceAccess = $graphAccess },
        @{ resourceAppId = $armAppId; resourceAccess = @(@{ id = $armScope.id; type = 'Scope' }) }
    )
}
if ($exchangeScope) {
    $body.requiredResourceAccess += @{ resourceAppId = $exchangeAppId; resourceAccess = @(@{ id = $exchangeScope.id; type = 'Scope' }) }
}
if ($foundryScope) {
    $body.requiredResourceAccess += @{ resourceAppId = $foundryAppId; resourceAccess = @(@{ id = $foundryScope.id; type = 'Scope' }) }
}
if ($easmScopes.Count -gt 0) {
    $body.requiredResourceAccess += @{ resourceAppId = $easmAppId; resourceAccess = @($easmScopes | ForEach-Object { @{ id = $_.id; type = 'Scope' } }) }
}

if ($perceptionScope) {
    $body.requiredResourceAccess += @{ resourceAppId = $perceptionAppId; resourceAccess = @(@{ id = $perceptionScope.id; type = 'Scope' }) }
}

# BEGIN Select-LabApp
# Which existing app registration may be reused. The tag is public: anyone who
# can register apps can carry it. So an app is reused only when it is the one
# this lab set up before, or when nobody but the signed-in admin owns it (one
# nobody owns can be changed only by an administrator: setup before 1.0.30
# made them so), it has no secrets, certificates or federated credentials,
# and its only redirect is the public-client http://localhost. Anything else
# is left alone and a new app is created.
function Test-LabAppSafe($App, [string[]]$OwnerIds, [int]$FederatedCount, [string]$MeId) {
    if (-not (@($App.tags | Where-Object { $_ -in 'me7-lab-hydrator', 'e7-lab-hydrator' }).Count)) { return 'tenant setup did not create it (it has no me7-lab-hydrator tag)' }
    if (@($OwnerIds).Count -gt 0 -and -not ($OwnerIds -contains $MeId)) { return 'you are not an owner' }
    if (@($OwnerIds | Where-Object { $_ -ne $MeId }).Count -gt 0) { return 'other accounts also own it' }
    if (@($App.passwordCredentials).Count -gt 0 -or @($App.keyCredentials).Count -gt 0) { return 'it has secrets or certificates' }
    if ($FederatedCount -gt 0) { return 'it has federated credentials' }
    $redirects = @($App.publicClient.redirectUris) + @($App.web.redirectUris) + @($App.spa.redirectUris) | Where-Object { $_ }
    if (@($redirects | Where-Object { $_ -ne 'http://localhost' }).Count -gt 0) { return 'it has other redirect addresses' }
    return ''
}
# END Select-LabApp

# Whether anyone but you consented to the registration: another admin's lab
# signs in with it (setup gives consent to the signed-in admin only).
function Test-OthersSignedIn($App) {
    $appSp = Get-Sp $App.appId
    if (-not $appSp) { return $false }
    $grants = @((Invoke-MgGraphRequest -Method GET -Uri "v1.0/oauth2PermissionGrants?`$filter=clientId eq '$($appSp.id)'&`$select=principalId").value)
    return @($grants | Where-Object { [string]$_.principalId -ne [string]$me.id }).Count -gt 0
}

$select = 'id,appId,displayName,tags,passwordCredentials,keyCredentials,publicClient,web,spa'
function Get-ReuseRefusal($App) {
    $owners = @((Invoke-MgGraphRequest -Method GET -Uri "v1.0/applications/$($App.id)/owners?`$select=id").value | ForEach-Object { [string]$_.id })
    $federated = @((Invoke-MgGraphRequest -Method GET -Uri "v1.0/applications/$($App.id)/federatedIdentityCredentials").value).Count
    Test-LabAppSafe $App $owners $federated ([string]$me.id)
}
$existing = $null
$knownApp = $null
if ($KnownAppId) {
    # The client ID this computer used. It may be an app registration the user
    # entered by hand: that one is never renamed, re-tagged or given consent.
    $knownApp = (Invoke-MgGraphRequest -Method GET -Uri "v1.0/applications?`$filter=appId eq '$KnownAppId'&`$select=$select").value | Select-Object -First 1
    if ($knownApp) {
        $why = Get-ReuseRefusal $knownApp
        if ($why -and (@($knownApp.tags) -contains $tag -or @($knownApp.tags) -contains $earlierTag) -and $why -ne 'you are not an owner') {
            # The lab's own registration, changed since: a second one would
            # leave this one (and your consent to it) behind.
            throw "The lab's app registration $($knownApp.appId) ($($knownApp.displayName)) was changed after tenant setup made it: $why. Undo that change under App registrations in the Entra admin center, or delete the registration there, then choose Set up this tenant again."
        }
        if ($why) {
            Write-Step "Leaving the app registration $($knownApp.appId) ($($knownApp.displayName)) unchanged: $why. The lab uses its own app registration instead."
        } else {
            $existing = $knownApp
        }
    }
}
if (-not $existing) {
    foreach ($candidate in @((Invoke-MgGraphRequest -Method GET -Uri "v1.0/applications?`$filter=tags/any(t:t eq '$tag') or tags/any(t:t eq '$earlierTag')&`$select=$select").value)) {
        if ($knownApp -and $candidate.id -eq $knownApp.id) { continue }
        $why = Get-ReuseRefusal $candidate
        # Another admin's lab may sign in with one nobody owns: that stays theirs.
        if (-not $why -and (Test-OthersSignedIn $candidate)) { $why = 'other accounts signed in with it' }
        if ($why) {
            Write-Step "Not reusing the app registration $($candidate.appId) ($($candidate.displayName)): $why. A new one is created."
        } else {
            $existing = $candidate
            break
        }
    }
}
if ($existing) {
    Write-Step 'Updating the existing lab app registration...'
    Invoke-MgGraphRequest -Method PATCH -Uri "v1.0/applications/$($existing.id)" -Body ($body | ConvertTo-Json -Depth 8) | Out-Null
    $appId = $existing.appId
    $appObjectId = $existing.id
} else {
    Write-Step 'Creating the lab app registration...'
    $created = Invoke-MgGraphRequest -Method POST -Uri 'v1.0/applications' -Body ($body | ConvertTo-Json -Depth 8)
    $appId = $created.appId
    $appObjectId = $created.id
}
# You own the lab's registration, so the next setup reuses it: Microsoft does
# not make you its owner for an app made through Graph. By the object id from
# the answer, since a new app may not be readable by its appId at once.
try {
    $labOwners = @((Invoke-MgGraphRequest -Method GET -Uri "v1.0/applications/$appObjectId/owners?`$select=id").value | ForEach-Object { [string]$_.id })
    if ($appObjectId -and -not ($labOwners -contains [string]$me.id)) {
        Invoke-MgGraphRequest -Method POST -Uri "v1.0/applications/$appObjectId/owners/`$ref" -Body (@{ '@odata.id' = "https://graph.microsoft.com/v1.0/directoryObjects/$($me.id)" } | ConvertTo-Json) | Out-Null
    }
} catch {
    Write-Step "Could not make you the owner of the lab app registration ($($_.Exception.Message)). The next setup may make another one; Remove the tenant setup still removes this one."
}

$sp = Get-Sp $appId
$posted = $false
for ($i = 0; -not $sp -and $i -lt 10; $i++) {
    if (-not $posted) {
        # Right after the app is created, the directory may not know it yet.
        try {
            Invoke-MgGraphRequest -Method POST -Uri 'v1.0/servicePrincipals' -Body (@{ appId = $appId; tags = @($tag) } | ConvertTo-Json) | Out-Null
            $posted = $true
        } catch {
            if ("$_" -notmatch 'valid application object') { throw }
        }
    }
    Start-Sleep -Seconds 3
    $sp = Get-Sp $appId
}
if (-not $sp) { throw 'The service principal for the lab app did not appear. Run setup again.' }

function Set-Grant([string]$ResourceId, [string]$Scope) {
    $filter = "clientId eq '$($sp.id)' and resourceId eq '$ResourceId' and principalId eq '$($me.id)'"
    $grant = (Invoke-MgGraphRequest -Method GET -Uri "v1.0/oauth2PermissionGrants?`$filter=$filter").value | Select-Object -First 1
    if ($grant) {
        Invoke-MgGraphRequest -Method PATCH -Uri "v1.0/oauth2PermissionGrants/$($grant.id)" -Body (@{ scope = $Scope } | ConvertTo-Json) | Out-Null
    } else {
        Invoke-MgGraphRequest -Method POST -Uri 'v1.0/oauth2PermissionGrants' -Body (@{
            clientId = $sp.id; consentType = 'Principal'; principalId = $me.id; resourceId = $ResourceId; scope = $Scope
        } | ConvertTo-Json) | Out-Null
    }
}
Write-Step "Granting permissions to $($me.userPrincipalName) only..."
$grantScopes = @($wanted | Where-Object { $known.ContainsKey($_) }) + @('offline_access', 'openid', 'profile' | Where-Object { $known.ContainsKey($_) })
Set-Grant $graphSp.id (($grantScopes | Select-Object -Unique) -join ' ')
Set-Grant $armSp.id 'user_impersonation'
if ($foundryScope) { Set-Grant $foundrySp.id 'user_impersonation' }
if ($easmScopes.Count -gt 0) { Set-Grant $easmSp.id (@($easmScopes | ForEach-Object { $_.value }) -join ' ') }
if ($perceptionScope) { Set-Grant $perceptionSp.id 'Perception.Operate.All' }
if ($exchangeScope) { Set-Grant $exchangeSp.id 'Exchange.Manage' }

# The tenant's name is only shown; without it the tenant ID from the sign-in does.
$org = $null
try {
    $org = (Invoke-MgGraphRequest -Method GET -Uri 'v1.0/organization?$select=id,displayName').value | Select-Object -First 1
} catch {
    if (-not $context.TenantId) { throw }
}
$tenantId = if ($org) { [string]$org.id } else { [string]$context.TenantId }
$tenantName = if ($org) { [string]$org.displayName } else { '' }
Disconnect-MgGraph | Out-Null
Write-Output ('ME7LAB-RESULT:' + (@{ appId = $appId; tenantId = $tenantId; tenantName = $tenantName } | ConvertTo-Json -Compress))
