//! Native public-client authentication. Tokens never cross the Tauri IPC boundary.
//!
//! Register `http://localhost` under Mobile and desktop applications in the
//! tenant-owned app registration. Microsoft ignores the localhost port for
//! matching, allowing an ephemeral, loopback-only callback listener.
//!
//! Protocol references:
//! https://learn.microsoft.com/entra/identity-platform/v2-oauth2-auth-code-flow
//! https://learn.microsoft.com/entra/identity-platform/reply-url
//! https://docs.rs/oauth2/5.0.0/oauth2/

use oauth2::basic::{BasicClient, BasicTokenResponse, BasicTokenType};
use oauth2::{
    AccessToken, AuthUrl, AuthorizationCode, ClientId, CsrfToken, EndpointNotSet, EndpointSet,
    PkceCodeChallenge, RedirectUrl, RefreshToken, Scope, TokenResponse, TokenUrl,
};
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime};
use subtle::ConstantTimeEq;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;
use url::Url;
use uuid::Uuid;

/// Fixed permissions: callers cannot supply arbitrary OAuth scopes.
pub const GRAPH_SCOPES: &[&str] = &[
    "User.Read",
    "Organization.Read.All",
    "LicenseAssignment.Read.All",
    "RoleManagement.Read.Directory",
    "Directory.Read.All",
    "DeviceManagementServiceConfig.Read.All",
    "DeviceManagementManagedDevices.Read.All",
    "Policy.Read.All",
    "NetworkAccess.Read.All",
    "DeviceManagementConfiguration.Read.All",
];

/// Write permissions, requested only when a lab plan is applied or removed.
/// The per-tenant bootstrap consents to these for the operator alone.
pub const GRAPH_WRITE_SCOPES: &[&str] = &[
    // Read only: the Perception readiness step reads playbook definitions.
    "Perception.Read.All",
    "User.ReadWrite.All",
    "Group.ReadWrite.All",
    "LicenseAssignment.ReadWrite.All",
    "RoleManagement.ReadWrite.Directory",
    "RoleAssignmentSchedule.ReadWrite.Directory",
    "Policy.ReadWrite.AuthenticationMethod",
    "Policy.ReadWrite.MobilityManagement",
    "UserAuthenticationMethod.ReadWrite.All",
    "User.DeleteRestore.All",
    "Device.ReadWrite.All",
    // Dehydrate deletes the lab desktop's Entra device. Microsoft Graph allows
    // that for a signed-in user only with this permission (Device.ReadWrite.All
    // covers it for apps, not users), and only for a device admin role.
    "Directory.AccessAsUser.All",
    "DeviceManagementManagedDevices.ReadWrite.All",
    "DeviceManagementConfiguration.ReadWrite.All",
    "DeviceManagementServiceConfig.ReadWrite.All",
    "RoleManagement.Read.Defender",
    "NetworkAccess.ReadWrite.All",
    "DeviceManagementScripts.ReadWrite.All",
    "ThreatHunting.Read.All",
    // Agent 365: is the lab's agent listed (agent365 verify).
    "CopilotPackages.Read.All",
    // Perception's agents (perception-agents, perception-ready): list their
    // agent identities, and grant the Recon Agent its Graph read permissions.
    "AgentIdentity.Read.All",
    "AppRoleAssignment.ReadWrite.All",
    // The lab's sample agent (engine/published.rs): Hydrate deletes the Teams
    // copies of the agents a lab had before, and Dehydrate all of the lab's,
    // once its agent is deleted. Its blueprints need no permission of their
    // own: Directory.AccessAsUser.All deletes them as the signed-in admin.
    "AppCatalog.ReadWrite.All",
    // Perception scenarios mail the signed-in admin one harmless test phish
    // to report in Outlook (engine/scenario_phish.rs); nothing else is sent.
    "Mail.Send",
    // Active Directory and Defender for Identity (engine/identity.rs):
    // activate the lab domain controller's sensor, read its health, and
    // delete its record on Dehydrate.
    "SecurityIdentitiesSensors.ReadWrite.All",
];

pub const AZURE_SCOPE: &str = "https://management.azure.com/user_impersonation";
/// Microsoft Foundry data plane (agents), resource app "Azure Machine Learning Services".
pub const FOUNDRY_SCOPE: &str = "https://ai.azure.com/user_impersonation";
/// Office 365 Exchange Online, delegated Exchange.Manage. Used only for reads
/// (the PowerShell sessions are limited to Get-* cmdlets).
pub const EXCHANGE_SCOPE: &str = "https://outlook.office365.com/Exchange.Manage";
/// The same permission, for the Security & Compliance endpoint.
pub const COMPLIANCE_SCOPE: &str = "https://ps.compliance.protection.outlook.com/Exchange.Manage";
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_CALLBACK_BYTES: usize = 16 * 1024;

type NativeClient =
    BasicClient<EndpointSet, EndpointNotSet, EndpointNotSet, EndpointNotSet, EndpointSet>;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthConfig {
    pub tenant: String,
    pub client_id: String,
}

impl AuthConfig {
    pub fn validate(&self) -> Result<Self, String> {
        let tenant = self.tenant.trim().to_ascii_lowercase();
        if matches!(tenant.as_str(), "common" | "organizations" | "consumers") {
            return Err(
                "Enter your specific tenant ID or verified tenant domain, not a shared authority."
                    .into(),
            );
        }
        let tenant = if let Ok(id) = Uuid::parse_str(&tenant) {
            if id.is_nil() {
                return Err("The tenant ID cannot be the all-zero GUID.".into());
            }
            id.hyphenated().to_string()
        } else if valid_tenant_domain(&tenant) {
            tenant
        } else {
            return Err(
                "Enter a tenant GUID or verified domain such as contoso.onmicrosoft.com.".into(),
            );
        };
        let client_id = Uuid::parse_str(self.client_id.trim()).map_err(|_| {
            "Enter the Application (client) ID GUID from your app registration.".to_string()
        })?;
        if client_id.is_nil() {
            return Err("The Application (client) ID cannot be the all-zero GUID.".into());
        }
        Ok(Self {
            tenant,
            client_id: client_id.hyphenated().to_string(),
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Resource {
    Graph,
    GraphWrite,
    Azure,
    Foundry,
    /// Exchange Online PowerShell, for one read: is the unified audit log on.
    Exchange,
    /// Security & Compliance PowerShell, for reads of the Purview DSPM policies.
    Compliance,
}

impl Resource {
    pub const ALL: [Resource; 6] = [Resource::Graph, Resource::GraphWrite, Resource::Azure, Resource::Foundry, Resource::Exchange, Resource::Compliance];
}

struct CachedToken {
    value: AccessToken,
    /// Wall-clock time: a monotonic clock stops while a Mac sleeps, which
    /// would keep an expired token "fresh" after the lid is opened again.
    usable_until: SystemTime,
}

/// Intentionally has no Debug or Serialize implementation. All credentials stay
/// in backend memory and disappear when the session is dropped on sign-out.
pub struct AuthSession {
    pub config: AuthConfig,
    graph: CachedToken,
    graph_write: Option<CachedToken>,
    azure: Option<CachedToken>,
    foundry: Option<CachedToken>,
    exchange: Option<CachedToken>,
    compliance: Option<CachedToken>,
    refresh_token: Option<RefreshToken>,
    http: reqwest::Client,
}

impl AuthSession {
    pub fn requested_tenant(&self) -> &str {
        &self.config.tenant
    }

    /// For the sign-in kept on this computer (Windows Credential Manager or
    /// the macOS Keychain): the window's, and `cli sign-in --remember`.
    pub fn export_refresh_token(&self) -> Option<String> {
        self.refresh_token.as_ref().map(|t| t.secret().to_owned())
    }

    /// Rebuild a session from the refresh token kept on this computer. When
    /// login.microsoftonline.com cannot be reached (a network that comes up a
    /// moment after the app, say) it tries again a few times, and then says
    /// so with [`UNREACHABLE`]: the sign-in is not the problem then.
    pub async fn resume(config: AuthConfig, refresh_token: String) -> Result<Self, String> {
        let config = config.validate()?;
        let http = token_http_client()?;
        let refresh = RefreshToken::new(refresh_token);
        let client = oauth_client(&config, None)?;
        let mut waits = RESUME_WAITS.iter();
        let response = loop {
            let mut exchange = client.exchange_refresh_token(&refresh);
            for scope in resource_scopes(Resource::Graph) {
                exchange = exchange.add_scope(Scope::new(scope));
            }
            match exchange.request_async(&http).await {
                Ok(response) => break response,
                Err(oauth2::RequestTokenError::Request(_)) => match waits.next() {
                    Some(wait) => tokio::time::sleep(*wait).await,
                    None => return Err(unreachable_message()),
                },
                Err(error) => return Err(resume_refused(&token_error_reason(&error))),
            }
        };
        Ok(AuthSession {
            config,
            graph: cached_token(&response)?,
            graph_write: None,
            azure: None,
            foundry: None,
            exchange: None,
            compliance: None,
            refresh_token: Some(response.refresh_token().cloned().unwrap_or(refresh)),
            http,
        })
    }

    /// Drops the cached access token for `resource`; the next call mints a new one.
    pub fn forget(&mut self, resource: Resource) {
        match resource {
            Resource::Graph => self.graph.usable_until = SystemTime::UNIX_EPOCH,
            Resource::GraphWrite => self.graph_write = None,
            Resource::Azure => self.azure = None,
            Resource::Foundry => self.foundry = None,
            Resource::Exchange => self.exchange = None,
            Resource::Compliance => self.compliance = None,
        }
    }

    /// A cached access token still good for a minute or more.
    pub fn cached(&self, resource: Resource) -> Option<String> {
        let cached = match resource {
            Resource::Graph => Some(&self.graph),
            Resource::GraphWrite => self.graph_write.as_ref(),
            Resource::Azure => self.azure.as_ref(),
            Resource::Foundry => self.foundry.as_ref(),
            Resource::Exchange => self.exchange.as_ref(),
            Resource::Compliance => self.compliance.as_ref(),
        };
        cached.filter(|token| SystemTime::now() < token.usable_until).map(|t| t.value.secret().to_owned())
    }

    /// What a refresh needs, so it can run without holding the session lock.
    pub fn refresher(&self) -> Result<Refresher, String> {
        let refresh_token = self.refresh_token.clone().ok_or_else(|| "This session cannot refresh access. Sign in again to continue.".to_string())?;
        Ok(Refresher { config: self.config.clone(), refresh_token, http: self.http.clone() })
    }

    /// Keeps a refreshed token; returns its value.
    pub fn store(&mut self, resource: Resource, refreshed: Refreshed) -> String {
        let value = refreshed.token.value.secret().to_owned();
        if let Some(refresh) = refreshed.refresh_token {
            self.refresh_token = Some(refresh);
        }
        let token = refreshed.token;
        match resource {
            Resource::Graph => self.graph = token,
            Resource::GraphWrite => self.graph_write = Some(token),
            Resource::Azure => self.azure = Some(token),
            Resource::Foundry => self.foundry = Some(token),
            Resource::Exchange => self.exchange = Some(token),
            Resource::Compliance => self.compliance = Some(token),
        }
        value
    }

    /// What a browser sign-in for `resource` needs, taken out of the session
    /// so it runs without holding the session lock (see `BrowserSignIn`).
    pub fn browser_sign_in(&self, resource: Resource) -> BrowserSignIn {
        let current = self.graph.value.secret();
        BrowserSignIn {
            config: self.config.clone(),
            resource,
            hint: token_claim(current, "upn").or_else(|| token_claim(current, "preferred_username")),
            oid: token_claim(current, "oid"),
        }
    }

    /// Tokens are for Rust provider use only; do not return this value from IPC.
    /// Silent only: a refused renewal says what to do. A browser sign-in is
    /// opened by the window before a run (`ensure_access` in commands/session.rs) and by
    /// the command line's sign-in, never here.
    pub async fn access_token(&mut self, resource: Resource) -> Result<String, String> {
        if let Some(value) = self.cached(resource) {
            return Ok(value);
        }
        match self.refresher()?.refresh(resource, "").await {
            Ok(refreshed) => Ok(self.store(resource, refreshed)),
            Err(e) => Err(user_message(&e, resource)),
        }
    }
}

/// One browser sign-in for one resource, for the same account as the
/// session. Run it without the session lock, then `AuthSession::store` it.
pub struct BrowserSignIn {
    config: AuthConfig,
    resource: Resource,
    hint: Option<String>,
    oid: Option<String>,
}

impl BrowserSignIn {
    /// Opens the browser and waits up to five minutes, or until `cancel`.
    pub async fn run(self, cancel: CancellationToken) -> Result<Refreshed, String> {
        let scopes = resource_scopes(self.resource);
        let session = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err("The browser sign-in was cancelled.".into()),
            result = tokio::time::timeout(SIGN_IN_TIMEOUT, sign_in_as(self.config, &scopes, self.hint.as_deref(), crate::browser::open)) => {
                result.map_err(|_| "The browser sign-in timed out after five minutes.".to_string())??
            }
        };
        // The same person must come back: never swap accounts mid-lab.
        if token_claim(session.graph.value.secret(), "oid") != self.oid {
            return Err("The browser signed in with a different account. Sign in with the account you started with.".into());
        }
        Ok(Refreshed { token: session.graph, refresh_token: session.refresh_token })
    }
}

/// What a refused renewal needs, read from Microsoft's own reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remedy {
    /// The sign-in ended or Microsoft asks for more (MFA, a new password,
    /// a Conditional Access sign-in frequency): only a browser sign-in helps.
    SignIn,
    /// Something other than Microsoft answered (a proxy or firewall page).
    Network,
    /// The lab app lacks a permission or consent: Set up this tenant again.
    Setup,
    /// A browser sign-in cannot help: the lab app was removed or disabled,
    /// the account is not in the tenant, or Conditional Access blocks it.
    Blocked,
}

/// Codes a browser sign-in cannot fix (Microsoft shows an error page and
/// never calls back): the app is gone or disabled (700016, 7000112), the
/// account or tenant is not there (50020, 90002), or Conditional Access
/// blocks the sign-in or wants a compliant or registered device (53003,
/// 53000, 50097).
const BLOCKED_CODES: &[&str] = &["AADSTS700016", "AADSTS7000112", "AADSTS50020", "AADSTS90002", "AADSTS53003", "AADSTS53000", "AADSTS50097"];

/// Starts the message of a renewal that only a new browser sign-in fixes.
pub const SIGN_IN_AGAIN: &str = "Microsoft asks you to sign in again";

/// A renewal Microsoft refused (sign in again, or set up the tenant again):
/// nothing was sent, and waiting for a role to propagate will not help.
pub fn renewal_refused(message: &str) -> bool {
    message.contains(SIGN_IN_AGAIN) || message.contains(REFUSED_MARK)
}

/// In every refused-renewal message that is not a sign-in.
const REFUSED_MARK: &str = "access was refused for this sign-in";

/// Codes after which only an interactive sign-in helps: extra verification
/// (50076, 50079, 50158, 50072, 50074, 50078), a session ended by policy,
/// inactivity or a password change (70043, 70044, 700082, 50173, 50132,
/// 50133, 50089, 50055) and a claims challenge.
const SIGN_IN_CODES: &[&str] = &[
    "interaction_required",
    "insufficient_claims",
    "AADSTS50076",
    "AADSTS50079",
    "AADSTS50158",
    "AADSTS50072",
    "AADSTS50074",
    "AADSTS50078",
    "AADSTS70043",
    "AADSTS70044",
    "AADSTS700082",
    "AADSTS50173",
    "AADSTS50132",
    "AADSTS50133",
    "AADSTS50089",
    "AADSTS50055",
];

pub fn remedy(reason: &str) -> Remedy {
    if BLOCKED_CODES.iter().any(|code| reason.contains(code)) {
        Remedy::Blocked
    } else if SIGN_IN_CODES.iter().any(|code| reason.contains(code)) {
        Remedy::SignIn
    } else if reason.contains("returned an HTML page") || reason.contains(" Token endpoint: ") || reason.contains("Could not reach login.microsoftonline.com") {
        Remedy::Network
    } else {
        Remedy::Setup
    }
}

/// Whether a browser sign-in can fix a refused renewal of `resource`. Graph
/// write access always tries one (a consent the refresh token predates is
/// fixed by it too); other resources only when Microsoft asks for it.
pub fn browser_can_fix(resource: Resource, reason: &str) -> bool {
    match remedy(reason) {
        Remedy::Network | Remedy::Blocked => false,
        Remedy::SignIn => true,
        Remedy::Setup => resource == Resource::GraphWrite,
    }
}

/// The name of what a token is for, as the person knows it.
pub fn resource_name(resource: Resource) -> &'static str {
    match resource {
        Resource::Graph => "Microsoft Graph",
        Resource::GraphWrite => "Microsoft Graph (write)",
        Resource::Azure => "Azure",
        Resource::Foundry => "Microsoft Foundry",
        Resource::Exchange | Resource::Compliance => "Exchange Online",
    }
}

/// A token refresh taken out of the session (see `AuthSession::refresher`).
pub struct Refresher {
    config: AuthConfig,
    refresh_token: RefreshToken,
    http: reqwest::Client,
}

/// A refreshed access token, and the refresh token Microsoft rotated to.
pub struct Refreshed {
    token: CachedToken,
    refresh_token: Option<RefreshToken>,
}

impl Refreshed {
    /// Microsoft sent a new refresh token with it (it usually does).
    pub fn rotates(&self) -> bool {
        self.refresh_token.is_some()
    }
}

/// Why a refresh failed: the network, or Microsoft refused (with its reason).
pub enum RefreshError {
    Network,
    Refused(String),
}

impl RefreshError {
    pub fn message(&self, resource: Resource) -> String {
        let reason = match self {
            RefreshError::Network => {
                return network_marked(sentences([
                    "Microsoft sign-in could not be reached to renew access (network, proxy or timeout).".to_owned(),
                    "Check the network connection (Wi-Fi, VPN or proxy), then run it again.".to_owned(),
                    crate::computer::proxy_hint().trim().to_owned(),
                ]));
            }
            RefreshError::Refused(reason) => reason,
        };
        let name = resource_name(resource);
        // Each sentence is a text of its own (the service's name is the only
        // value in the first), so the window can show every one in the
        // user's language, also inside a step's message. The sign-in's first
        // sentence holds SIGN_IN_AGAIN, the last two hold REFUSED_MARK.
        match remedy(reason) {
            Remedy::Network => network_marked(sentences([
                format!("A proxy or firewall answered instead of Microsoft's sign-in service while renewing {name} access."),
                reason.trim().to_owned(),
                "Check the network connection (Wi-Fi, VPN or proxy), then run it again.".to_owned(),
            ])),
            Remedy::SignIn => sentences([
                format!("Microsoft asks you to sign in again for {name} (extra verification, or the sign-in ended)."),
                reason.trim().to_owned(),
                "In the window, start the run again (Continue hydrating, Dehydrate or Save cost): the app opens the browser for it first.".to_owned(),
                "On the command line, run cli sign-in --lab <id> --remember again.".to_owned(),
            ]),
            Remedy::Blocked => sentences([
                format!("For {name}, access was refused for this sign-in, and a browser sign-in cannot fix it: the lab app was removed or disabled, the account is not in this tenant, or Conditional Access blocks the sign-in."),
                reason.trim().to_owned(),
                "If the lab app was removed, choose Set up this tenant again on Connect; if Conditional Access blocks it, ask the tenant's admin to allow the app for your account.".to_owned(),
            ]),
            Remedy::Setup => sentences([
                format!("For {name}, access was refused for this sign-in."),
                match resource {
                    Resource::Azure => "Choose Set up this tenant again on Connect, then Sign in again there.",
                    Resource::Graph => "Sign in again and check the app's delegated permissions, admin consent, and Conditional Access requirements.",
                    Resource::GraphWrite => "Choose Set up this tenant again on Connect so the lab app has its write permissions, then Sign in again there.",
                    Resource::Foundry => "Choose Set up this tenant again on Connect so the lab app can create Foundry agents, then Sign in again there.",
                    Resource::Exchange | Resource::Compliance => "Choose Set up this tenant again on Connect so the lab app can read the audit and Purview settings, then Sign in again there.",
                }
                .to_owned(),
                reason.trim().to_owned(),
            ]),
        }
    }
}

/// The sentences that say something, one space apart.
fn sentences<const N: usize>(parts: [String; N]) -> String {
    parts.into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ")
}

/// A message with the mark that ends the whole run for a lost network
/// ([`NETWORK_PREFIX`]): the mark is no part of what a person reads.
fn network_marked(message: String) -> String {
    format!("{NETWORK_PREFIX} {message}")
}

/// The renewal message as a person reads it: without the internal network
/// marker the run uses to stop the whole run.
pub fn user_message(e: &RefreshError, resource: Resource) -> String {
    let m = e.message(resource);
    match m.strip_prefix(NETWORK_PREFIX) {
        Some(rest) => rest.trim().to_owned(),
        None => m,
    }
}

/// Waits before each new try of a refresh that failed for a passing reason.
const REFRESH_WAITS: [u64; 3] = [2, 6, 12];

impl Refresher {
    /// Exchanges the refresh token; a network error, server_error or
    /// temporarily_unavailable is tried again (about 20 seconds in all).
    pub async fn refresh(&self, resource: Resource, lab_id: &str) -> Result<Refreshed, RefreshError> {
        let client = oauth_client(&self.config, None).map_err(RefreshError::Refused)?;
        let mut attempt = 0;
        loop {
            let mut exchange = client.exchange_refresh_token(&self.refresh_token);
            for scope in resource_scopes(resource) {
                exchange = exchange.add_scope(Scope::new(scope));
            }
            // Never format token endpoint errors: they may contain response bodies.
            let error = match exchange.request_async(&self.http).await {
                Ok(response) => {
                    let token = cached_token(&response).map_err(RefreshError::Refused)?;
                    return Ok(Refreshed { token, refresh_token: response.refresh_token().cloned() });
                }
                Err(error) => error,
            };
            let passing = match &error {
                oauth2::RequestTokenError::Request(_) => true,
                oauth2::RequestTokenError::ServerResponse(r) => serde_json::to_value(r)
                    .ok()
                    .and_then(|v| v.get("error").and_then(serde_json::Value::as_str).map(str::to_owned))
                    .is_some_and(|code| code == "temporarily_unavailable" || code == "server_error"),
                _ => false,
            };
            if passing && attempt < REFRESH_WAITS.len() {
                crate::activitylog::note(lab_id, "", &format!("Renewing access for {resource:?} failed for a passing reason; trying again in {} s.", REFRESH_WAITS[attempt]));
                tokio::time::sleep(Duration::from_secs(REFRESH_WAITS[attempt])).await;
                attempt += 1;
                continue;
            }
            return Err(match error {
                oauth2::RequestTokenError::Request(_) => RefreshError::Network,
                other => RefreshError::Refused(token_error_reason(&other)),
            });
        }
    }
}

/// Start a cancellable, five-minute browser sign-in. `open_browser` must open
/// the supplied URL in the system browser, not an embedded credential form.
/// It is only called with a generated Microsoft authorization URL.
pub async fn sign_in<F>(
    config: AuthConfig,
    cancel: CancellationToken,
    open_browser: F,
) -> Result<AuthSession, String>
where
    F: FnOnce(&str) -> Result<(), String>,
{
    let config = config.validate()?;
    if cancel.is_cancelled() {
        return Err("Sign-in was cancelled.".into());
    }
    let scopes = resource_scopes(Resource::Graph);
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err("Sign-in was cancelled.".into()),
        result = tokio::time::timeout(SIGN_IN_TIMEOUT, sign_in_inner(config, &scopes, open_browser)) => {
            result.map_err(|_| "Sign-in timed out after five minutes. Start sign-in again.".to_string())?
        }
    }
}

/// The setup's browser sign-in was not finished in time, worded for setting up.
pub const SETUP_SIGN_IN_TIMED_OUT: &str = "Sign-in timed out after five minutes. Start setup again.";

/// Microsoft Graph PowerShell's public client, which every tenant trusts for
/// admin sign-in. Tenant setup uses it once to create the lab app.
const GRAPH_POWERSHELL_CLIENT: &str = "14d82eec-204b-4c2f-b7e8-296a70dab67e";

/// Browser sign-in for tenant setup, through this app's own loopback flow
/// rather than PowerShell's (which needs a console window on Windows).
pub async fn admin_setup_token<F>(tenant: &str, open_browser: F) -> Result<String, String>
where
    F: FnOnce(&str) -> Result<(), String>,
{
    let config = AuthConfig { tenant: tenant.into(), client_id: GRAPH_POWERSHELL_CLIENT.into() }.validate()?;
    // User.Read: the tenant's name. Without it a tenant where this sign-in was
    // never consented before answers 403 to /me and /organization.
    let scopes: Vec<String> = ["User.Read", "Application.ReadWrite.All", "DelegatedPermissionGrant.ReadWrite.All"]
        .iter()
        .map(|s| format!("https://graph.microsoft.com/{s}"))
        .collect();
    let mut session = tokio::time::timeout(SIGN_IN_TIMEOUT, sign_in_inner(config, &scopes, open_browser))
        .await
        .map_err(|_| SETUP_SIGN_IN_TIMED_OUT.to_string())??;
    session.access_token(Resource::Graph).await
}

async fn sign_in_inner<F>(config: AuthConfig, scopes: &[String], open_browser: F) -> Result<AuthSession, String>
where
    F: FnOnce(&str) -> Result<(), String>,
{
    sign_in_as(config, scopes, None, open_browser).await
}

/// One claim from a token Microsoft issued to this app. Used only to compare
/// two of its own tokens (same user?), never to grant anything.
pub(crate) fn token_claim(token: &str, claim: &str) -> Option<String> {
    use base64::Engine;
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    value.get(claim)?.as_str().map(str::to_owned)
}

/// Graph permissions the app relies on that a token does not carry, from its
/// `scp` claim. Empty when they are all there or the token cannot be read
/// (Microsoft may stop making Graph tokens readable; this is only a hint).
pub(crate) fn missing_scopes(token: &str, wanted: &[&'static str]) -> Vec<&'static str> {
    let Some(granted) = token_claim(token, "scp") else { return vec![] };
    let granted: Vec<&str> = granted.split(' ').collect();
    wanted.iter().copied().filter(|w| !granted.iter().any(|g| g.eq_ignore_ascii_case(w))).collect()
}

/// Write permissions added in later versions. A tenant set up before lacks
/// them until Set up this tenant again; each says what it is for and which
/// page warns about it (dehydrate or scenarios).
pub const LATER_WRITE_SCOPES: &[(&str, &str, &str)] = &[
    ("Directory.AccessAsUser.All", "Dehydrate needs it to delete the lab desktop's Entra device (added in 1.0.8)", "dehydrate"),
    ("Mail.Send", "Perception scenarios need it to mail you the harmless test phish (added in 1.0.29)", "scenarios"),
    ("AppCatalog.ReadWrite.All", "Hydrate and Dehydrate need it to delete the Teams copies the lab's sample agent leaves behind (added in 1.0.31)", "dehydrate"),
    ("SecurityIdentitiesSensors.ReadWrite.All", "Active Directory and Defender for Identity need it to activate and check the domain controller's sensor, and Dehydrate to delete its record (added in 1.0.40)", "scenarios"),
];

async fn sign_in_as<F>(config: AuthConfig, scopes: &[String], login_hint: Option<&str>, open_browser: F) -> Result<AuthSession, String>
where
    F: FnOnce(&str) -> Result<(), String>,
{
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|_| {
            "Could not open the local sign-in callback. Check local firewall policy and try again."
                .to_string()
        })?;
    let port = listener
        .local_addr()
        .map_err(|_| "Could not read the callback address.".to_string())?
        .port();
    let redirect_uri = format!("http://localhost:{port}/");
    let client = oauth_client(&config, Some(&redirect_uri))?;
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let mut request = client
        .authorize_url(CsrfToken::new_random)
        .set_pkce_challenge(challenge)
        .add_scope(Scope::new("offline_access".into()))
        .add_extra_param("response_mode", "query")
        .add_extra_param("prompt", "select_account");
    if let Some(hint) = login_hint {
        request = request.add_extra_param("login_hint", hint.to_owned());
    }
    for scope in scopes {
        request = request.add_scope(Scope::new(scope.clone()));
    }
    let (authorization_url, state) = request.url();
    open_browser(authorization_url.as_str())
        .map_err(|_| "Could not open your default browser. Check your default browser settings and retry sign-in.".to_string())?;

    let code = wait_for_callback(&listener, port, state.secret()).await?;
    let http = token_http_client()?;
    let response = client.exchange_code(AuthorizationCode::new(code))
        .set_pkce_verifier(verifier)
        .request_async(&http)
        .await
        .map_err(|e| {
            let reason = token_error_reason(&e);
            sign_in_failure(remedy(&reason), &reason, crate::computer::proxy_hint())
        })?;
    Ok(AuthSession {
        config,
        graph: cached_token(&response)?,
        graph_write: None,
        azure: None,
        foundry: None,
        exchange: None,
        compliance: None,
        refresh_token: response.refresh_token().cloned(),
        http,
    })
}

/// Why a browser sign-in did not end in a session, and what to do. Each
/// sentence is a text of its own, with nothing where there is no reason or
/// no proxy hint, so the window can show every one in the user's language.
pub(crate) fn sign_in_failure(remedy: Remedy, reason: &str, proxy_hint: &str) -> String {
    let lead = "Microsoft did not finish the sign-in.".to_owned();
    let reason = reason.trim().to_owned();
    match remedy {
        Remedy::Network => sentences([lead, reason, "Check the network connection (Wi-Fi, VPN or proxy), then sign in again.".to_owned(), proxy_hint.trim().to_owned()]),
        Remedy::SignIn => sentences([lead, reason, "Sign in again and finish the verification it asks for.".to_owned()]),
        Remedy::Setup => sentences([lead, reason, "Choose Set up this tenant again on Connect, then sign in again.".to_owned()]),
        Remedy::Blocked => sentences([
            "Microsoft refused the sign-in.".to_owned(),
            reason,
            "The lab app was removed or disabled, the account is not in this tenant, or Conditional Access blocks it: choose Set up this tenant again on Connect, or ask the tenant's admin to allow the app for your account.".to_owned(),
        ]),
    }
}

/// The waits before trying a kept sign-in again when Microsoft's sign-in
/// service could not be reached.
const RESUME_WAITS: [Duration; 3] = [Duration::from_secs(2), Duration::from_secs(4), Duration::from_secs(8)];

/// How a kept sign-in that could not be used for want of a network begins.
pub const UNREACHABLE: &str = "Could not reach login.microsoftonline.com";

/// A kept sign-in that Microsoft no longer takes, with Microsoft's `reason`
/// after it (nothing, or a sentence after a space). Nobody is signed in
/// then, so the button to choose on Connect is Sign in with Microsoft.
fn resume_refused(reason: &str) -> String {
    format!("The stored sign-in could not be resumed. Sign in again: choose Sign in with Microsoft on Connect in the app window, or run cli sign-in --lab <id> --remember on the command line.{reason}")
}

fn unreachable_message() -> String {
    format!(
        "Could not reach login.microsoftonline.com in {} tries (network, proxy or timeout), so the sign-in kept on this computer was not used. It is still kept, for when the network is back.",
        RESUME_WAITS.len() + 1
    )
}

fn token_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .connect_timeout(Duration::from_secs(10))
        .timeout(REQUEST_TIMEOUT)
        .user_agent(concat!("E7LabHydrator/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| "Could not initialize the secure authentication client.".to_string())
}

fn cached_token(response: &BasicTokenResponse) -> Result<CachedToken, String> {
    if response.token_type() != &BasicTokenType::Bearer
        || response.access_token().secret().is_empty()
    {
        return Err("Microsoft returned an unsupported token response. Sign in again.".into());
    }
    // A missing expiry is not interpreted as an indefinitely valid credential.
    let lifetime = response.expires_in().unwrap_or(Duration::from_secs(300));
    let usable_lifetime = lifetime
        .min(Duration::from_secs(24 * 60 * 60))
        .saturating_sub(Duration::from_secs(60));
    Ok(CachedToken {
        value: response.access_token().clone(),
        usable_until: SystemTime::now() + usable_lifetime,
    })
}

/// The identity platform's own reason (e.g. "AADSTS65001: ... consent"),
/// without the trace/correlation IDs and timestamp. No tokens are in it.
/// Marks a token failure caused by the network, not by permissions.
pub const NETWORK_PREFIX: &str = "[network]";

fn token_error_reason<RE: std::error::Error, T: oauth2::ErrorResponse>(error: &oauth2::RequestTokenError<RE, T>) -> String {
    let response = match error {
        oauth2::RequestTokenError::ServerResponse(response) => response,
        oauth2::RequestTokenError::Request(_) => {
            return " Could not reach login.microsoftonline.com (network, proxy or timeout).".into();
        }
        oauth2::RequestTokenError::Parse(parse, body) => {
            // Each a whole text of its own, so it is shown in the window's language.
            return if body.trim_ascii_start().starts_with(b"<") {
                format!(" Microsoft's token endpoint returned an HTML page (field '{}').", parse.path())
            } else {
                format!(" Microsoft's token endpoint returned unexpected JSON (field '{}').", parse.path())
            };
        }
        oauth2::RequestTokenError::Other(message) => {
            let message: String = message.chars().take(160).collect();
            return format!(" Token endpoint: {message}.");
        }
    };
    let text = format!("{response}");
    let Some(start) = text.find("AADSTS") else {
        let code: String = text.split(':').next().unwrap_or("").chars().take(60).collect();
        return if code.trim().is_empty() { String::new() } else { format!(" Microsoft said: {}.", code.trim()) };
    };
    let detail = &text[start..];
    let end = ["Trace ID", "Correlation ID", "Timestamp"].iter().filter_map(|m| detail.find(m)).min().unwrap_or(detail.len());
    let detail: String = detail[..end].trim().trim_end_matches('.').chars().take(300).collect();
    format!(" Microsoft said: {detail}.")
}

fn resource_scopes(resource: Resource) -> Vec<String> {
    match resource {
        Resource::Graph => GRAPH_SCOPES
            .iter()
            .map(|scope| format!("https://graph.microsoft.com/{scope}"))
            .collect(),
        // `.default` asks for every Graph permission the lab app has been
        // granted for this user, so one permission a tenant lacks (or that
        // setup had to skip) does not refuse the whole token.
        Resource::GraphWrite => vec!["https://graph.microsoft.com/.default".to_owned()],
        Resource::Azure => vec![AZURE_SCOPE.to_owned()],
        Resource::Foundry => vec![FOUNDRY_SCOPE.to_owned()],
        Resource::Exchange => vec![EXCHANGE_SCOPE.to_owned()],
        Resource::Compliance => vec![COMPLIANCE_SCOPE.to_owned()],
    }
}

fn oauth_client(config: &AuthConfig, redirect: Option<&str>) -> Result<NativeClient, String> {
    let authority = format!(
        "https://login.microsoftonline.com/{}/oauth2/v2.0",
        config.tenant
    );
    let mut client = BasicClient::new(ClientId::new(config.client_id.clone()))
        .set_auth_uri(
            AuthUrl::new(format!("{authority}/authorize"))
                .map_err(|_| "Invalid tenant authority.".to_string())?,
        )
        .set_token_uri(
            TokenUrl::new(format!("{authority}/token"))
                .map_err(|_| "Invalid tenant authority.".to_string())?,
        );
    if let Some(redirect) = redirect {
        client = client.set_redirect_uri(
            RedirectUrl::new(redirect.to_owned())
                .map_err(|_| "Invalid local callback URI.".to_string())?,
        );
    }
    Ok(client)
}

fn valid_tenant_domain(value: &str) -> bool {
    value.len() <= 253
        && value.contains('.')
        && value.bytes().any(|c| c.is_ascii_alphabetic())
        && value.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}

enum Callback {
    Code(String),
    /// Microsoft's error code and description, without trace IDs.
    Denied(String),
    Invalid,
}

/// What a declined sign-in means and what to do, from the error Microsoft
/// sent back (error, error_description). No token or code is in it.
pub(crate) fn denied_reason(error: &str, description: &str) -> String {
    let start = description.find("AADSTS").unwrap_or(0);
    let detail = &description[start..];
    let end = ["Trace ID", "Correlation ID", "Timestamp"].iter().filter_map(|m| detail.find(m)).min().unwrap_or(detail.len());
    let detail: String = detail[..end].trim().trim_end_matches('.').chars().take(300).collect();
    let said = if detail.is_empty() { error.chars().take(60).collect::<String>() } else { detail.clone() };
    if ["AADSTS65001", "AADSTS65004", "AADSTS90094"].iter().any(|c| detail.contains(c)) || error == "consent_required" {
        return format!("This account has not approved the lab app (Microsoft said: {said}). Sign in with the admin account that set up this tenant, or choose Set up this tenant again with this account.");
    }
    format!("Microsoft did not let you in (Microsoft said: {said}). Check that you picked the lab tenant's admin account, not your everyday work account, and finish any extra verification Microsoft asks for. Then sign in again.")
}

/// Parse only the exact callback origin/path and a unique, matching state.
/// Invalid or unsolicited requests never consume this sign-in attempt.
fn parse_callback(request: &str, port: u16, expected_state: &str) -> Callback {
    let mut lines = request.split("\r\n");
    let Some(first) = lines.next() else {
        return Callback::Invalid;
    };
    let parts: Vec<_> = first.split_ascii_whitespace().collect();
    if parts.len() != 3 || parts[0] != "GET" || !matches!(parts[2], "HTTP/1.0" | "HTTP/1.1") {
        return Callback::Invalid;
    }
    if !parts[1].starts_with("/?") || parts[1].contains('#') {
        return Callback::Invalid;
    }
    let mut hosts = Vec::new();
    for header in lines.take_while(|line| !line.is_empty()) {
        let Some((name, value)) = header.split_once(':') else {
            return Callback::Invalid;
        };
        if name.eq_ignore_ascii_case("host") {
            hosts.push(value.trim());
        }
    }
    if hosts.len() != 1 || !hosts[0].eq_ignore_ascii_case(&format!("localhost:{port}")) {
        return Callback::Invalid;
    }
    let Ok(url) = Url::parse(&format!("http://localhost:{port}{}", parts[1])) else {
        return Callback::Invalid;
    };
    if url.path() != "/" {
        return Callback::Invalid;
    }
    let pairs: Vec<_> = url.query_pairs().collect();
    let states: Vec<_> = pairs.iter().filter(|(name, _)| name == "state").collect();
    if states.len() != 1 || !bool::from(states[0].1.as_bytes().ct_eq(expected_state.as_bytes())) {
        return Callback::Invalid;
    }
    let codes: Vec<_> = pairs.iter().filter(|(name, _)| name == "code").collect();
    let errors: Vec<_> = pairs.iter().filter(|(name, _)| name == "error").collect();
    if codes.len() == 1 && !codes[0].1.is_empty() && errors.is_empty() {
        Callback::Code(codes[0].1.to_string())
    } else if errors.len() == 1 && !errors[0].1.is_empty() && codes.is_empty() {
        let description = pairs.iter().find(|(name, _)| name == "error_description").map(|(_, v)| v.to_string()).unwrap_or_default();
        Callback::Denied(denied_reason(&errors[0].1, &description))
    } else {
        Callback::Invalid
    }
}

async fn wait_for_callback(
    listener: &TcpListener,
    port: u16,
    state: &str,
) -> Result<String, String> {
    loop {
        let (mut stream, peer) = listener.accept().await.map_err(|_| {
            "The local sign-in listener stopped unexpectedly. Please retry.".to_string()
        })?;
        if !peer.ip().is_loopback() {
            continue;
        }
        // Bound slow or malformed requests independently of the five-minute
        // overall deadline. No raw requests/authorization codes are logged.
        let request =
            match tokio::time::timeout(Duration::from_secs(2), read_headers(&mut stream)).await {
                Ok(Ok(request)) => request,
                _ => continue,
            };
        let outcome = parse_callback(&request, port, state);
        let (status, body) = match &outcome {
            Callback::Invalid => ("400 Bad Request", "This request is not a valid sign-in callback. Return to the app or finish sign-in in the original browser tab."),
            Callback::Denied(_) => ("200 OK", "Microsoft sign-in was not completed. Return to E7 Lab Hydrator: it shows why and what to do."),
            Callback::Code(_) => ("200 OK", "Sign-in response received. You can close this tab and return to E7 Lab Hydrator."),
        };
        let response = format!("HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nPragma: no-cache\r\nContent-Security-Policy: default-src 'none'; frame-ancestors 'none'\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{body}", body.len());
        let _ = tokio::time::timeout(
            Duration::from_secs(2),
            stream.write_all(response.as_bytes()),
        )
        .await;
        match outcome {
            Callback::Code(code) => return Ok(code),
            Callback::Denied(reason) => return Err(reason),
            Callback::Invalid => continue,
        }
    }
}

async fn read_headers(stream: &mut TcpStream) -> Result<String, ()> {
    let mut bytes = Vec::with_capacity(2048);
    let mut buffer = [0u8; 1024];
    loop {
        let read = stream.read(&mut buffer).await.map_err(|_| ())?;
        if read == 0 || bytes.len() + read > MAX_CALLBACK_BYTES {
            return Err(());
        }
        bytes.extend_from_slice(&buffer[..read]);
        if let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            return String::from_utf8(bytes[..end + 4].to_vec()).map_err(|_| ());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(tenant: &str) -> AuthConfig {
        AuthConfig {
            tenant: tenant.into(),
            client_id: "12345678-1234-4321-9876-123456789abc".into(),
        }
    }

    fn callback(target: &str) -> String {
        format!("GET {target} HTTP/1.1\r\nHost: localhost:4567\r\n\r\n")
    }

    #[test]
    fn a_refusal_says_sign_in_again_when_only_a_sign_in_fixes_it() {
        let mfa = " Microsoft said: AADSTS50076: Due to a configuration change made by your administrator, you must use multi-factor authentication to access 'https://management.core.windows.net/'.";
        assert_eq!(remedy(mfa), Remedy::SignIn);
        assert!(browser_can_fix(Resource::Azure, mfa));
        let message = RefreshError::Refused(mfa.into()).message(Resource::Azure);
        assert!(message.contains("sign in again for Azure"), "{message}");
        assert!(!message.contains("Set up this tenant again"), "{message}");

        let ended = " Microsoft said: AADSTS700082: The refresh token has expired due to inactivity.";
        assert_eq!(remedy(ended), Remedy::SignIn);
        assert!(browser_can_fix(Resource::Foundry, ended));

        let consent = " Microsoft said: AADSTS65001: The user or administrator has not consented to use the application.";
        assert_eq!(remedy(consent), Remedy::Setup);
        assert!(!browser_can_fix(Resource::Azure, consent));
        assert!(browser_can_fix(Resource::GraphWrite, consent));
        assert!(RefreshError::Refused(consent.into()).message(Resource::Azure).contains("Set up this tenant again"));

        let proxy = " Microsoft's token endpoint returned an HTML page (field 'access_token').";
        assert_eq!(remedy(proxy), Remedy::Network);
        assert!(!browser_can_fix(Resource::GraphWrite, proxy));
        let message = RefreshError::Refused(proxy.into()).message(Resource::GraphWrite);
        assert!(message.starts_with(NETWORK_PREFIX) && message.contains("proxy or firewall"), "{message}");
        assert!(user_message(&RefreshError::Refused(proxy.into()), Resource::GraphWrite).starts_with("A proxy or firewall"));
        assert!(user_message(&RefreshError::Network, Resource::Azure).starts_with("Microsoft sign-in could not be reached"));

        // What a browser sign-in cannot fix never opens one, not even for write access.
        for code in ["AADSTS700016", "AADSTS53003", "AADSTS50097"] {
            let blocked = format!(" Microsoft said: {code}: refused.");
            assert_eq!(remedy(&blocked), Remedy::Blocked);
            assert!(!browser_can_fix(Resource::GraphWrite, &blocked));
            assert!(renewal_refused(&RefreshError::Refused(blocked.clone()).message(Resource::Foundry)));
        }
        assert!(renewal_refused(&RefreshError::Refused(mfa.into()).message(Resource::Foundry)));
        assert!(renewal_refused(&RefreshError::Refused(consent.into()).message(Resource::Foundry)));
        assert!(!renewal_refused("Permission required: Foundry User role is still propagating."));
    }

    /// Every renewal and sign-in message is made of whole sentences, one
    /// space apart: the window has each as a text of its own, also where a
    /// step's message holds it after "Permission required:" and where
    /// there is no reason or no proxy hint (nothing is left dangling).
    #[test]
    fn renewal_and_sign_in_messages_are_whole_sentences_one_space_apart() {
        let mfa = " Microsoft said: AADSTS50076: Due to a configuration change made by your administrator, you must use multi-factor authentication to access 'https://management.core.windows.net/'.";
        let message = RefreshError::Refused(mfa.into()).message(Resource::Azure);
        assert_eq!(
            message,
            "Microsoft asks you to sign in again for Azure (extra verification, or the sign-in ended). Microsoft said: AADSTS50076: Due to a configuration change made by your administrator, you must use multi-factor authentication to access 'https://management.core.windows.net/'. In the window, start the run again (Continue hydrating, Dehydrate or Save cost): the app opens the browser for it first. On the command line, run cli sign-in --lab <id> --remember again."
        );
        // The words the run looks for to open a browser sign-in are still in it.
        assert!(message.starts_with(&format!("{SIGN_IN_AGAIN} for Azure")), "{message}");
        // With no reason from Microsoft, nothing is left where it would stand.
        assert_eq!(
            RefreshError::Refused(" interaction_required".into()).message(Resource::Graph).matches("  ").count(),
            0
        );
        let proxy = " Microsoft's token endpoint returned an HTML page (field 'access_token').";
        assert_eq!(
            user_message(&RefreshError::Refused(proxy.into()), Resource::Azure),
            "A proxy or firewall answered instead of Microsoft's sign-in service while renewing Azure access. Microsoft's token endpoint returned an HTML page (field 'access_token'). Check the network connection (Wi-Fi, VPN or proxy), then run it again."
        );
        let unreachable = user_message(&RefreshError::Network, Resource::Azure);
        assert!(unreachable.starts_with("Microsoft sign-in could not be reached to renew access (network, proxy or timeout). Check the network connection (Wi-Fi, VPN or proxy), then run it again."), "{unreachable}");
        assert!(RefreshError::Network.message(Resource::Azure).starts_with(&format!("{NETWORK_PREFIX} Microsoft sign-in could not be reached")));

        // A browser sign-in that did not end in a session.
        let unreached = " Could not reach login.microsoftonline.com (network, proxy or timeout).";
        assert_eq!(
            sign_in_failure(Remedy::Network, unreached, ""),
            "Microsoft did not finish the sign-in. Could not reach login.microsoftonline.com (network, proxy or timeout). Check the network connection (Wi-Fi, VPN or proxy), then sign in again."
        );
        assert_eq!(
            sign_in_failure(Remedy::Network, unreached, " This computer gets its proxy from a script."),
            "Microsoft did not finish the sign-in. Could not reach login.microsoftonline.com (network, proxy or timeout). Check the network connection (Wi-Fi, VPN or proxy), then sign in again. This computer gets its proxy from a script."
        );
        assert_eq!(sign_in_failure(Remedy::Setup, "", ""), "Microsoft did not finish the sign-in. Choose Set up this tenant again on Connect, then sign in again.");
        assert_eq!(sign_in_failure(Remedy::SignIn, mfa, "").matches("Sign in again and finish the verification it asks for.").count(), 1);
        assert!(sign_in_failure(Remedy::Blocked, " Microsoft said: AADSTS700016: Application was not found.", "").starts_with("Microsoft refused the sign-in. Microsoft said: AADSTS700016: Application was not found. The lab app was removed or disabled"));
    }

    #[test]
    fn authority_accepts_tenant_ids_and_verified_domain_shape() {
        assert_eq!(
            config(" Contoso.onmicrosoft.com ")
                .validate()
                .unwrap()
                .tenant,
            "contoso.onmicrosoft.com"
        );
        assert!(config("87654321-4321-4321-9876-123456789abc")
            .validate()
            .is_ok());
    }

    #[test]
    fn authority_rejects_shared_authorities_and_url_injection() {
        for tenant in [
            "common",
            "organizations",
            "consumers",
            "contoso.com/../../common",
            "contoso.com?x=1",
            "contoso.com%2fcommon",
            "https://contoso.com",
            "contoso.com@evil.test",
            "contoso..com",
            "-contoso.com",
            "127.0.0.1",
            "localhost",
            "00000000-0000-0000-0000-000000000000",
        ] {
            assert!(config(tenant).validate().is_err(), "accepted {tenant}");
        }
    }

    #[test]
    fn authority_rejects_invalid_client_id() {
        let mut input = config("contoso.com");
        input.client_id = "client-secret-is-not-an-id".into();
        assert!(input.validate().is_err());
    }

    #[test]
    fn callback_accepts_unique_matching_state_and_decodes_code() {
        let response = parse_callback(
            &callback("/?code=hello%2Bworld&state=expected"),
            4567,
            "expected",
        );
        assert!(matches!(response, Callback::Code(code) if code == "hello+world"));
    }

    #[test]
    fn callback_rejects_state_mismatch_and_duplicate_fields() {
        for target in [
            "/?code=c&state=wrong",
            "/?code=c",
            "/?code=c&state=expected&state=expected",
            "/?code=a&code=b&state=expected",
            "/?code=c&error=denied&state=expected",
            "/?code=&state=expected",
        ] {
            assert!(matches!(
                parse_callback(&callback(target), 4567, "expected"),
                Callback::Invalid
            ));
        }
    }

    #[test]
    fn callback_rejects_wrong_path_method_and_host() {
        for request in [
            callback("/favicon.ico"),
            callback("/callback?code=c&state=expected"),
            callback("http://evil.test/?code=c&state=expected"),
            callback("/?code=c&state=expected").replace("GET ", "POST "),
            callback("/?code=c&state=expected").replace("localhost:4567", "evil.test:4567"),
            callback("/?code=c&state=expected").replace(
                "Host: localhost:4567",
                "Host: localhost:4567\r\nHost: evil.test",
            ),
        ] {
            assert!(matches!(
                parse_callback(&request, 4567, "expected"),
                Callback::Invalid
            ));
        }
    }

    #[test]
    fn a_declined_sign_in_says_why_without_trace_ids() {
        let reason = denied_reason("access_denied", "AADSTS65004: User declined to consent to access the app. Trace ID: 1 Correlation ID: 2 Timestamp: 3");
        assert!(reason.starts_with("This account has not approved the lab app") && reason.contains("AADSTS65004: User declined") && !reason.contains("Trace ID"), "{reason}");
        let other = denied_reason("invalid_request", "AADSTS50011: The redirect URI does not match. Trace ID: x");
        assert!(other.starts_with("Microsoft did not let you in (Microsoft said: AADSTS50011") && !other.contains("Trace"), "{other}");
        assert!(denied_reason("access_denied", "").contains("Microsoft said: access_denied"));
    }

    #[test]
    fn error_callback_also_requires_matching_state() {
        assert!(matches!(
            parse_callback(
                &callback("/?error=access_denied&state=expected"),
                4567,
                "expected"
            ),
            Callback::Denied(_)
        ));
        assert!(matches!(
            parse_callback(
                &callback("/?error=access_denied&state=wrong"),
                4567,
                "expected"
            ),
            Callback::Invalid
        ));
    }

    #[tokio::test]
    async fn already_cancelled_sign_in_never_opens_browser() {
        let cancellation = CancellationToken::new();
        cancellation.cancel();
        let result = sign_in(config("contoso.com"), cancellation, |_| {
            panic!("must not open a browser")
        })
        .await;
        assert!(matches!(result, Err(message) if message.contains("cancelled")));
    }

    #[tokio::test]
    async fn invalid_loopback_request_does_not_consume_the_valid_callback() {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let waiting =
            tokio::spawn(async move { wait_for_callback(&listener, port, "expected-state").await });
        let mut invalid = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap();
        invalid
            .write_all(
                format!(
                    "GET /?code=untrusted&state=wrong HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n"
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let mut response = String::new();
        invalid.read_to_string(&mut response).await.unwrap();
        assert!(response.starts_with("HTTP/1.1 400"));
        assert!(!waiting.is_finished());

        let mut valid = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap();
        valid.write_all(format!("GET /?code=trusted&state=expected-state HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n").as_bytes()).await.unwrap();
        let result = tokio::time::timeout(Duration::from_secs(3), waiting)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result.unwrap(), "trusted");
    }

    #[test]
    fn token_error_reason_keeps_the_aadsts_message_without_ids() {
        let response: oauth2::basic::BasicErrorResponse = serde_json::from_value(serde_json::json!({
            "error": "invalid_grant",
            "error_description": "AADSTS65001: The user or administrator has not consented to use the application with ID 'x'. Trace ID: t Correlation ID: c Timestamp: 2026"
        })).unwrap();
        let error: oauth2::RequestTokenError<oauth2::reqwest::Error, _> = oauth2::RequestTokenError::ServerResponse(response);
        let reason = token_error_reason(&error);
        assert!(reason.starts_with(" Microsoft said: AADSTS65001"), "{reason}");
        assert!(!reason.contains("Trace ID"));
        assert!(resource_scopes(Resource::GraphWrite) == vec!["https://graph.microsoft.com/.default".to_owned()]);
    }

    #[test]
    fn a_kept_sign_in_microsoft_refuses_names_the_button_connect_shows() {
        // Connect has no session then: its button is Sign in with Microsoft
        // ("Sign in" alone is only the title of that panel).
        let message = resume_refused(" Microsoft said: AADSTS700082: The refresh token has expired due to inactivity.");
        assert!(message.starts_with("The stored sign-in could not be resumed. Sign in again: choose Sign in with Microsoft on Connect in the app window, or run cli sign-in --lab <id> --remember on the command line. Microsoft said: AADSTS700082"), "{message}");
        assert!(resume_refused("").ends_with("on the command line."));
    }

    #[test]
    fn a_kept_sign_in_without_a_network_says_so_and_stays_kept() {
        let message = unreachable_message();
        assert!(message.starts_with(UNREACHABLE), "{message}");
        assert!(message.contains("in 4 tries") && message.contains("still kept"), "{message}");
        assert!(!message.contains("run sign-in again"));
    }

    #[test]
    fn token_error_reason_explains_non_server_failures_without_bodies() {
        type E = oauth2::RequestTokenError<oauth2::reqwest::Error, oauth2::basic::BasicErrorResponse>;
        let other: E = oauth2::RequestTokenError::Other("unexpected response Content-Type: \"text/html\"".into());
        assert!(token_error_reason(&other).contains("Content-Type"));
        let body = b"<html>blocked access_token=secret</html>".to_vec();
        let parse_error = serde_path_to_error::deserialize::<_, oauth2::basic::BasicTokenResponse>(
            &mut serde_json::Deserializer::from_slice(b"{\"access_token\":1}"),
        )
        .unwrap_err();
        let parse: E = oauth2::RequestTokenError::Parse(parse_error, body);
        let reason = token_error_reason(&parse);
        assert!(reason.contains("HTML page"), "{reason}");
        assert!(!reason.contains("secret"));
        let bare: oauth2::basic::BasicErrorResponse = serde_json::from_value(serde_json::json!({"error": "invalid_grant"})).unwrap();
        let bare: E = oauth2::RequestTokenError::ServerResponse(bare);
        assert_eq!(token_error_reason(&bare), " Microsoft said: invalid_grant.");
    }

    #[test]
    fn resource_scope_sets_do_not_mix_audiences_or_allow_writes() {
        assert!(resource_scopes(Resource::Graph)
            .iter()
            .all(|scope| scope.starts_with("https://graph.microsoft.com/")
                && !scope.contains("Write")));
        assert_eq!(
            resource_scopes(Resource::Azure),
            vec![AZURE_SCOPE.to_owned()]
        );
    }

    #[test]
    fn a_token_without_a_later_permission_is_noticed_and_an_unreadable_one_is_not() {
        use base64::Engine;
        let token = |claims: serde_json::Value| format!("h.{}.s", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string()));
        let wanted: Vec<&'static str> = LATER_WRITE_SCOPES.iter().map(|(s, _, _)| *s).collect();
        let later = ["AppCatalog.ReadWrite.All", "SecurityIdentitiesSensors.ReadWrite.All"];
        assert_eq!(missing_scopes(&token(serde_json::json!({ "scp": "User.ReadWrite.All Device.ReadWrite.All" })), &wanted), [&["Directory.AccessAsUser.All", "Mail.Send"][..], &later].concat());
        assert_eq!(missing_scopes(&token(serde_json::json!({ "scp": "User.ReadWrite.All Directory.AccessAsUser.All" })), &wanted), [&["Mail.Send"][..], &later].concat());
        assert_eq!(missing_scopes(&token(serde_json::json!({ "scp": "User.ReadWrite.All Directory.AccessAsUser.All Mail.Send" })), &wanted), later);
        assert!(missing_scopes(&token(serde_json::json!({ "scp": "User.ReadWrite.All Directory.AccessAsUser.All Mail.Send AppCatalog.ReadWrite.All SecurityIdentitiesSensors.ReadWrite.All" })), &wanted).is_empty());
        assert!(later.contains(&crate::engine::published::TEAMS_DELETE_SCOPE));
        assert!(LATER_WRITE_SCOPES.iter().all(|(_, _, page)| ["dehydrate", "scenarios"].contains(page)));
        assert!(missing_scopes("opaque-token", &wanted).is_empty());
        assert!(LATER_WRITE_SCOPES.iter().all(|(s, _, _)| GRAPH_WRITE_SCOPES.contains(s)), "setup asks for every later permission");
    }

    #[test]
    fn setup_guide_lists_every_permission_the_app_requests() {
        let guide = include_str!("../../docs/setup.md");
        for scope in GRAPH_SCOPES.iter().chain(GRAPH_WRITE_SCOPES) {
            assert!(guide.contains(scope), "docs/setup.md does not list {scope}");
        }
        assert!(guide.contains("Exchange Online: Exchange.Manage"), "docs/setup.md does not list Exchange.Manage");
        let bootstrap = include_str!("../templates/bootstrap.ps1");
        assert!(bootstrap.contains("'Exchange.Manage'") && EXCHANGE_SCOPE.ends_with("/Exchange.Manage") && COMPLIANCE_SCOPE.ends_with("/Exchange.Manage"), "setup consents the scope the app asks for");
    }
}

#[cfg(test)]
mod claim_tests {
    use super::token_claim;
    use base64::Engine;

    #[test]
    fn reads_a_claim_to_compare_accounts() {
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(br#"{"oid":"u1","upn":"admin@contoso.com"}"#);
        let token = format!("h.{payload}.s");
        assert_eq!(token_claim(&token, "oid").as_deref(), Some("u1"));
        assert_eq!(token_claim(&token, "upn").as_deref(), Some("admin@contoso.com"));
        assert!(token_claim("not-a-token", "oid").is_none());
    }
}
