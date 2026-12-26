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

use crate::signin_wait::Purpose;
use oauth2::basic::{BasicClient, BasicTokenResponse, BasicTokenType};
use oauth2::{
    AccessToken, AuthUrl, AuthorizationCode, ClientId, CsrfToken, EndpointNotSet, EndpointSet,
    PkceCodeChallenge, RedirectUrl, RefreshToken, Scope, TokenResponse, TokenUrl,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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
/// Microsoft Defender EASM data plane (discovery groups and assets of the
/// lab's EASM workspace), resource app "EASM API". `.default` asks for what
/// tenant setup granted.
pub const EASM_SCOPE: &str = "https://easm.defender.microsoft.com/.default";
/// Perception's MCP server (it starts pen tests), resource app "Security
/// Copilot API": the scope its sign-in metadata names.
pub const PERCEPTION_SCOPE: &str = "https://api.securitycopilot.microsoft.com/Perception.Operate.All";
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

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Resource {
    Graph,
    GraphWrite,
    Azure,
    Foundry,
    /// Microsoft Defender EASM's data plane.
    Easm,
    /// Perception's MCP server.
    Perception,
    /// Exchange Online PowerShell, for one read: is the unified audit log on.
    Exchange,
    /// Security & Compliance PowerShell, for reads of the Purview DSPM policies.
    Compliance,
}

impl Resource {
    pub const ALL: [Resource; 8] = [Resource::Graph, Resource::GraphWrite, Resource::Azure, Resource::Foundry, Resource::Easm, Resource::Perception, Resource::Exchange, Resource::Compliance];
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
    /// The last access token of each resource, kept after it ran out: whose
    /// sign-in this is, is read from the Graph one.
    tokens: HashMap<Resource, CachedToken>,
    refresh_token: Option<RefreshToken>,
    http: reqwest::Client,
    /// What Microsoft asked a resource's next token to carry.
    challenges: HashMap<Resource, Challenge>,
}

/// A claims challenge: Microsoft refused a token that did not carry these.
#[derive(Clone)]
struct Challenge {
    claims: String,
    /// A token renewed with them was refused too: only a browser sign-in helps.
    browser: bool,
}

/// Why a browser sign-in opens for a [`Challenge`]. It begins with a space
/// and names Microsoft's code, as a refused renewal's reason does.
pub const MORE_VERIFICATION: &str = " Microsoft asks for more verification for this, such as multifactor authentication (insufficient_claims).";

impl AuthSession {
    /// The session a sign-in's Graph token and refresh token start.
    fn new(config: AuthConfig, http: reqwest::Client, graph: Refreshed) -> Self {
        AuthSession { config, tokens: HashMap::from([(Resource::Graph, graph.token)]), refresh_token: graph.refresh_token, http, challenges: HashMap::new() }
    }

    pub fn requested_tenant(&self) -> &str {
        &self.config.tenant
    }

    /// For the sign-in kept on this computer (Windows Credential Manager or
    /// the macOS Keychain): the window's, and `cli sign-in --remember`.
    pub fn export_refresh_token(&self) -> Option<String> {
        self.refresh_token.as_ref().map(|t| t.secret().to_owned())
    }

    /// Rebuilds a session from the refresh token kept on this computer: one
    /// renewal, with its new tries. When Microsoft's sign-in service cannot
    /// be reached or cannot answer now, the message begins with
    /// [`UNREACHABLE`]: the kept sign-in is not the problem then.
    pub async fn resume(config: AuthConfig, refresh_token: String) -> Result<Self, String> {
        let config = config.validate()?;
        let http = token_http_client()?;
        let kept = Refresher { config: config.clone(), refresh_token: RefreshToken::new(refresh_token), http: http.clone(), challenges: HashMap::new() };
        let graph = kept.refresh(Resource::Graph, "", REFRESH_WAITS).await.map_err(|why| resume_failure(&why))?;
        let refresh_token = graph.refresh_token.or(Some(kept.refresh_token));
        Ok(Self::new(config, http, Refreshed { token: graph.token, refresh_token }))
    }

    /// Drops the cached access token for `resource`; the next call mints a new one.
    pub fn forget(&mut self, resource: Resource) {
        if let Some(token) = self.tokens.get_mut(&resource) {
            token.usable_until = SystemTime::UNIX_EPOCH;
        }
    }

    /// Drops `resource`'s cached token when it is the one Microsoft refused: a
    /// fresh one another call got meanwhile stays.
    pub fn forget_refused(&mut self, resource: Resource, refused: &str) {
        if self.cached(resource).as_deref() == Some(refused) {
            self.forget(resource);
        }
    }

    /// A cached access token still good for a minute or more.
    pub fn cached(&self, resource: Resource) -> Option<String> {
        self.tokens.get(&resource).filter(|token| SystemTime::now() < token.usable_until).map(|token| token.value.secret().to_owned())
    }

    /// What a refresh needs, so it can run without holding the session lock.
    pub fn refresher(&self) -> Result<Refresher, String> {
        let refresh_token = self.refresh_token.clone().ok_or_else(|| "This session cannot refresh access. Sign in again to continue.".to_string())?;
        Ok(Refresher { config: self.config.clone(), refresh_token, http: self.http.clone(), challenges: self.challenges.clone() })
    }

    /// Microsoft refused `resource`'s token for lack of `claims`: the next
    /// one asks for them, silently, or in the browser when `browser`.
    pub fn challenge(&mut self, resource: Resource, claims: &str, browser: bool) {
        self.challenges.insert(resource, Challenge { claims: claims.to_owned(), browser });
    }

    /// Whether only a browser sign-in answers what Microsoft asked for.
    pub fn needs_browser(&self, resource: Resource) -> bool {
        self.challenges.get(&resource).is_some_and(|c| c.browser)
    }

    /// A browser sign-in answered the challenge.
    pub fn challenge_met(&mut self, resource: Resource) {
        self.challenges.remove(&resource);
    }

    /// Keeps a refreshed token; returns its value.
    pub fn store(&mut self, resource: Resource, refreshed: Refreshed) -> String {
        let value = refreshed.token.value.secret().to_owned();
        if let Some(refresh) = refreshed.refresh_token {
            self.refresh_token = Some(refresh);
        }
        self.tokens.insert(resource, refreshed.token);
        value
    }

    /// What a browser sign-in for `resource` needs, taken out of the session
    /// so it runs without holding the session lock (see `BrowserSignIn`).
    pub fn browser_sign_in(&self, resource: Resource) -> BrowserSignIn {
        let claim = |name: &str| self.tokens.get(&Resource::Graph).and_then(|graph| token_claim(graph.value.secret(), name));
        BrowserSignIn { config: self.config.clone(), resource, hint: claim("upn").or_else(|| claim("preferred_username")), oid: claim("oid"), claims: self.challenges.get(&resource).map(|c| c.claims.clone()) }
    }

    /// Tokens are for Rust provider use only; do not return this value from IPC.
    /// Silent only: a refused renewal says what to do. A browser sign-in is
    /// opened by the window before a run (`ensure_access` in commands/session.rs) and by
    /// the command line's sign-in, never here.
    pub async fn access_token(&mut self, resource: Resource) -> Result<String, String> {
        if let Some(value) = self.cached(resource) {
            return Ok(value);
        }
        match self.refresher()?.refresh(resource, "", REFRESH_WAITS).await {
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
    /// What Microsoft asked the token to carry (a claims challenge).
    claims: Option<String>,
}

impl BrowserSignIn {
    /// Opens the browser and waits up to five minutes, or until `cancel`.
    pub async fn run(self, cancel: CancellationToken) -> Result<Refreshed, String> {
        let scopes = resource_scopes(self.resource);
        let signed_in = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err("The browser sign-in was cancelled.".into()),
            result = tokio::time::timeout(SIGN_IN_TIMEOUT, sign_in_as(self.config, &scopes, (self.hint.as_deref(), self.claims.as_deref()), (Purpose::Access(resource_name(self.resource)), cancel.clone()), crate::browser::open_sign_in)) => {
                result.map_err(|_| "The browser sign-in timed out after five minutes.".to_string())??
            }
        };
        // The same person must come back: never swap accounts mid-lab.
        if token_claim(signed_in.token.value.secret(), "oid") != self.oid {
            return Err("The browser signed in with a different account. Sign in with the account you started with.".into());
        }
        Ok(signed_in)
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
/// account or tenant is not there (50020, 90002), the account is disabled or
/// not assigned to the app (50057, 50105), or Conditional Access blocks the
/// sign-in or wants a compliant, domain-joined or registered device or an
/// approved app (53003, 53000, 53001, 50097, 53002).
const BLOCKED_CODES: &[&str] = &["AADSTS700016", "AADSTS7000112", "AADSTS50020", "AADSTS50057", "AADSTS50105", "AADSTS90002", "AADSTS53003", "AADSTS53000", "AADSTS53001", "AADSTS53002", "AADSTS50097"];

/// Starts the message of a renewal that only a new browser sign-in fixes.
pub const SIGN_IN_AGAIN: &str = "Microsoft asks you to sign in again";

/// A renewal Microsoft refused (sign in again, or set up the tenant again):
/// nothing was sent, and waiting for a role to propagate will not help.
pub fn renewal_refused(message: &str) -> bool {
    message.contains(SIGN_IN_AGAIN) || message.contains(REFUSED_MARK) || is_app_missing(message)
}

/// Whether a message says that no sign-in gets this app into Microsoft Graph
/// (see [`Remedy::Blocked`]).
pub fn graph_blocked(message: &str) -> bool {
    [r"For Microsoft Graph, ", r"For Microsoft Graph (write), "].iter().any(|lead| message.contains(&format!(r"{lead}{REFUSED_MARK}, and a browser sign-in cannot fix it")))
}

/// In every refused-renewal message that is not a sign-in.
const REFUSED_MARK: &str = "access was refused for this sign-in";

/// Codes after which only an interactive sign-in helps: extra verification
/// (50076, 50079, 50158, 50072, 50074, 50078), a session ended by policy,
/// inactivity or a password change (70008, 70043, 70044, 700082, 50173, 50132,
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
    "AADSTS70008",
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
    if BLOCKED_CODES.iter().any(|code| has_code(reason, code)) {
        Remedy::Blocked
    } else if SIGN_IN_CODES.iter().any(|code| has_code(reason, code)) {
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
        Resource::Easm => "Microsoft Defender EASM",
        Resource::Perception => "Microsoft Perception",
        Resource::Exchange | Resource::Compliance => "Exchange Online",
    }
}

/// A token refresh taken out of the session (see `AuthSession::refresher`).
pub struct Refresher {
    config: AuthConfig,
    refresh_token: RefreshToken,
    http: reqwest::Client,
    challenges: HashMap<Resource, Challenge>,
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

#[cfg(test)]
impl CachedToken {
    fn for_a_test(value: &str) -> Self {
        CachedToken { value: AccessToken::new(value.into()), usable_until: SystemTime::now() + Duration::from_secs(3600) }
    }
}

#[cfg(test)]
impl Refreshed {
    pub(crate) fn for_a_test(value: &str) -> Self {
        Refreshed { token: CachedToken::for_a_test(value), refresh_token: None }
    }
}

#[cfg(test)]
impl AuthSession {
    /// A sign-in that holds a Graph token and can renew the others.
    pub(crate) fn for_a_test(graph: &str) -> Self {
        let config = AuthConfig { tenant: "contoso.onmicrosoft.com".into(), client_id: "11111111-2222-3333-4444-555555555555".into() };
        let graph = Refreshed { token: CachedToken::for_a_test(graph), refresh_token: Some(RefreshToken::new("refresh".into())) };
        AuthSession::new(config, reqwest::Client::new(), graph)
    }
}

/// Why a refresh failed: the network, Microsoft's service, or a refusal
/// (with Microsoft's reason).
#[derive(Clone)]
pub enum RefreshError {
    Network,
    /// Microsoft answered, after every new try, that it cannot renew now.
    Unavailable(String),
    Refused(String),
    /// Microsoft no longer knows the lab's app registration (AADSTS700016).
    AppMissing(AuthConfig),
}

impl RefreshError {
    /// The sign-in ended, or Microsoft asks for more: only signing in helps.
    pub fn asks_to_sign_in(&self) -> bool {
        matches!(self, RefreshError::Refused(reason) if remedy(reason) == Remedy::SignIn)
    }

    pub fn message(&self, resource: Resource) -> String {
        let reason = match self {
            RefreshError::Network => {
                return network_marked(sentences([
                    "Microsoft sign-in could not be reached to renew access (network, proxy or timeout).".to_owned(),
                    "Check the network connection (Wi-Fi, VPN or proxy), then run it again.".to_owned(),
                    crate::computer::proxy_hint().trim().to_owned(),
                ]));
            }
            RefreshError::Unavailable(reason) => {
                return network_marked(sentences([
                    "Microsoft's sign-in service could not renew access just now.".to_owned(),
                    reason.trim().to_owned(),
                    "Wait a few minutes, then run it again.".to_owned(),
                ]));
            }
            // The same words as before a sign-in: one state, one way on.
            RefreshError::AppMissing(config) => return app_missing_message(config),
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
                match resource {
                    // Sign in again there asks for Microsoft Graph only.
                    Resource::Azure => "In the window, choose Refresh beside the subscription list on Connect and sign in, then try again.",
                    _ => "In the window, sign in again on Connect, then try again.",
                }
                .to_owned(),
                "On the command line, run cli sign-in --lab <id> --remember again.".to_owned(),
            ]),
            Remedy::Blocked => sentences([
                format!("For {name}, access was refused for this sign-in, and a browser sign-in cannot fix it: the lab app was removed or disabled, the account is disabled or not in this tenant, or Conditional Access blocks the sign-in."),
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
                    Resource::Easm => "Choose Set up this tenant again on Connect so the lab app can run Defender EASM discovery, then Sign in again there.",
                    Resource::Perception => "Choose Set up this tenant again on Connect so the lab app can start Perception's pen tests, then Sign in again there.",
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

/// Waits (seconds) before each new try of a renewal that failed for a
/// passing reason while a person waits for it, about 20 seconds in all.
pub const REFRESH_WAITS: &[u64] = &[2, 6, 12];

impl Refresher {
    /// Exchanges the refresh token. No answer, one that is not Microsoft's
    /// (a proxy's page), server_error and temporarily_unavailable are tried
    /// again after each of `waits`.
    pub async fn refresh(&self, resource: Resource, lab_id: &str, waits: &[u64]) -> Result<Refreshed, RefreshError> {
        let client = oauth_client(&self.config, None).map_err(RefreshError::Refused)?;
        let mut waits = waits.iter();
        loop {
            let mut exchange = client.exchange_refresh_token(&self.refresh_token);
            for scope in resource_scopes(resource) {
                exchange = exchange.add_scope(Scope::new(scope));
            }
            if let Some(challenge) = self.challenges.get(&resource) {
                exchange = exchange.add_extra_param("claims", challenge.claims.clone());
            }
            // Never format token endpoint errors: they may contain response bodies.
            let error = match exchange.request_async(&self.http).await {
                Ok(response) => return refreshed(&response).map_err(RefreshError::Refused),
                Err(error) => error,
            };
            let passing = match &error {
                oauth2::RequestTokenError::Request(_) | oauth2::RequestTokenError::Parse(..) | oauth2::RequestTokenError::Other(_) => true,
                oauth2::RequestTokenError::ServerResponse(r) => serde_json::to_value(r)
                    .ok()
                    .and_then(|v| v.get("error").and_then(serde_json::Value::as_str).map(str::to_owned))
                    .is_some_and(|code| code == "temporarily_unavailable" || code == "server_error"),
            };
            if let Some(wait) = waits.next().filter(|_| passing) {
                crate::activitylog::note(lab_id, "", &format!("Renewing access for {resource:?} failed for a passing reason; trying again in {wait} s."));
                tokio::time::sleep(Duration::from_secs(*wait)).await;
                continue;
            }
            return Err(match error {
                oauth2::RequestTokenError::Request(_) => RefreshError::Network,
                other => {
                    let reason = token_error_reason(&other);
                    if passing && matches!(other, oauth2::RequestTokenError::ServerResponse(_)) {
                        RefreshError::Unavailable(reason)
                    } else if says_app_not_found(&reason) && !made_recently(&self.config.client_id) {
                        RefreshError::AppMissing(self.config.clone())
                    } else {
                        RefreshError::Refused(reason)
                    }
                }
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
    let http = token_http_client()?;
    let scopes = resource_scopes(Resource::Graph);
    let graph = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err("Sign-in was cancelled.".into()),
        result = tokio::time::timeout(SIGN_IN_TIMEOUT, sign_in_as(config.clone(), &scopes, (None, None), (Purpose::Connect, cancel.clone()), open_browser)) => {
            result.map_err(|_| "Sign-in timed out after five minutes. Start sign-in again.".to_string())??
        }
    };
    Ok(AuthSession::new(config, http, graph))
}

/// The setup's browser sign-in was not finished in time, worded for setting up.
pub const SETUP_SIGN_IN_TIMED_OUT: &str = "Sign-in timed out after five minutes. Start setup again.";

/// Microsoft Graph PowerShell's public client, which every tenant trusts for
/// admin sign-in. Tenant setup uses it once to create the lab app.
const GRAPH_POWERSHELL_CLIENT: &str = "14d82eec-204b-4c2f-b7e8-296a70dab67e";

/// Browser sign-in for tenant setup, through this app's own loopback flow
/// rather than PowerShell's (which needs a console window on Windows).
pub async fn admin_setup_token<F>(tenant: &str, cancel: CancellationToken, open_browser: F) -> Result<String, String>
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
    let signed_in = tokio::time::timeout(SIGN_IN_TIMEOUT, sign_in_as(config, &scopes, (None, None), (Purpose::Setup, cancel), open_browser))
        .await
        .map_err(|_| SETUP_SIGN_IN_TIMED_OUT.to_string())??;
    Ok(signed_in.token.value.secret().to_owned())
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
/// page warns about it (src/components/MissingPermissions.tsx).
pub const LATER_WRITE_SCOPES: &[(&str, &str, &str)] = &[
    ("Directory.AccessAsUser.All", "Dehydrate needs it to delete the lab desktop's Entra device (added in 1.0.8)", "dehydrate"),
    ("Mail.Send", "Perception scenarios need it to mail you the harmless test phish (added in 1.0.29)", "signals"),
    ("AppCatalog.ReadWrite.All", "Hydrate and Dehydrate need it to delete the Teams copies the lab's sample agent leaves behind (added in 1.0.31)", "dehydrate"),
    ("SecurityIdentitiesSensors.ReadWrite.All", "Active Directory and Defender for Identity need it to activate and check the domain controller's sensor, and Dehydrate to delete its record (added in 1.0.40)", "identity"),
];

/// One browser sign-in for `scopes`: the access token, and the refresh token
/// that comes with it. `ask` is the account to offer and the claims Microsoft
/// asked for, where there are any. `wait` is what it is for and the token its caller
/// waits with, for the message the window shows meanwhile.
async fn sign_in_as<F>(config: AuthConfig, scopes: &[String], (login_hint, claims): (Option<&str>, Option<&str>), wait: (Purpose, CancellationToken), open_browser: F) -> Result<Refreshed, String>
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
    if let Some(claims) = claims {
        request = request.add_extra_param("claims", claims.to_owned());
    }
    for scope in scopes {
        request = request.add_scope(Scope::new(scope.clone()));
    }
    let (authorization_url, state) = request.url();
    let waiting = crate::signin_wait::begin(authorization_url.as_str(), SIGN_IN_TIMEOUT, wait.0, wait.1, open_browser)
        .map_err(|_| "Could not open your default browser. Check your default browser settings and retry sign-in.".to_string())?;
    let code = wait_for_callback(&listener, port, state.secret()).await;
    waiting.answered();
    let code = code?;
    let http = token_http_client()?;
    let mut exchange = client.exchange_code(AuthorizationCode::new(code)).set_pkce_verifier(verifier);
    if let Some(claims) = claims {
        exchange = exchange.add_extra_param("claims", claims.to_owned());
    }
    let response = exchange
        .request_async(&http)
        .await
        .map_err(|e| {
            let reason = token_error_reason(&e);
            // Not for a registration setup has just made: the sign-in
            // service may only not know it yet.
            if says_app_not_found(&reason) && !made_recently(&config.client_id) {
                return app_missing_message(&config);
            }
            sign_in_failure(remedy(&reason), &reason, crate::computer::proxy_hint())
        })?;
    refreshed(&response)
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
            "The lab app was removed or disabled, the account is disabled or not in this tenant, or Conditional Access blocks it: choose Set up this tenant again on Connect, or ask the tenant's admin to allow the app for your account.".to_owned(),
        ]),
    }
}

/// How the message of a kept sign-in begins that could not be used because
/// Microsoft's sign-in service did not answer.
pub const UNREACHABLE: &str = "Could not reach login.microsoftonline.com";

/// Why a kept sign-in did not start a session, and what to do.
fn resume_failure(why: &RefreshError) -> String {
    let kept = |reason: &str| {
        sentences([
            // Begins with UNREACHABLE, spelled out: each sentence is a text of its own.
            "Could not reach login.microsoftonline.com (network, proxy or timeout, or Microsoft's service is not available), so the sign-in kept on this computer was not used.".to_owned(),
            reason.trim().to_owned(),
            "It is still kept, for when the connection works again.".to_owned(),
        ])
    };
    match why {
        RefreshError::Network => kept(""),
        RefreshError::Unavailable(reason) => kept(reason),
        RefreshError::Refused(reason) if remedy(reason) == Remedy::Network => kept(reason),
        RefreshError::AppMissing(config) => app_missing_message(config),
        // Nobody is signed in then, so the button to choose on Connect is
        // Sign in with Microsoft.
        RefreshError::Refused(reason) => format!("The stored sign-in could not be resumed. Sign in again: choose Sign in with Microsoft on Connect in the app window, or run cli sign-in --lab <id> --remember on the command line.{reason}"),
    }
}

fn token_http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .connect_timeout(Duration::from_secs(10))
        .timeout(REQUEST_TIMEOUT)
        .user_agent(concat!("ME7LabHydrator/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| "Could not initialize the secure authentication client.".to_string())
}

fn refreshed(response: &BasicTokenResponse) -> Result<Refreshed, String> {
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
    Ok(Refreshed {
        token: CachedToken { value: response.access_token().clone(), usable_until: SystemTime::now() + usable_lifetime },
        refresh_token: response.refresh_token().cloned(),
    })
}

/// Marks a token failure caused by the network, not by permissions.
pub const NETWORK_PREFIX: &str = "[network]";

/// The identity platform's own reason (e.g. "AADSTS65001: ... consent"),
/// without the trace/correlation IDs and timestamp. No tokens are in it.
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
        Resource::Easm => vec![EASM_SCOPE.to_owned()],
        Resource::Perception => vec![PERCEPTION_SCOPE.to_owned()],
        Resource::Exchange => vec![EXCHANGE_SCOPE.to_owned()],
        Resource::Compliance => vec![COMPLIANCE_SCOPE.to_owned()],
    }
}

/// The tenant's own sign-in address; `config` is validated, so the tenant
/// is a GUID or a domain name and nothing else.
fn authority(config: &AuthConfig) -> String {
    format!("https://login.microsoftonline.com/{}/oauth2/v2.0", config.tenant)
}

fn oauth_client(config: &AuthConfig, redirect: Option<&str>) -> Result<NativeClient, String> {
    let authority = authority(config);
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

/// What Microsoft's sign-in service says about the lab's app registration,
/// asked before a browser opens. A browser sign-in with a registration that
/// is gone ends on Microsoft's own error page and never comes back to the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppRegistration {
    /// Microsoft knows the client ID (it answered about something else).
    Present,
    /// AADSTS700016 for this client ID: not in the tenant.
    Missing,
    /// AADSTS7000112 for this client ID: there, but turned off.
    Disabled,
    /// No answer that says either: the sign-in goes on as it always did.
    Unknown,
}

/// Raw strings: codes to find in Microsoft's answer, not texts to show.
const APP_NOT_FOUND_CODE: &str = r"AADSTS700016";
const APP_DISABLED_CODE: &str = r"AADSTS7000112";

/// Whether `text` holds `code` as a whole code: a longer number that only
/// begins with the same digits is another error.
fn has_code(text: &str, code: &str) -> bool {
    text.match_indices(code).any(|(at, found)| !text[at + found.len()..].starts_with(|c: char| c.is_ascii_digit()))
}

/// Microsoft's reason for a refused token request says the app is not in the tenant.
fn says_app_not_found(reason: &str) -> bool {
    has_code(reason, APP_NOT_FOUND_CODE)
}

/// Reads the device-code endpoint's answer to the probe. A device code
/// means Microsoft knows the app. Missing and Disabled only when the error
/// description holds the literal code and the answer is about the client ID
/// that was asked about (it names it, or carries the same code as a number);
/// any other AADSTS answer means Microsoft got as far as knowing the app;
/// everything else (a proxy's page, an empty answer, JSON of another shape)
/// says nothing.
pub(crate) fn classify_app_probe(body: &str, client_id: &str) -> AppRegistration {
    let Ok(answer) = serde_json::from_str::<serde_json::Value>(body) else { return AppRegistration::Unknown };
    if client_id.is_empty() {
        return AppRegistration::Unknown;
    }
    if answer.get("device_code").and_then(serde_json::Value::as_str).is_some_and(|code| !code.is_empty()) {
        return AppRegistration::Present;
    }
    let Some(description) = answer.get("error_description").and_then(serde_json::Value::as_str) else { return AppRegistration::Unknown };
    let names_it = description.to_ascii_lowercase().contains(&client_id.to_ascii_lowercase());
    let numbered = |number: u64| answer.get("error_codes").and_then(serde_json::Value::as_array).is_some_and(|codes| codes.iter().any(|code| code.as_u64() == Some(number)));
    if has_code(description, APP_NOT_FOUND_CODE) {
        if names_it || numbered(700_016) { AppRegistration::Missing } else { AppRegistration::Unknown }
    } else if has_code(description, APP_DISABLED_CODE) {
        if names_it || numbered(7_000_112) { AppRegistration::Disabled } else { AppRegistration::Unknown }
    } else if description.contains(r"AADSTS") {
        AppRegistration::Present
    } else {
        AppRegistration::Unknown
    }
}

const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// One question to the tenant's device-code endpoint: the start of a sign-in
/// nobody finishes (the client ID and the scope openid, no secret, nothing
/// of the user's). Microsoft looks the client ID up to answer it: a device
/// code when it is there, which is thrown away and runs out by itself, and
/// "not found" when it is not. The token endpoint cannot be asked instead:
/// it refuses a made-up code the same way for a registration that is gone.
/// Nothing is signed in and nothing in the tenant changes.
async fn probe_app(config: &AuthConfig) -> AppRegistration {
    let Ok(client) = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .connect_timeout(PROBE_TIMEOUT)
        .timeout(PROBE_TIMEOUT)
        .user_agent(concat!("ME7LabHydrator/", env!("CARGO_PKG_VERSION")))
        .build()
    else {
        return AppRegistration::Unknown;
    };
    let body = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("client_id", &config.client_id)
        .append_pair("scope", "openid")
        .finish();
    let sent = client.post(format!("{}/devicecode", authority(config))).header("Content-Type", "application/x-www-form-urlencoded").body(body).send();
    let Ok(Ok(response)) = tokio::time::timeout(PROBE_TIMEOUT, sent).await else { return AppRegistration::Unknown };
    match tokio::time::timeout(PROBE_TIMEOUT, response.text()).await {
        Ok(Ok(text)) => classify_app_probe(&text, &config.client_id),
        _ => AppRegistration::Unknown,
    }
}

/// How long after tenant setup made a registration Microsoft's sign-in
/// service may still not know it.
const NEW_REGISTRATION_SECS: u64 = 120;
/// The waits before asking again about a registration setup just made.
const NEW_REGISTRATION_WAITS: [Duration; 3] = [Duration::from_secs(3), Duration::from_secs(4), Duration::from_secs(5)];

/// Whether the lab's app registration is still in the tenant, asked before a
/// browser sign-in opens. About 5 seconds at most; without a clear answer it
/// is Unknown and the sign-in goes on. A registration tenant setup made on
/// this computer in the last two minutes is never reported Missing: the
/// sign-in service may not know it yet, so it is asked a few more times and
/// is Unknown if it still says so.
pub async fn app_registration_state(config: &AuthConfig) -> AppRegistration {
    let Ok(config) = config.validate() else { return AppRegistration::Unknown };
    let first = probe_app(&config).await;
    if first != AppRegistration::Missing || !made_recently(&config.client_id) {
        return first;
    }
    for wait in NEW_REGISTRATION_WAITS {
        tokio::time::sleep(wait).await;
        match probe_app(&config).await {
            AppRegistration::Missing => {}
            other => return other,
        }
    }
    AppRegistration::Unknown
}

fn new_registration_file() -> std::path::PathBuf {
    crate::profiles::data_dir().join("new-registration.txt")
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Tenant setup on this computer made a new registration just now. Kept in
/// a file, so the command line's next command knows it too. Best effort.
pub fn note_registration_made(client_id: &str) {
    let file = new_registration_file();
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(file, format!("{client_id} {}", unix_now()));
}

fn made_recently(client_id: &str) -> bool {
    std::fs::read_to_string(new_registration_file()).is_ok_and(|record| recent_registration(&record, client_id, unix_now()))
}

/// Whether `record` ("<client id> <unix seconds>") says this registration
/// was made within the last two minutes before `now`.
pub(crate) fn recent_registration(record: &str, client_id: &str, now: u64) -> bool {
    let mut parts = record.split_whitespace();
    let (Some(id), Some(made)) = (parts.next(), parts.next().and_then(|at| at.parse::<u64>().ok())) else { return false };
    id.eq_ignore_ascii_case(client_id) && made <= now && now - made <= NEW_REGISTRATION_SECS
}

/// How the message for a missing app registration begins, and what follows
/// the client ID in it. Raw strings: words to find, not texts to show.
const APP_MISSING_LEAD: &str = r"The sign-in app this computer uses for the lab (client ID ";
const APP_MISSING_MARK: &str = r") is no longer in tenant ";

/// The lab's app registration is not in the tenant any more: what happened
/// and the one way on, the same wherever it is found (before a sign-in, at
/// the start with the kept sign-in, in a renewal). Each sentence is a text
/// of its own.
pub fn app_missing_message(config: &AuthConfig) -> String {
    sentences([
        format!("The sign-in app this computer uses for the lab (client ID {}) is no longer in tenant {}.", config.client_id, config.tenant),
        "It was probably removed with Remove tenant setup on another computer, or in the Entra admin center.".to_owned(),
        "Your lab and what it built are not affected.".to_owned(),
        "On Connect, choose Find the lab's sign-in app and sign in as a Global Administrator: the app finds the current one, or makes one, and then signs you in.".to_owned(),
    ])
}

/// Whether a message says the lab's app registration is missing (see
/// [`app_missing_message`]), alone or inside a longer message.
pub fn is_app_missing(message: &str) -> bool {
    message.find(APP_MISSING_LEAD).is_some_and(|at| message[at..].contains(APP_MISSING_MARK))
}

/// The lab's app registration is there but turned off. Setting the tenant
/// up again would not turn it on, and a second registration would leave
/// this one behind, so the way on is to enable it.
pub fn app_disabled_message(config: &AuthConfig) -> String {
    sentences([
        format!("The sign-in app this computer uses for the lab (client ID {}) is disabled in tenant {}.", config.client_id, config.tenant),
        "Enable it again in the Entra admin center (Enterprise applications > Microsoft ME7 Lab Hydrator, or E7 Lab Hydrator if an earlier version set up the tenant > Properties > Enabled for users to sign-in), then sign in again.".to_owned(),
        "Setting up the tenant again does not enable it, and the lab does not need a new one.".to_owned(),
    ])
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
            Callback::Invalid => ("400 Bad Request", "This request is not a valid sign-in callback. Return to the app or finish sign-in in the original browser window."),
            Callback::Denied(_) => ("200 OK", "Microsoft sign-in was not completed. Return to Microsoft ME7 Lab Hydrator: it shows why and what to do."),
            Callback::Code(_) => ("200 OK", "Sign-in response received. You can close this window and return to Microsoft ME7 Lab Hydrator."),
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
        for code in BLOCKED_CODES {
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
            "Microsoft asks you to sign in again for Azure (extra verification, or the sign-in ended). Microsoft said: AADSTS50076: Due to a configuration change made by your administrator, you must use multi-factor authentication to access 'https://management.core.windows.net/'. In the window, choose Refresh beside the subscription list on Connect and sign in, then try again. On the command line, run cli sign-in --lab <id> --remember again."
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

    const PROBE_APP: &str = "12345678-1234-4321-9876-123456789abc";
    const PROBE_TENANT: &str = "87654321-4321-4321-9876-123456789abc";

    fn probe_answer(error: &str, description: &str) -> String {
        serde_json::json!({ "error": error, "error_description": description, "error_codes": [0] }).to_string()
    }

    /// Only Microsoft's own "not found" for the client ID that was asked
    /// about is Missing. Anything the app cannot read as that leaves the
    /// sign-in as it always was (Present or Unknown), never a false Missing.
    #[test]
    fn the_probe_says_missing_only_for_the_literal_code_and_the_asked_client_id() {
        let not_found = format!("AADSTS700016: Application with identifier '{PROBE_APP}' was not found in the directory '{PROBE_TENANT}'. This can happen if the application has not been installed by the administrator of the tenant. Trace ID: t Correlation ID: c Timestamp: 2026-12-22");
        assert_eq!(classify_app_probe(&probe_answer("unauthorized_client", &not_found), PROBE_APP), AppRegistration::Missing);
        // The client ID is compared whatever its case.
        assert_eq!(classify_app_probe(&probe_answer("unauthorized_client", &not_found.replace(PROBE_APP, &PROBE_APP.to_uppercase())), PROBE_APP), AppRegistration::Missing);
        // The code about another application, or without one: not this one's answer.
        let other = not_found.replace(PROBE_APP, "99999999-1234-4321-9876-123456789abc");
        assert_eq!(classify_app_probe(&probe_answer("unauthorized_client", &other), PROBE_APP), AppRegistration::Unknown);
        assert_eq!(classify_app_probe(&probe_answer("unauthorized_client", "AADSTS700016: Application was not found."), PROBE_APP), AppRegistration::Unknown);
        // Without the name, the same code as a number says it is about what was asked.
        let numbered = serde_json::json!({ "error": "unauthorized_client", "error_description": "AADSTS700016: Application was not found.", "error_codes": [700016] }).to_string();
        assert_eq!(classify_app_probe(&numbered, PROBE_APP), AppRegistration::Missing);
        // A device code: Microsoft knows the app.
        let started = serde_json::json!({ "user_code": "ABCD1234", "device_code": "made-up", "verification_uri": "https://microsoft.com/devicelogin", "expires_in": 900, "interval": 5, "message": "To sign in, use a web browser." }).to_string();
        assert_eq!(classify_app_probe(&started, PROBE_APP), AppRegistration::Present);
        assert_eq!(classify_app_probe(&serde_json::json!({ "device_code": "" }).to_string(), PROBE_APP), AppRegistration::Unknown);
        // A longer code that begins with the same digits is another error.
        let longer = format!("AADSTS7000160: Something else about '{PROBE_APP}'.");
        assert_eq!(classify_app_probe(&probe_answer("invalid_request", &longer), PROBE_APP), AppRegistration::Present);
        // The app is there, and Microsoft refused the request for another reason.
        for known in [
            "AADSTS9002313: Invalid request. Request is malformed or invalid.",
            "AADSTS70011: The provided value for the input parameter 'scope' is not valid.",
            "AADSTS90002: Tenant 'x' not found.",
        ] {
            assert_eq!(classify_app_probe(&probe_answer("invalid_grant", known), PROBE_APP), AppRegistration::Present, "{known}");
        }
        // Disabled is its own answer, with the same two conditions.
        let disabled = format!("AADSTS7000112: Application '{PROBE_APP}'(Microsoft ME7 Lab Hydrator) is disabled.");
        assert_eq!(classify_app_probe(&probe_answer("unauthorized_client", &disabled), PROBE_APP), AppRegistration::Disabled);
        assert_eq!(classify_app_probe(&probe_answer("unauthorized_client", "AADSTS7000112: Application is disabled."), PROBE_APP), AppRegistration::Unknown);
        // Nothing readable: a proxy's page, an empty answer, other JSON, a code outside the description.
        for unreadable in ["", "<html><body>AADSTS700016 12345678-1234-4321-9876-123456789abc</body></html>", "{}", "[]", "{\"error\":\"unauthorized_client\"}", "{\"error_description\":700016}", "{\"error_description\":\"temporarily unavailable\"}"] {
            assert_eq!(classify_app_probe(unreadable, PROBE_APP), AppRegistration::Unknown, "{unreadable}");
        }
        let elsewhere = serde_json::json!({ "error": format!("AADSTS700016 {PROBE_APP}"), "error_codes": [700016] }).to_string();
        assert_eq!(classify_app_probe(&elsewhere, PROBE_APP), AppRegistration::Unknown);
        assert_eq!(classify_app_probe(&probe_answer("unauthorized_client", &not_found), ""), AppRegistration::Unknown);
    }

    /// A registration tenant setup made on this computer in the last two
    /// minutes is not yet known everywhere at Microsoft: only that one, and
    /// only for that long, is asked about again instead of reported missing.
    #[test]
    fn a_registration_made_in_the_last_two_minutes_is_recognised() {
        let record = format!("{PROBE_APP} 1000");
        assert!(recent_registration(&record, PROBE_APP, 1000));
        assert!(recent_registration(&record, &PROBE_APP.to_uppercase(), 1120));
        assert!(!recent_registration(&record, PROBE_APP, 1121));
        assert!(!recent_registration(&record, "99999999-1234-4321-9876-123456789abc", 1001));
        // A clock set back, an empty or damaged record: not recent.
        assert!(!recent_registration(&record, PROBE_APP, 999));
        for damaged in ["", PROBE_APP, "1000", "x y z"] {
            assert!(!recent_registration(damaged, PROBE_APP, 1000), "{damaged}");
        }
    }

    /// One state, one message: the same sentences before a sign-in, for a
    /// kept sign-in and for a refused renewal, each a text of its own.
    #[test]
    fn a_missing_app_registration_is_said_the_same_way_everywhere() {
        let config = AuthConfig { tenant: "contoso.onmicrosoft.com".into(), client_id: PROBE_APP.into() };
        let message = app_missing_message(&config);
        assert_eq!(
            message,
            format!("The sign-in app this computer uses for the lab (client ID {PROBE_APP}) is no longer in tenant contoso.onmicrosoft.com. It was probably removed with Remove tenant setup on another computer, or in the Entra admin center. Your lab and what it built are not affected. On Connect, choose Find the lab's sign-in app and sign in as a Global Administrator: the app finds the current one, or makes one, and then signs you in.")
        );
        assert!(is_app_missing(&message));
        assert!(is_app_missing(&format!("Permission required: {message}")));
        // A refused renewal with the code leads to the same words, for any resource.
        let renewal = RefreshError::AppMissing(config.clone());
        for resource in Resource::ALL {
            assert_eq!(renewal.message(resource), message);
            assert_eq!(user_message(&renewal, resource), message);
        }
        // Nothing was sent, and waiting for a role will not help.
        assert!(renewal_refused(&message));
        assert!(says_app_not_found(" Microsoft said: AADSTS700016: Application with identifier 'x' was not found in the directory 'y'."));
        assert!(!says_app_not_found(" Microsoft said: AADSTS7000112: Application 'x' is disabled."));
        assert!(!says_app_not_found(" Microsoft said: AADSTS70008: The provided authorization code has expired."));
        // Disabled is another state with another way on: enable it, never set up again.
        let disabled = app_disabled_message(&config);
        assert!(disabled.starts_with(&format!("The sign-in app this computer uses for the lab (client ID {PROBE_APP}) is disabled in tenant contoso.onmicrosoft.com. Enable it again in the Entra admin center")), "{disabled}");
        assert!(!is_app_missing(&disabled) && !disabled.contains("Find the lab's sign-in app"), "{disabled}");
        for other in ["", "The stored sign-in could not be resumed.", "The sign-in app this computer uses for the lab (client ID x) is fine."] {
            assert!(!is_app_missing(other), "{other}");
        }
        // The raw answer from Microsoft is not in it.
        assert!(!message.contains("AADSTS") && !message.contains("Microsoft said"), "{message}");
    }

    /// The probe goes to the tenant's own device-code endpoint, and the places
    /// that find the code after the fact all lead to the one message.
    #[test]
    fn the_probe_asks_the_tenants_device_code_endpoint_and_every_refusal_leads_to_one_message() {
        let config = AuthConfig { tenant: PROBE_TENANT.into(), client_id: PROBE_APP.into() };
        assert_eq!(authority(&config), format!("https://login.microsoftonline.com/{PROBE_TENANT}/oauth2/v2.0"));
        // A Windows checkout ends its lines with CRLF.
        let source = include_str!("auth.rs").replace("\r\n", "\n");
        let source = &source[..source.find("#[cfg(test)]\nmod tests").expect("the tests come last")];
        assert_eq!(source.matches("says_app_not_found(&reason)").count(), 2, "a renewal (a kept sign-in is one too) and a code exchange");
        // Neither says it of a registration setup has just made.
        assert_eq!(source.lines().filter(|line| line.contains("says_app_not_found(&reason) && !made_recently(&")).count(), 2);
        assert_eq!(source.matches("app_missing_message(&config)").count(), 1, "a code exchange");
        assert!(source.contains("RefreshError::AppMissing(self.config.clone())"));
        assert_eq!(source.matches("RefreshError::AppMissing(config) => ").count(), 2, "a renewal's message and a kept sign-in's");
        let probe = &source[source.find("async fn probe_app(").expect("the probe")..];
        let probe = &probe[..probe.find("\n}\n").expect("its end")];
        for sent in [".append_pair(\"client_id\", &config.client_id)", ".append_pair(\"scope\", \"openid\")", "format!(\"{}/devicecode\", authority(config))"] {
            assert!(probe.contains(sent), "{sent}");
        }
        // The token endpoint answers a made-up code the same way for a registration that is gone.
        assert!(!probe.contains("/token") && !probe.contains("grant_type"), "the token endpoint cannot tell");
        assert!(!probe.contains("client_secret") && !probe.contains("refresh_token"), "nothing secret and nothing of the user's is sent");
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
        let refused = |reason: &str| resume_failure(&RefreshError::Refused(reason.into()));
        let message = refused(" Microsoft said: AADSTS700082: The refresh token has expired due to inactivity.");
        assert!(message.starts_with("The stored sign-in could not be resumed. Sign in again: choose Sign in with Microsoft on Connect in the app window, or run cli sign-in --lab <id> --remember on the command line. Microsoft said: AADSTS700082"), "{message}");
        assert!(refused("").ends_with("on the command line."));
    }

    #[test]
    fn a_kept_sign_in_microsoft_could_not_answer_for_says_so_and_stays_kept() {
        let page = " Microsoft's token endpoint returned an HTML page (field 'access_token').";
        for (why, said) in [
            (RefreshError::Network, ""),
            (RefreshError::Unavailable(" Microsoft said: temporarily_unavailable.".into()), "Microsoft said: temporarily_unavailable."),
            (RefreshError::Refused(page.into()), page.trim()),
        ] {
            let message = resume_failure(&why);
            assert!(message.starts_with(UNREACHABLE), "{message}");
            assert!(message.contains(said) && message.ends_with("It is still kept, for when the connection works again."), "{message}");
            assert!(!message.contains("Sign in again") && !message.contains("  "), "{message}");
        }
    }

    #[test]
    fn a_service_that_cannot_answer_now_ends_the_run_and_asks_for_no_setup() {
        let why = RefreshError::Unavailable(" Microsoft said: AADSTS90033: A transient error has occurred.".into());
        assert_eq!(user_message(&why, Resource::Azure), "Microsoft's sign-in service could not renew access just now. Microsoft said: AADSTS90033: A transient error has occurred. Wait a few minutes, then run it again.");
        assert!(why.message(Resource::Azure).starts_with(NETWORK_PREFIX));
        assert!(!renewal_refused(&why.message(Resource::Azure)));
    }

    #[test]
    fn a_session_keeps_one_token_for_each_resource() {
        let mut session = AuthSession::for_a_test("graph");
        assert_eq!(session.cached(Resource::Graph).as_deref(), Some("graph"));
        for resource in Resource::ALL {
            session.store(resource, Refreshed::for_a_test(&format!("{resource:?}")));
        }
        session.forget_refused(Resource::Azure, "another call's");
        for resource in Resource::ALL {
            assert_eq!(session.cached(resource), Some(format!("{resource:?}")));
        }
        session.forget_refused(Resource::Azure, "Azure");
        assert_eq!(session.cached(Resource::Azure), None);
        assert!(session.cached(Resource::Foundry).is_some());
        // A renewal without a new refresh token keeps the one it had.
        assert_eq!(session.export_refresh_token().as_deref(), Some("refresh"));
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
        assert!(LATER_WRITE_SCOPES.iter().all(|(_, _, page)| ["dehydrate", "signals", "identity"].contains(page)));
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
