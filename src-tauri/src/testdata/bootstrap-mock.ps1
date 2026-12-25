param([string]$Script, [string]$Mode = 'create')
$global:Calls = [System.Collections.Generic.List[string]]::new()
function global:Invoke-RestMethod {
    param([string]$Method, [string]$Uri, $Headers, $Body, [string]$ContentType, [switch]$UseBasicParsing)
    if ($Headers.Authorization -ne 'Bearer ' + $global:FakeToken) { throw 'bad auth header' }
    $global:Calls.Add("$Method $Uri")
    $u = $Uri.Replace('https://graph.microsoft.com/', '')
    $scopes = @(@{ value = 'user_impersonation'; id = 'u1' }, @{ value = 'Exchange.Manage'; id = 'x1' }, @{ value = 'User.Read'; id = 'g1' }, @{ value = 'Application.ReadWrite.All'; id = 'g2' }, @{ value = 'offline_access'; id = 'g3' })
    if ($Method -eq 'GET' -and $u -like 'v1.0/me*') { throw 'the signed-in user comes from the token, not from /me' }
    if ($Method -eq 'GET' -and $u -like 'v1.0/servicePrincipals*') {
        if ($u -like "*appId eq 'new-app'*" -and -not $global:SpMade) { return [pscustomobject]@{ value = @() } }
        $id = ($u -split "'")[1]
        return [pscustomobject]@{ value = @([pscustomobject]@{ id = "sp-$id"; appId = $id; oauth2PermissionScopes = $scopes }) }
    }
    if ($Method -eq 'POST' -and $u -eq 'v1.0/servicePrincipals') { $global:SpMade = $true; return [pscustomobject]@{ id = 'sp-new' } }
    # Before 'applications?*': in -like, ? matches the / of these addresses too.
    if ($Method -eq 'GET' -and $u -like 'v1.0/applications/*/owners*') {
        $owners = if ($global:Mode -eq 'removemine') { @('me-1') } elseif ($global:Mode -eq 'coowned') { @('me-1', 'someone') } else { @('someone') }
        return [pscustomobject]@{ value = @($owners | ForEach-Object { [pscustomobject]@{ id = $_ } }) }
    }
    if ($Method -eq 'GET' -and $u -like 'v1.0/applications/*/federatedIdentityCredentials*') { return [pscustomobject]@{ value = @() } }
    if ($Method -eq 'GET' -and $u -like 'v1.0/applications?*') {
        if ($global:Mode -eq 'error') { $e = [System.Exception]::new('Response status code does not indicate success: 403 (Forbidden).'); $r = [System.Management.Automation.ErrorRecord]::new($e, 'x', 'NotSpecified', $null); $r.ErrorDetails = [System.Management.Automation.ErrorDetails]::new('{"error":{"code":"Authorization_RequestDenied","message":"Insufficient privileges to complete the operation."}}'); throw $r }
        # An app registration the user entered by hand: no tag, so never changed.
        # Remove tenant setup: a tagged registration someone else owns, or one you alone own.
        if ($global:Mode -like 'remove*' -and $u -like "*appId eq 'old-app'*") { return [pscustomobject]@{ value = @([pscustomobject]@{ id = 'obj-old'; appId = 'old-app'; displayName = 'Microsoft ME7 Lab Hydrator'; tags = @('me7-lab-hydrator') }) } }
        # Set up again: the lab's own registration gained a second owner.
        if ($global:Mode -eq 'coowned' -and $u -like "*appId eq 'lab-app'*") { return [pscustomobject]@{ value = @([pscustomobject]@{ id = 'obj-lab'; appId = 'lab-app'; displayName = 'Microsoft ME7 Lab Hydrator'; tags = @('me7-lab-hydrator') }) } }
        if ($global:Mode -eq 'byhand' -and $u -like "*appId eq 'my-app'*") { return [pscustomobject]@{ value = @([pscustomobject]@{ id = 'obj-mine'; appId = 'my-app'; displayName = 'My own app'; tags = @(); passwordCredentials = @(@{ keyId = 's' }) }) } }
        return [pscustomobject]@{ value = @() }
    }
    if ($Method -eq 'DELETE' -and $global:Mode -eq 'removemine') { return $null }
    if ($Method -eq 'POST' -and $u -eq 'v1.0/applications') { $b = [Text.Encoding]::UTF8.GetString($Body) | ConvertFrom-Json; if ($b.displayName -ne 'Microsoft ME7 Lab Hydrator') { throw 'body' }; return [pscustomobject]@{ id = 'obj-1'; appId = 'new-app' } }
    if ($Method -eq 'GET' -and $u -like 'v1.0/oauth2PermissionGrants*' -and $global:Mode -eq 'remove') { return [pscustomobject]@{ value = @([pscustomobject]@{ id = 'gr1' }) } }
    if ($Method -eq 'GET' -and $u -like 'v1.0/oauth2PermissionGrants*') { return [pscustomobject]@{ value = @() } }
    if ($Method -eq 'DELETE' -and $u -like 'v1.0/oauth2PermissionGrants/*' -and $global:Mode -eq 'remove') { return $null }
    if ($Method -eq 'POST' -and $u -eq 'v1.0/oauth2PermissionGrants') {
        $b = [Text.Encoding]::UTF8.GetString($Body) | ConvertFrom-Json
        if ($b.principalId -ne 'me-1' -or $b.consentType -ne 'Principal') { throw 'grant for the wrong principal' }
        return [pscustomobject]@{ id = 'grant' }
    }
    if ($Method -eq 'GET' -and $u -like 'v1.0/organization*' -and $global:Mode -eq 'noorg') { throw 'Response status code does not indicate success: 403 (Forbidden).' }
    if ($Method -eq 'GET' -and $u -like 'v1.0/organization*') { return [pscustomobject]@{ value = @([pscustomobject]@{ id = 'tid-from-org'; displayName = 'Contoso Lab' }) } }
    throw "unexpected $Method $u"
}
function global:Start-Sleep { }
function global:Get-Module { if ($args -contains 'Microsoft.Graph.Authentication') { throw 'module must not be looked up' } }
$global:Mode = $Mode
$payload = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes('{"tid":"aaaaaaaa-1111-2222-3333-444444444444","oid":"me-1","upn":"admin@lab.example","aud":"https://graph.microsoft.com"}')).TrimEnd('=').Replace('+','-').Replace('/','_')
$global:FakeToken = "eyJhbGciOiJub25lIn0.$payload.sig"
$env:ME7LAB_GRAPH_TOKEN = $global:FakeToken
if ($Mode -like 'remove*') { & $Script -TenantId lab.example -RemoveAppId 'old-app' } elseif ($Mode -eq 'coowned') { & $Script -TenantId lab.example -GraphScopes 'User.Read' -KnownAppId 'lab-app' } elseif ($Mode -eq 'byhand') { & $Script -TenantId lab.example -GraphScopes 'User.Read' -KnownAppId 'my-app' } else { & $Script -TenantId lab.example -GraphScopes 'User.Read Application.ReadWrite.All NotARealScope' }
"CALLS: $($global:Calls.Count)"; $global:Calls | ForEach-Object { "CALL $_" }; "ENV LEFT: [$env:ME7LAB_GRAPH_TOKEN]"
