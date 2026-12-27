//! A small HTTP seam for the hydration engine. Steps talk to Microsoft Graph and
//! Azure Resource Manager only through [`Api`], so tests can script responses
//! without network access and tokens never leave the Rust process.

use crate::wire::{HttpWire, Lost, RawAnswer, Wire};
use async_trait::async_trait;
use serde_json::Value;
#[cfg(test)]
use std::collections::VecDeque;
#[cfg(test)]
use std::sync::Mutex;
use std::time::Duration;

pub const GRAPH: &str = "https://graph.microsoft.com";
pub const ARM: &str = "https://management.azure.com";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ApiResponse {
    pub status: u16,
    pub body: Value,
    /// Where Azure says to follow an operation it accepted (202): its
    /// Azure-AsyncOperation address, else its Location.
    pub follow: Option<String>,
    /// An earlier try of this change got no answer, or a server error: it
    /// may have been made, whatever this answer says.
    pub maybe_applied: bool,
}

impl ApiResponse {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// Microsoft itself says the object is not there. A 404 page from a
    /// proxy or firewall on this network says nothing about the object: read
    /// as "gone", a Dehydrate would call a resource group removed while it
    /// still exists and bills.
    pub fn not_there(&self) -> bool {
        self.status == 404 && self.body.pointer("/error/code").and_then(Value::as_str) != Some(NOT_FROM_MICROSOFT) && !address_unknown(&self.body)
    }
}

/// Microsoft no longer knows the address or the API version that was asked,
/// not the object behind it: read as "not there", a feature that Microsoft
/// moved would show as off, and a Dehydrate would call its objects removed.
fn address_unknown(body: &Value) -> bool {
    let of = |key: &str| body.pointer(&format!("/error/{key}")).and_then(Value::as_str).unwrap_or_default();
    unknown_address(of("code"), of("message"))
}

/// [`address_unknown`], from the error's code and message. Graph names the
/// part of the address it does not know; one with a digit or a hyphen in it
/// is an object's id, and that object is only gone.
pub(crate) fn unknown_address(code: &str, message: &str) -> bool {
    let named = message.split_once(r"Resource not found for the segment '").and_then(|(_, rest)| rest.split('\'').next());
    named.is_some_and(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphabetic() || c == '.' || c == '_'))
        || message.contains(r"No OData route exists that match template")
        || ["UnsupportedApiVersionValue", "InvalidApiVersionParameter", "InvalidResourceType"].iter().any(|c| c.eq_ignore_ascii_case(code))
}

/// The items of a page. Microsoft's services write a list with nothing in it
/// as `[]` or as `null` (EASM's runs of a group that never ran). `None` when
/// the answer holds no list, or a `null` beside a count of items.
pub(crate) fn items_of(page: &Value) -> Option<&[Value]> {
    match page.get("value")? {
        Value::Array(items) => Some(items),
        Value::Null if ["totalElements", "@odata.count", "count"].iter().all(|n| page.get(*n).and_then(Value::as_u64).unwrap_or(0) == 0) => Some(&[]),
        _ => None,
    }
}

/// Said of a list whose answer holds none.
pub(crate) const UNREADABLE_LIST: &str = "Microsoft sent a list in a form this version of the app does not know, so nothing was read from it. On App settings, choose Check for updates, then try again.";

/// What went wrong, as the person reads it, and what the code needs to know
/// about it without reading that text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Failure {
    text: String,
    /// The HTTP status, if Microsoft answered.
    status: Option<u16>,
    /// The change may have been made although it failed.
    maybe_applied: bool,
}

impl From<String> for Failure {
    fn from(text: String) -> Self {
        Self { text, ..Self::default() }
    }
}

impl From<&str> for Failure {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

impl std::ops::Deref for Failure {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// 401/403: the signed-in identity or app lacks a permission.
    Permission(Failure),
    /// Nobody is signed in, or Microsoft asks for the sign-in again: there
    /// was no token, so nothing was sent and nothing is known about permissions.
    SignedOut(Failure),
    /// 404 on an object we expected.
    NotFound(Failure),
    /// Any other failure. Response bodies are summarised, never echoed whole.
    Failed(Failure),
}

impl ApiError {
    /// A failure with nothing more to know about it than its text.
    pub fn failed(text: impl Into<Failure>) -> Self {
        ApiError::Failed(text.into())
    }

    fn failure(&self) -> &Failure {
        match self {
            ApiError::Permission(f) | ApiError::SignedOut(f) | ApiError::NotFound(f) | ApiError::Failed(f) => f,
        }
    }

    /// The same failure of a change that an earlier try may have made.
    fn after_a_lost_try(mut self, lost: bool) -> Self {
        let (ApiError::Permission(f) | ApiError::SignedOut(f) | ApiError::NotFound(f) | ApiError::Failed(f)) = &mut self;
        f.maybe_applied |= lost;
        self
    }

    /// The HTTP status, if Microsoft answered.
    pub fn status(&self) -> Option<u16> {
        self.failure().status
    }

    /// Microsoft definitely refused the request, so nothing was made: a
    /// 4xx answer (not a timeout, a throttle or a tenant still busy), or no
    /// token to send it with; and no earlier try whose answer was lost.
    pub fn definitely_refused(&self) -> bool {
        !self.failure().maybe_applied
            && match self {
                ApiError::Permission(_) | ApiError::SignedOut(_) | ApiError::NotFound(_) => true,
                ApiError::Failed(f) => f.status.is_some_and(|s| (400..500).contains(&s) && s != 408 && s != 429),
            }
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiError::Permission(m) => write!(f, "Permission required: {m}"),
            ApiError::NotFound(m) => write!(f, "Not found: {m}"),
            ApiError::SignedOut(m) | ApiError::Failed(m) => write!(f, "{m}"),
        }
    }
}

impl From<ApiError> for String {
    fn from(e: ApiError) -> Self {
        e.to_string()
    }
}

#[async_trait]
pub trait Api: Send + Sync {
    async fn send(&self, method: Method, url: &str, body: Option<Value>) -> Result<ApiResponse, ApiError>;

    async fn call(&self, method: Method, url: &str, body: Option<Value>) -> Result<Value, ApiError> {
        let response = self.send(method, url, body).await?;
        classify(method, url, response)
    }

    async fn get(&self, url: &str) -> Result<Value, ApiError> {
        self.call(Method::Get, url, None).await
    }

    /// As [`Api::call`], for a request Azure may accept and finish later:
    /// also where to follow it (see [`ApiResponse::follow`]).
    async fn start(&self, method: Method, url: &str, body: Option<Value>) -> Result<(Value, Option<String>), ApiError> {
        let response = self.send(method, url, body).await?;
        let follow = response.follow.clone();
        classify(method, url, response).map(|body| (body, follow))
    }

    /// GET that maps 404 to `None` instead of an error.
    async fn get_opt(&self, url: &str) -> Result<Option<Value>, ApiError> {
        let response = self.send(Method::Get, url, None).await?;
        if response.not_there() {
            return Ok(None);
        }
        classify(Method::Get, url, response).map(Some)
    }

    /// DELETE that treats 404 as already gone.
    async fn delete(&self, url: &str) -> Result<(), ApiError> {
        let response = self.send(Method::Delete, url, None).await?;
        if response.not_there() || response.ok() {
            return Ok(());
        }
        classify(Method::Delete, url, response).map(|_| ())
    }

    /// Whether the Microsoft Graph token has this delegated permission: `None`
    /// when that cannot be told (no sign-in, a token without permissions
    /// listed, or a fake in tests).
    async fn has_scope(&self, scope: &'static str) -> Option<bool> {
        let _ = scope;
        None
    }

    /// Follows `@odata.nextLink` / `nextLink` on the same host, at most 50
    /// pages. A list that cannot be read to its end is an error, never a
    /// shorter list: callers take what is not in it as gone.
    async fn list(&self, url: &str) -> Result<Vec<Value>, ApiError> {
        self.list_until(url, usize::MAX).await
    }

    /// As [`Api::list`], but asks for no further page once it has `enough`.
    async fn list_until(&self, url: &str, enough: usize) -> Result<Vec<Value>, ApiError> {
        let origin = origin_of(url);
        let mut next = Some(url.to_owned());
        let mut items = Vec::new();
        let mut pages = 0;
        while let Some(current) = next.take() {
            pages += 1;
            if pages > 50 {
                return Err(ApiError::failed("Listing exceeded 50 pages."));
            }
            let page = self.get(&current).await?;
            // An answer without its list is no empty list: what is not in a
            // list is taken as gone.
            let values = items_of(&page).ok_or_else(|| ApiError::failed(UNREADABLE_LIST))?;
            items.extend(values.iter().cloned());
            next = page.get("@odata.nextLink").or_else(|| page.get("nextLink")).and_then(Value::as_str).filter(|link| !link.is_empty()).map(str::to_owned);
            if next.as_deref().is_some_and(|link| origin_of(link) != origin) {
                return Err(ApiError::failed("The list continues at another address, so the app could not read all of it."));
            }
            if items.len() >= enough {
                break;
            }
        }
        Ok(items)
    }
}

fn origin_of(url: &str) -> String {
    url::Url::parse(url)
        .map(|u| u.origin().ascii_serialization())
        .unwrap_or_default()
}

/// The minutes a 429 asks to wait when that is no short pause: Defender
/// EASM runs a discovery group at most every 12 hours ("Please wait 563 more
/// minutes."). Asking again within the run would not help.
pub(crate) fn long_wait(text: &str) -> Option<u64> {
    let (_, rest) = text.split_once(r"Please wait ")?;
    let (minutes, _) = rest.split_once(r" more minute")?;
    minutes.trim().parse().ok().filter(|m| *m > 5)
}

/// Said after a 429 that Microsoft's own waits did not get past.
const THROTTLED_ADVICE: &str = "Microsoft is throttling requests to this tenant: wait a few minutes, then run it again.";

pub(crate) fn classify(method: Method, url: &str, response: ApiResponse) -> Result<Value, ApiError> {
    if response.ok() {
        return Ok(response.body);
    }
    let path = url::Url::parse(url).map(|u| u.path().to_owned()).unwrap_or_default();
    let detail = error_message(&response.body);
    let mut what = format!("{} {} returned {}{}", method.as_str(), path, response.status, detail);
    // Both were tried again before: with Microsoft's own waits, and for about two minutes.
    let busy = busy_conflict(response.status, &response.body.to_string());
    let code = response.body.get("error").and_then(|e| e.get("code")).and_then(Value::as_str).unwrap_or_default();
    let advice = if code == ASKED_TO_WAIT {
        None
    } else if response.status == 429 && long_wait(&detail).is_none() {
        Some(THROTTLED_ADVICE)
    } else if busy {
        Some(BUSY_ADVICE)
    } else {
        None
    };
    if let Some(advice) = advice {
        what = format!("{} {advice}", crate::engine::closed(&what));
    }
    let what = Failure { text: what, status: Some(response.status), maybe_applied: response.maybe_applied || busy };
    Err(match response.status {
        _ if code == NOT_FROM_MICROSOFT || address_unknown(&response.body) => ApiError::Failed(what),
        401 | 403 => ApiError::Permission(what),
        404 => ApiError::NotFound(what),
        _ => ApiError::Failed(what),
    })
}

/// Microsoft error envelopes carry a code and a human message; keep only those.
fn error_message(body: &Value) -> String {
    let error = body.get("error").unwrap_or(body);
    // Some services repeat the status as the code: it is said once.
    let code = error.get("code").and_then(Value::as_str).filter(|code| !code.bytes().all(|b| b.is_ascii_digit())).unwrap_or("");
    let message = error.get("message").and_then(Value::as_str).unwrap_or("");
    // Intune puts its own JSON in the message: keep its words and the
    // Activity ID support asks for, not the JSON or its internal URL.
    let nested = message
        .trim_start()
        .starts_with('{')
        .then(|| serde_json::from_str::<Value>(message).ok())
        .flatten()
        .and_then(|inner| ["Message", "message"].iter().find_map(|k| inner.get(*k).and_then(Value::as_str).map(str::to_owned)));
    let message = match &nested {
        Some(inner) => inner.split(" - Url: ").next().unwrap_or(inner).trim(),
        None => message,
    };
    let mut message = clip(message, 400);
    // ARM puts the real cause in nested details (e.g. preflight validation).
    let mut inner = Vec::new();
    collect_details(error, &mut inner, 0);
    if !inner.is_empty() {
        let joined = clip(&inner.join(" | "), 1200);
        message.push_str(" Details: ");
        message.push_str(&joined);
    }
    match (code.is_empty(), message.is_empty()) {
        (true, true) => String::new(),
        (false, true) => format!(" ({code})"),
        (true, false) => format!(": {message}"),
        (false, false) => format!(" ({code}): {message}"),
    }
}

/// At most `max` characters, cut after a whole word with "…", so a long
/// message never ends mid-word.
pub fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let head: String = text.chars().take(max).collect();
    let cut = head.rfind(char::is_whitespace).filter(|&at| at > max / 2).unwrap_or(head.len());
    format!("{}…", head[..cut].trim_end())
}

fn collect_details(error: &Value, out: &mut Vec<String>, depth: usize) {
    if depth > 4 || out.len() >= 6 {
        return;
    }
    for detail in error.get("details").and_then(Value::as_array).into_iter().flatten() {
        let code = detail.get("code").and_then(Value::as_str).unwrap_or("");
        let message = clip(detail.get("message").and_then(Value::as_str).unwrap_or(""), 600);
        if !message.is_empty() {
            out.push(if code.is_empty() { message } else { format!("{code}: {message}") });
        }
        collect_details(detail, out, depth + 1);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    Graph,
    Arm,
    /// Microsoft Foundry project endpoints (https://<resource>.services.ai.azure.com/api/projects/...).
    Foundry,
    /// Microsoft Defender EASM's data plane (https://<region>.easm.defender.microsoft.com/...).
    Easm,
    /// Perception's MCP server ([`PERCEPTION_MCP`]).
    Perception,
    /// Exchange Online PowerShell (reads only).
    Exchange,
    /// Security & Compliance PowerShell (reads only).
    Compliance,
}

/// Perception's MCP server: the one address that gets Perception's token.
pub const PERCEPTION_MCP: &str = "https://perception.microsoft.com/mcp";
/// The MCP version the app speaks.
pub const MCP_VERSION: &str = "2025-06-18";

/// Purview and audit settings have no REST read; this pseudo-URL asks for a
/// read-only PowerShell check instead (templates/purview-read.ps1). The query
/// holds the tenant domain: `ps://purview/read?org=contoso.onmicrosoft.com`.
pub const PURVIEW_READ: &str = "ps://purview/read";

/// Supplies fresh tokens on demand, so long runs survive token expiry.
#[async_trait]
pub trait TokenSource: Send + Sync {
    async fn token(&self, audience: Audience) -> Result<String, ApiError>;
    /// A freshly minted token for `audience`, after Microsoft refused `refused`.
    async fn renew(&self, audience: Audience, refused: &str) -> Result<String, ApiError> {
        let _ = refused;
        self.token(audience).await
    }
    /// As [`TokenSource::renew`], when Microsoft also said what the new token
    /// has to carry (`claims`, a claims challenge such as MFA). `again`: a
    /// token renewed with them was refused too, so only a browser sign-in helps.
    async fn answer_challenge(&self, audience: Audience, refused: &str, claims: &str, again: bool) -> Result<String, ApiError> {
        let _ = (claims, again);
        self.renew(audience, refused).await
    }
}

/// Intune refuses a token without the needed permission with this text.
fn app_not_authorized(status: u16, text: &str) -> bool {
    status == 403 && text.contains("Application is not authorized")
}

/// Graph refuses a token without the permission a call needs with this text,
/// naming the permissions that would do (the Teams app list, for example).
fn missing_scope(status: u16, text: &str) -> bool {
    status == 403 && text.contains("Missing scope permissions")
}

/// Who and what a token is for, from its claims only (never the token):
/// shown when Intune refuses it, so the cause is visible.
pub fn token_summary(token: &str) -> String {
    let claim = |c: &str| crate::auth::token_claim(token, c).unwrap_or_else(|| "?".into());
    let user = crate::auth::token_claim(token, "upn").or_else(|| crate::auth::token_claim(token, "preferred_username")).unwrap_or_else(|| "?".into());
    let scp = claim("scp");
    let scopes: Vec<&str> = scp.split(' ').filter(|s| !s.is_empty() && *s != "?").collect();
    let scripts = if scopes.iter().any(|s| s.starts_with("DeviceManagementScripts.")) { "includes" } else { "lacks" };
    format!(
        "Intune refused the lab app's token (app {}, user {user}, tenant {}): it {scripts} DeviceManagementScripts.ReadWrite.All ({} permissions in all).",
        claim("appid"),
        claim("tid"),
        scopes.len()
    )
}

pub fn audience_for(url: &str) -> Option<Audience> {
    if url.starts_with(&format!("{GRAPH}/")) {
        Some(Audience::Graph)
    } else if url.starts_with(&format!("{ARM}/")) {
        Some(Audience::Arm)
    } else if is_foundry_url(url) {
        Some(Audience::Foundry)
    } else if is_easm_url(url) {
        Some(Audience::Easm)
    } else if url == PERCEPTION_MCP {
        Some(Audience::Perception)
    } else {
        None
    }
}

/// An MCP server may answer as an event stream: the JSON-RPC answer is the
/// last event that holds a result or an error (notices can come before it).
pub(crate) fn mcp_answer(text: &str) -> Option<Value> {
    if let Ok(body) = serde_json::from_str(text) {
        return Some(body);
    }
    text.replace("\r\n", "\n")
        .split("\n\n")
        .filter_map(|event| {
            let data: Vec<&str> = event.lines().filter_map(|l| l.strip_prefix("data:")).map(|d| d.strip_prefix(' ').unwrap_or(d)).collect();
            serde_json::from_str::<Value>(&data.join("\n")).ok()
        })
        .filter(|m| m.get("result").is_some() || m.get("error").is_some())
        .last()
}

/// Defender EASM's regional data plane: https://<region>.easm.defender.microsoft.com/...
pub(crate) fn is_easm_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split('/').next().unwrap_or_default();
    host.strip_suffix(".easm.defender.microsoft.com")
        .is_some_and(|region| !region.is_empty() && region.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()))
        && rest.len() > host.len()
}

/// A Foundry project endpoint on a lab resource: https://<name>.services.ai.azure.com/...
pub(crate) fn is_foundry_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split('/').next().unwrap_or_default();
    host.strip_suffix(".services.ai.azure.com")
        .is_some_and(|name| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        && rest.len() > host.len()
}

/// Foundry answered 404 for the account's address ("Subdomain does not map
/// to a resource") or the project ("Project not found"), not for the object
/// asked for. That does not show the object is gone. Seen live: Dehydrate
/// took such a 404 for a deleted agent, and the agent came back when Hydrate
/// made the account and project again with the same names; deleting it again
/// answered the same 404 for good.
pub(crate) fn foundry_not_reached(url: &str, body: &str) -> bool {
    let body = body.to_ascii_lowercase();
    is_foundry_url(url) && ((body.contains("subdomain") && body.contains("does not map")) || body.contains("project not found"))
}

/// The error code of an answer that came from the network (a proxy's
/// page), not from Microsoft.
pub const NOT_FROM_MICROSOFT: &str = "NotFromMicrosoft";

/// Waits before each new try after the network failed (about a minute).
pub(crate) const NETWORK_WAITS: [u64; 5] = [2, 4, 8, 15, 30];

/// How long a page of the window waits for all it reads. What is not read by
/// then fails with [`NO_ANSWER`], so the page shows the rest.
pub const PAGE_PATIENCE: Duration = Duration::from_secs(60);

/// What a read says when the page stopped waiting for it.
pub const NO_ANSWER: &str = "Microsoft did not answer in time. Check the network connection, then try again.";

/// A request that took this long, its new tries included, is noted in the
/// lab's log: it is what a slow page or step waited for.
const SLOW: Duration = Duration::from_secs(10);

/// Real implementation: one bearer token per audience, chosen by URL host.
pub struct HttpApi {
    wire: Box<dyn Wire>,
    tokens: std::sync::Arc<dyn TokenSource>,
    /// The lab whose log gets this client's retries and failures.
    lab_id: String,
    /// A Stop on the lab ends this client's waits. Only Hydrate stops
    /// part-way: Dehydrate, cleanups and reads finish what they started,
    /// even if an old stop request was left behind.
    stoppable: bool,
    /// When a page stops waiting (see [`HttpApi::for_a_page`]). None: a run,
    /// which waits as long as each request needs.
    until: Option<tokio::time::Instant>,
    /// Addresses that stayed unreachable through every wait: the next
    /// request to one is tried once, with no waits, so a run that goes on
    /// (Dehydrate tries each change) does not spend a minute on each. Any
    /// answer from that address clears it.
    unreachable: std::sync::Mutex<std::collections::HashSet<String>>,
}

impl HttpApi {
    pub fn new(client: reqwest::Client, tokens: std::sync::Arc<dyn TokenSource>, lab_id: &str) -> Self {
        Self::over(Box::new(HttpWire::new(client)), tokens, lab_id)
    }

    fn over(wire: Box<dyn Wire>, tokens: std::sync::Arc<dyn TokenSource>, lab_id: &str) -> Self {
        Self { wire, tokens, lab_id: lab_id.to_owned(), stoppable: false, until: None, unreachable: Default::default() }
    }

    fn known_unreachable(&self, origin: &str) -> bool {
        self.unreachable.lock().map(|u| u.contains(origin)).unwrap_or(false)
    }

    fn set_unreachable(&self, origin: &str, gone: bool) {
        if let Ok(mut u) = self.unreachable.lock() {
            if gone {
                u.insert(origin.to_owned());
            } else {
                u.remove(origin);
            }
        }
    }

    /// Whether Microsoft Graph answers a small read now. Any answer counts,
    /// a refusal too: only no answer at all means the network is gone.
    async fn graph_answers(&self, token: &str) -> bool {
        let url = format!("{GRAPH}/v1.0/organization?$select=id");
        let asked = self.wire.answer(Method::Get, &url, None, Audience::Graph, token);
        matches!(tokio::time::timeout(Duration::from_secs(20), asked).await, Ok(Ok(_) | Err(Lost::CutOff)))
    }

    /// The client of a Hydrate run, whose waits a Stop ends.
    pub fn stoppable(self) -> Self {
        Self { stoppable: true, ..self }
    }

    /// The client of a page that only reads: everything it asks ends within
    /// `patience`. Never for a change, which must not be given up half-way.
    pub fn for_a_page(self, patience: Duration) -> Self {
        Self { until: Some(tokio::time::Instant::now() + patience), ..self }
    }
}

#[async_trait]
impl Api for HttpApi {
    async fn has_scope(&self, scope: &'static str) -> Option<bool> {
        let token = self.tokens.token(Audience::Graph).await.ok()?;
        crate::auth::token_claim(&token, "scp")?;
        Some(crate::auth::missing_scopes(&token, &[scope]).is_empty())
    }

    async fn send(&self, method: Method, url: &str, body: Option<Value>) -> Result<ApiResponse, ApiError> {
        let started = tokio::time::Instant::now();
        let sent = self.send_with_retries(method, url, body);
        let result = match self.until {
            Some(until) => tokio::time::timeout_at(until, sent).await.unwrap_or_else(|_| Err(ApiError::Failed(NO_ANSWER.into()))),
            None => sent.await,
        };
        let took = started.elapsed();
        if took >= SLOW {
            crate::activitylog::slow_request(&self.lab_id, method.as_str(), url, took);
        }
        result
    }
}

impl HttpApi {
    /// Sends one request until it has an answer worth giving back.
    async fn send_with_retries(&self, method: Method, url: &str, body: Option<Value>) -> Result<ApiResponse, ApiError> {
        if let Some(query) = url.strip_prefix(PURVIEW_READ) {
            if method != Method::Get {
                return Err(ApiError::failed("Purview settings are only read, never changed."));
            }
            let org = query.strip_prefix("?org=").unwrap_or_default();
            return crate::purview::read(self.tokens.as_ref(), org).await;
        }
        let audience = audience_for(url).ok_or_else(|| ApiError::failed("Refusing to send a token to an unknown host."))?;
        let origin = origin_of(url);
        let mut token = self.tokens.token(audience).await?;
        let change = method != Method::Get;
        let mut renewed = false;
        let mut challenged = false;
        // A lost network and a busy Microsoft each have their own waits.
        let (mut lost, mut refused, mut waited) = (0, 0, 0);
        // An earlier try of this change may have been made (see
        // [`ApiResponse::maybe_applied`]).
        let mut maybe_applied = false;
        loop {
            let answer = match self.wire.answer(method, url, body.as_ref(), audience, &token).await {
                Ok(answer) => answer,
                Err(e) => {
                    lost += 1;
                    maybe_applied |= change && e.may_have_arrived();
                    self.wait_for_network(method, url, e, lost, &token).await.map_err(|e| e.after_a_lost_try(maybe_applied))?;
                    continue;
                }
            };
            self.set_unreachable(&origin, false);
            if let Some(notice) = answer.deprecating.as_deref().and_then(|says| first_deprecation(url, says)) {
                crate::activitylog::note(&self.lab_id, "", &notice);
            }
            let (status, request_id) = (answer.status, answer.request_id.as_str());
            // A token that was rejected (expired while the computer slept, or
            // revoked, for example by Conditional Access), or that was minted
            // before a permission was granted (Set up this tenant again while
            // the app was signed in): a fresh one from the saved sign-in
            // usually works, so it is tried once more with it.
            let not_authorized = app_not_authorized(status, &answer.text);
            // Microsoft says what the token lacks, such as multifactor
            // authentication for a change in Azure: the next one asks for it.
            if let (401 | 403, Some(claims)) = (status, &answer.claims) {
                crate::activitylog::note(&self.lab_id, "", &format!("{} {origin} returned {status} and asks for more verification (request-id {}).", method.as_str(), crate::activitylog::id_or_none(request_id)));
                token = self.tokens.answer_challenge(audience, &token, claims, challenged).await.map_err(|e| e.after_a_lost_try(maybe_applied))?;
                if !challenged {
                    (challenged, renewed) = (true, true);
                    continue;
                }
            }
            if !renewed && (status == 401 || missing_scope(status, &answer.text) || not_authorized) {
                renewed = true;
                if status == 401 {
                    crate::activitylog::note(&self.lab_id, "", &format!("{} {origin} returned 401 (request-id {}); trying again with a fresh token.", method.as_str(), crate::activitylog::id_or_none(request_id)));
                } else if !not_authorized {
                    crate::activitylog::note(&self.lab_id, "", &format!("{} {origin} returned 403 for a permission its token lacks (request-id {}); trying again with a fresh token.", method.as_str(), crate::activitylog::id_or_none(request_id)));
                }
                token = self.tokens.renew(audience, &token).await.map_err(|e| e.after_a_lost_try(maybe_applied))?;
                continue;
            }
            if status == 401 {
                crate::activitylog::http_failure(&self.lab_id, method.as_str(), url, status, request_id, &crate::activitylog::claim_names(&token), "rejected a fresh token too");
                return Ok(ApiResponse { status, body: error_body("SignInRejected", &sign_in_rejected(&origin, &answer.text)), follow: None, maybe_applied });
            }
            if not_authorized {
                crate::activitylog::http_failure(&self.lab_id, method.as_str(), url, status, request_id, &crate::activitylog::claim_names(&token), &token_summary(&token));
                return Ok(ApiResponse { status, body: error_body("Forbidden", &token_summary(&token)), follow: None, maybe_applied });
            }
            // A page that would end before the next try shows Microsoft's answer
            // now: "try again later" says more than "no answer".
            let in_time = |wait: &u64| self.until.is_none_or(|until| tokio::time::Instant::now() + Duration::from_secs(*wait) < until);
            refused += 1;
            maybe_applied |= change && status >= 500;
            if let Some(wait) = retry_wait(method, url, status, &answer.text, answer.retry_after, refused).filter(in_time) {
                let again_at = chrono::Local::now() + chrono::Duration::seconds(wait as i64);
                // Asking earlier than Microsoft said only makes it longer.
                if waited + wait > LONGEST_WAIT {
                    crate::activitylog::http_failure(&self.lab_id, method.as_str(), url, status, request_id, &crate::activitylog::claim_names(&token), &format!(r"asks to wait {wait} s"));
                    return Ok(ApiResponse { status, body: error_body(ASKED_TO_WAIT, &asked_to_wait(again_at)), follow: None, maybe_applied: maybe_applied || status == 409 });
                }
                waited += wait;
                crate::activitylog::note(&self.lab_id, "", &format!("{} {origin} returned {status} (request-id {}); trying again in {wait} s.", method.as_str(), crate::activitylog::id_or_none(request_id)));
                if wait > 60 {
                    crate::engine::activity::note(&self.lab_id, "", &format!("Microsoft asks the app to wait. It goes on by itself at {}.", again_at.format("%H:%M")));
                }
                self.pause(wait, true).await.map_err(|e| e.after_a_lost_try(maybe_applied))?;
                continue;
            }
            let response = ApiResponse { status, body: self.parse(method, url, audience, &answer)?, follow: answer.follow, maybe_applied };
            // 404 on a GET is how "not there yet" is read: not a failure,
            // unless this network answered it and not Microsoft.
            if status >= 400 && !(response.not_there() && method == Method::Get) {
                crate::activitylog::http_failure(&self.lab_id, method.as_str(), url, status, &answer.request_id, &crate::activitylog::claim_names(&token), &error_message(&response.body));
            }
            // Callers that read the status themselves take any 404 as "gone".
            if status == 404 && !response.not_there() {
                return classify(method, url, response).map(|body| ApiResponse { status, body, ..Default::default() });
            }
            return Ok(response);
        }
    }

    /// Waits before the next try; a stop the person asked for ends the wait.
    /// `spread`: a little longer, each time by another amount, so steps that
    /// were refused at the same moment do not all ask again at the same one.
    async fn pause(&self, seconds: u64, spread: bool) -> Result<(), ApiError> {
        let most = if spread { (seconds * 1000 / 5).min(5_000) } else { 0 };
        let wait = Duration::from_millis(seconds * 1000 + uuid::Uuid::new_v4().as_u128() as u64 % (most + 1));
        if self.stoppable {
            crate::engine::stop::pause(&self.lab_id, wait).await.map_err(ApiError::failed)?;
        } else {
            tokio::time::sleep(wait).await;
        }
        Ok(())
    }

    /// After a request that got no answer: waits when it can be sent again,
    /// or says why it is not.
    async fn wait_for_network(&self, method: Method, url: &str, error: Lost, attempt: u32, token: &str) -> Result<(), ApiError> {
        let kind = error.kind();
        let origin = origin_of(url);
        // No connection means the request never left this computer, so even a
        // create is safe to send again. A request that may have reached
        // Microsoft is sent again only when sending it twice cannot create a
        // second object. The waits (about a minute) outlast Wi-Fi or VPN
        // coming back after a sleep.
        let wait = NETWORK_WAITS.get(attempt as usize - 1);
        if let Some(wait) = wait.filter(|_| (!error.may_have_arrived() || safe_to_resend(method, url)) && !self.known_unreachable(&origin)) {
            crate::activitylog::note(&self.lab_id, "", &format!("{} {origin}: {kind}; trying again in {wait} s (attempt {attempt}).", method.as_str()));
            return self.pause(*wait, false).await;
        }
        // A success whose answer was cut off must not be read as an empty
        // answer: the object may exist, and its id would be lost.
        if let (Lost::CutOff, false) = (error, safe_to_resend(method, url)) {
            crate::activitylog::http_failure(&self.lab_id, method.as_str(), url, 0, "", &[], kind);
            return Err(ApiError::failed(format!("Microsoft's answer from {origin} was cut off. Run it again: the app checks what exists first.")));
        }
        // Only after the waits ran out: a request that is not sent twice
        // failed once and says nothing about the address. A new lab
        // resource's own address (Foundry) is still reaching DNS: its steps
        // wait for it on purpose.
        if wait.is_none() && !is_foundry_url(url) {
            self.set_unreachable(&origin, true);
        }
        crate::activitylog::http_failure(&self.lab_id, method.as_str(), url, 0, "", &[], kind);
        // A change sent once (never twice) that got no answer says little
        // about the network: when Microsoft Graph answers a read right after
        // it, only this step fails and the run goes on.
        let sent_once = error.may_have_arrived() && !safe_to_resend(method, url) && origin == GRAPH;
        if sent_once && self.graph_answers(token).await {
            crate::activitylog::note(&self.lab_id, "", &format!("{} {GRAPH}: {kind}, but Microsoft Graph answers other requests: only this step stops.", method.as_str()));
            return Err(ApiError::failed(no_answer(kind)));
        }
        Err(ApiError::failed(format!("Microsoft could not be reached ({kind}) at {origin}. Check the network connection (Wi-Fi, VPN or proxy), then run it again.{}", crate::computer::proxy_hint())))
    }

    /// The answer's body. An error answer that is not JSON reads as nothing
    /// (its status says enough), unless this network gave it.
    fn parse(&self, method: Method, url: &str, audience: Audience, answer: &RawAnswer) -> Result<Value, ApiError> {
        let (status, text) = (answer.status, answer.text.as_str());
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        let read = if audience == Audience::Perception { mcp_answer(text) } else { serde_json::from_str(text).ok() };
        if let Some(body) = read {
            return Ok(body);
        }
        let origin = origin_of(url);
        // A success that cannot be read could hide the new object's id.
        if (200..300).contains(&status) {
            crate::activitylog::http_failure(&self.lab_id, method.as_str(), url, status, &answer.request_id, &[], "the answer was not JSON");
            return Err(ApiError::failed(format!("{} {origin} returned {status} with an answer the app could not read. Run it again: the app checks what exists first.", method.as_str())));
        }
        // A web page without Microsoft's request id, refusing the call: a
        // proxy, firewall or TLS inspection on this network answered, not
        // Microsoft. Say so, not "a missing permission".
        if (400..500).contains(&status) && answer.request_id.is_empty() && text.trim_start().starts_with('<') {
            return Ok(error_body(NOT_FROM_MICROSOFT, &format!("The answer came from this network, not from Microsoft (a web page without Microsoft's request id): a proxy, firewall or TLS inspection may be blocking {origin}. Try another network, or ask IT to allow it, then run it again.")));
        }
        Ok(Value::Null)
    }
}

/// Azure's word that it takes an API version away, for the log: once for each
/// address and version while the app is open, since every answer repeats it.
/// Whoever reads the diagnostics sees it before anything stops working.
fn first_deprecation(url: &str, says: &str) -> Option<String> {
    static SAID: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let version = url.split_once("api-version=")?.1.split('&').next().unwrap_or_default();
    let provider = url.split('?').next()?.rsplit_once("/providers/").map_or("Azure", |(_, rest)| rest.split('/').next().unwrap_or_default());
    let which = format!("{provider} {version}");
    let mut said = SAID.lock().ok()?;
    if said.contains(&which) {
        return None;
    }
    said.push(which);
    Some(format!(r"Azure is taking away API version {version} of {provider}: {}", clip(says, 300)))
}

/// An error answer in Microsoft's own shape.
fn error_body(code: &str, message: &str) -> Value {
    serde_json::json!({ "error": { "code": code, "message": message } })
}

/// Said when Microsoft refused a fresh token too. Each sentence is a text of
/// its own, so the window knows them with and without Microsoft's detail.
fn sign_in_rejected(origin: &str, text: &str) -> String {
    let detail = serde_json::from_str::<Value>(text).map(|b| error_message(&b).trim_start_matches([' ', ':']).to_owned()).unwrap_or_default();
    let refused = if detail.is_empty() {
        format!("Microsoft refused the sign-in token for {origin}, also a fresh one.")
    } else {
        format!("Microsoft refused the sign-in token for {origin}, also a fresh one ({detail}).")
    };
    [
        refused.as_str(),
        "If your sign-in expired or was revoked, choose Sign in again on Connect; if the lab app lacks a permission, choose Set up this tenant again there.",
        "Then run it again.",
    ]
    .join(" ")
}

/// How long one request waits in all for a busy Microsoft, in seconds. When it
/// asks for more, the step ends and says when to go on.
const LONGEST_WAIT: u64 = 600;
const ONE_DAY: u64 = 86_400;
/// The code of an answer that asks for more than that.
pub(crate) const ASKED_TO_WAIT: &str = "AskedToWait";

fn asked_to_wait(until: chrono::DateTime<chrono::Local>) -> String {
    let when = if until.date_naive() == chrono::Local::now().date_naive() { until.format("%H:%M") } else { until.format("%Y-%m-%d %H:%M") };
    format!("Microsoft is limiting requests and asks the app to wait until {when}. Run it again after that: the app checks what exists first.")
}

/// How long to wait before sending a request again, or None to give up and
/// report the answer. Throttling (429) and "busy" conflicts (see
/// [`busy_conflict`]) are retried for about two minutes, honouring
/// Retry-After (the caller gives up when that is past [`LONGEST_WAIT`]); a
/// server error only when sending twice cannot create twice.
fn retry_wait(method: Method, url: &str, status: u16, text: &str, retry_after: Option<u64>, attempt: u32) -> Option<u64> {
    // How a copy of a public image ended: that registry's answer, not Azure's.
    let outcome = url.contains("/operationResults/registries-");
    let busy = (status == 429 && long_wait(text).is_none() && !outcome) || busy_conflict(status, text);
    let server = matches!(status, 500 | 502 | 503 | 504) && safe_to_resend(method, url);
    let limit = if busy { 7 } else { 5 };
    ((busy || server) && attempt < limit).then(|| retry_after.map_or(2u64.pow(attempt).min(60), |asked| asked.min(ONE_DAY)))
}

/// What a busy 409 says once the retries are used up.
pub(crate) const BUSY_ADVICE: &str = "Microsoft was still busy with other changes in this tenant after the app tried again for a few minutes: wait a few minutes, then run it again.";

/// Microsoft refused a change because the tenant or the resource was busy
/// with another change: 409 with "Error due to concurrent requests being
/// made to the tenant. Please wait briefly and retry." (Entra licensing) or
/// AnotherOperationInProgress (Azure), or a VM's Run Command action while
/// another one runs on that VM. Nothing was applied, so the same
/// request can be sent again after a pause, whatever its method. A 409 that
/// says the object already exists is not one of these.
pub(crate) fn busy_conflict(status: u16, text: &str) -> bool {
    if status != 409 {
        return false;
    }
    let text = text.to_ascii_lowercase();
    // Graph licensing's concurrency guard, Azure's operation lock, and a
    // resource still being provisioned. "Already exists" is a real conflict.
    [
        "concurren",
        "anotheroperationinprogress",
        "operationinprogress",
        "operation is in progress",
        "another operation",
        "wait briefly and retry",
        "retry later",
        "try again later",
        "provisioning state is not terminal",
        // A VM's Run Command action while another one still runs there.
        "execution is in progress",
    ]
        .iter()
        .any(|p| text.contains(p))
}

/// What a change that Microsoft Graph did not answer says while Graph still
/// answers other requests. It does not read as a lost network, so the run
/// goes on past this step.
fn no_answer(kind: &str) -> String {
    format!("Microsoft Graph did not answer this change ({kind}), though it answers other requests. It may have been done anyway: choose Continue hydrating, and the app checks what exists before it makes anything.")
}

/// Whether a request can be sent again after a lost answer or a server error
/// without risk of making a second object. POST creates, except the queries
/// that only read.
fn safe_to_resend(method: Method, url: &str) -> bool {
    method != Method::Post || ["/providers/Microsoft.ResourceGraph/resources", "/providers/Microsoft.CostManagement/query", "/runHuntingQuery", "/getByIds", "/checkMemberGroups", "/getMemberObjects"].iter().any(|p| url.contains(p))
}

#[cfg(test)]
/// Scripted fake used by unit tests. Each expectation matches a method and a
/// URL substring, in order, and returns a canned response.
pub struct FakeApi {
    script: Mutex<VecDeque<(Method, String, ApiResponse)>>,
    pub calls: Mutex<Vec<(Method, String, Option<Value>)>>,
    /// Answer every unscripted call with 404 instead of failing the test.
    lenient: bool,
    /// The permissions the token carries, once a test names one.
    granted: Mutex<Vec<&'static str>>,
}

#[cfg(test)]
impl FakeApi {
    pub fn new() -> Self {
        Self { script: Mutex::new(VecDeque::new()), calls: Mutex::new(Vec::new()), lenient: false, granted: Mutex::new(Vec::new()) }
    }

    /// The token carries `scope` (and only the scopes named this way).
    pub fn grant(&self, scope: &'static str) -> &Self {
        self.granted.lock().unwrap().push(scope);
        self
    }

    /// A fake for calls made in any order: everything is "not found".
    pub fn lenient() -> Self {
        Self { lenient: true, ..Self::new() }
    }

    pub fn expect(&self, method: Method, url_contains: &str, status: u16, body: Value) -> &Self {
        self.script
            .lock()
            .unwrap()
            .push_back((method, url_contains.to_owned(), ApiResponse { status, body, ..Default::default() }));
        self
    }

    /// Azure accepts the call (202) and says to follow it at `follow`.
    pub fn expect_accepted(&self, method: Method, url_contains: &str, follow: &str) -> &Self {
        self.script
            .lock()
            .unwrap()
            .push_back((method, url_contains.to_owned(), ApiResponse { status: 202, body: Value::Null, follow: Some(follow.to_owned()), ..Default::default() }));
        self
    }

    pub fn remaining(&self) -> usize {
        self.script.lock().unwrap().len()
    }

    pub fn calls_matching(&self, method: Method, url_contains: &str) -> Vec<Option<Value>> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, u, _)| *m == method && u.contains(url_contains))
            .map(|(_, _, b)| b.clone())
            .collect()
    }
}

#[cfg(test)]
impl Default for FakeApi {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[async_trait]
impl Api for FakeApi {
    async fn has_scope(&self, scope: &'static str) -> Option<bool> {
        let granted = self.granted.lock().unwrap();
        (!granted.is_empty()).then(|| granted.contains(&scope))
    }

    async fn send(&self, method: Method, url: &str, body: Option<Value>) -> Result<ApiResponse, ApiError> {
        self.calls.lock().unwrap().push((method, url.to_owned(), body));
        let mut script = self.script.lock().unwrap();
        if self.lenient {
            // Answers a scripted call by its URL, in any order; anything else is not there (404).
            let position = script.iter().position(|(m, fragment, _)| *m == method && url.contains(fragment.as_str()));
            return Ok(position.and_then(|i| script.remove(i)).map(|(_, _, r)| r).unwrap_or(ApiResponse { status: 404, body: Value::Null, ..Default::default() }));
        }
        let Some((expected_method, fragment, response)) = script.pop_front() else {
            panic!("unexpected call: {} {url}", method.as_str());
        };
        assert_eq!(expected_method, method, "method mismatch for {url} (expected fragment {fragment})");
        assert!(url.contains(&fragment), "expected URL containing {fragment}, got {url}");
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_throttled_answer_is_said_once_and_ends_each_sentence_once() {
        let answer = ApiResponse { status: 429, body: json!({ "error": { "code": "429", "message": "Too many requests. Please retry." } }), ..Default::default() };
        let said = classify(Method::Post, &format!("{ARM}/x/query"), answer).unwrap_err().to_string();
        assert_eq!(said, format!("POST /x/query returned 429: Too many requests. Please retry. {THROTTLED_ADVICE}"));
    }

    #[test]
    fn an_intune_refusal_names_the_token_but_never_shows_it() {
        use base64::Engine;
        let claims = json!({"appid": "app-1", "tid": "t-1", "upn": "admin@contoso.onmicrosoft.com", "scp": "User.Read DeviceManagementConfiguration.ReadWrite.All"});
        let body = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string());
        let token = format!("eyJhbGciOiJub25lIn0.{body}.secret-signature");
        let summary = token_summary(&token);
        assert!(summary.contains("app app-1") && summary.contains("admin@contoso.onmicrosoft.com") && summary.contains("tenant t-1"), "{summary}");
        assert!(summary.contains("lacks DeviceManagementScripts.ReadWrite.All (2 permissions in all)"), "{summary}");
        assert!(!summary.contains("secret-signature") && !summary.contains(&body));
        assert!(app_not_authorized(403, r#"{"error":{"message":"{"Message": "Application is not authorized to perform this operation."}"}}"#));
        assert!(!app_not_authorized(403, "Insufficient privileges"));
        assert!(!app_not_authorized(200, "Application is not authorized"));
        let teams = r#"{"error":{"code":"Forbidden","message":"Missing scope permissions on the request. API requires one of 'AppCatalog.ReadWrite.All, Directory.ReadWrite.All'. Scopes on the request 'User.Read'"}}"#;
        assert!(missing_scope(403, teams));
        assert!(!missing_scope(403, "Insufficient privileges to complete the operation."));
        assert!(!missing_scope(401, teams));
    }

    #[test]
    fn long_azure_messages_end_on_a_whole_word() {
        let sku = "The requested VM size for resource 'Following SKUs have failed for Capacity Restrictions: Standard_B2ats_v2' is currently not available in location 'eastus2'. Please try another size or deploy to a different location or different zone. See https://aka.ms/azureskunotavailable for details.";
        // The whole of Azure's usual size message fits.
        let body = json!({"error": {"code": "InvalidTemplateDeployment", "message": "The template deployment is not valid.", "details": [{"code": "SkuNotAvailable", "message": sku}]}});
        assert!(error_message(&body).ends_with("for details."), "{}", error_message(&body));
        let long = "word ".repeat(200);
        let cut = clip(&long, 50);
        assert!(cut.ends_with("word…") && cut.chars().count() <= 51, "{cut}");
        assert_eq!(clip("short", 50), "short");
    }

    #[tokio::test]
    async fn errors_are_classified_and_summarised() {
        let api = FakeApi::new();
        api.expect(Method::Get, "/a", 403, json!({"error": {"code": "Authorization_RequestDenied", "message": "Insufficient privileges"}}))
            .expect(Method::Get, "/b", 404, json!({}))
            .expect(Method::Delete, "/c", 404, json!({}));
        assert!(matches!(api.get("https://graph.microsoft.com/v1.0/a").await, Err(ApiError::Permission(m)) if m.contains("Insufficient privileges")));
        assert_eq!(api.get_opt("https://graph.microsoft.com/v1.0/b").await.unwrap(), None);
        assert!(api.delete("https://graph.microsoft.com/v1.0/c").await.is_ok());
    }

    /// A proxy or firewall on the network that answers with its own 404
    /// page says nothing about the object: it is neither "not there" for a
    /// read nor "already deleted" for a delete.
    #[tokio::test]
    async fn a_404_page_from_the_network_is_not_read_as_gone() {
        let page = json!({"error": {"code": NOT_FROM_MICROSOFT, "message": "The answer came from this network, not from Microsoft."}});
        let api = FakeApi::new();
        api.expect(Method::Get, "/resourceGroups/rg", 404, page.clone()).expect(Method::Delete, "/resourceGroups/rg", 404, page);
        let read = api.get_opt("https://management.azure.com/subscriptions/s/resourceGroups/rg").await.unwrap_err();
        assert!(matches!(&read, ApiError::Failed(m) if m.contains("from this network")), "{read:?}");
        let deleted = api.delete("https://management.azure.com/subscriptions/s/resourceGroups/rg").await.unwrap_err();
        assert!(matches!(&deleted, ApiError::Failed(m) if m.contains("from this network")), "{deleted:?}");
        // Microsoft's own 404 still is.
        api.expect(Method::Get, "/resourceGroups/rg", 404, json!({"error": {"code": "ResourceGroupNotFound"}})).expect(Method::Delete, "/resourceGroups/rg", 404, json!(null));
        assert_eq!(api.get_opt("https://management.azure.com/subscriptions/s/resourceGroups/rg").await.unwrap(), None);
        api.delete("https://management.azure.com/subscriptions/s/resourceGroups/rg").await.unwrap();
    }

    /// Microsoft withdrew the address itself: nothing is known about the
    /// object. An id it does not know is an object that is gone.
    #[tokio::test]
    async fn an_address_microsoft_no_longer_knows_is_not_read_as_gone() {
        let says = |segment: &str| json!({"error": {"code": "BadRequest", "message": format!("Resource not found for the segment '{segment}'.")}});
        let url = "https://graph.microsoft.com/beta/networkAccess/x";
        let api = FakeApi::new();
        api.expect(Method::Get, "/x", 404, says("networkAccess")).expect(Method::Delete, "/x", 404, says("microsoft.graph.networkaccess")).expect(Method::Get, "/x", 404, says("0f5c-1"));
        assert!(matches!(api.get_opt(url).await, Err(ApiError::Failed(_))));
        assert!(matches!(api.delete(url).await, Err(ApiError::Failed(_))));
        assert_eq!(api.get_opt(url).await.unwrap(), None);
        api.expect(Method::Get, "/x", 404, json!({"error": {"code": "InvalidResourceType", "message": "The resource type could not be found for api version 'y'."}}));
        assert!(api.get_opt(url).await.is_err());
    }

    /// Sign-in that never answers.
    struct NoTokens;

    #[async_trait]
    impl TokenSource for NoTokens {
        async fn token(&self, _: Audience) -> Result<String, ApiError> {
            std::future::pending().await
        }
        async fn renew(&self, _: Audience, _: &str) -> Result<String, ApiError> {
            std::future::pending().await
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_stops_waiting_for_everything_it_asked() {
        let api = HttpApi::new(reqwest::Client::new(), std::sync::Arc::new(NoTokens), "").for_a_page(PAGE_PATIENCE);
        let started = tokio::time::Instant::now();
        for _ in 0..3 {
            let error = api.get("https://graph.microsoft.com/v1.0/me").await.unwrap_err();
            assert_eq!(error.to_string(), NO_ANSWER);
        }
        // The limit is for the page, not for each request.
        assert_eq!(started.elapsed(), PAGE_PATIENCE);
    }

    #[tokio::test]
    async fn a_list_that_goes_on_elsewhere_is_not_read_as_complete() {
        let api = FakeApi::new();
        api.expect(Method::Get, "/v1.0/groups", 200, json!({"value": [{"id": "1"}], "@odata.nextLink": "https://graph.microsoft.com:443/v1.0/more"}))
            .expect(Method::Get, "/v1.0/more", 200, json!({"value": [{"id": "2"}], "nextLink": ""}));
        assert_eq!(api.list("https://graph.microsoft.com/v1.0/groups").await.unwrap().len(), 2);
        // An answer without its list is not an empty one.
        api.expect(Method::Get, "/v1.0/groups", 200, json!({"groups": []}));
        assert_eq!(api.list("https://graph.microsoft.com/v1.0/groups").await.unwrap_err().to_string(), UNREADABLE_LIST);
        // A list with nothing in it, as EASM writes it. With a count it is no empty list.
        api.expect(Method::Get, "/v1.0/groups", 200, json!({"totalElements": 0, "value": null}));
        assert!(api.list("https://graph.microsoft.com/v1.0/groups").await.unwrap().is_empty());
        api.expect(Method::Get, "/v1.0/groups", 200, json!({"totalElements": 3, "value": null}));
        assert_eq!(api.list("https://graph.microsoft.com/v1.0/groups").await.unwrap_err().to_string(), UNREADABLE_LIST);
        // Nothing is asked of the other address: it would get the token.
        api.expect(Method::Get, "/v1.0/groups", 200, json!({"value": [{"id": "1"}], "@odata.nextLink": "https://elsewhere.example/more"}));
        assert!(api.list("https://graph.microsoft.com/v1.0/groups").await.unwrap_err().to_string().contains("could not read all of it"));
        assert_eq!(api.remaining(), 0);
    }

    #[tokio::test]
    async fn nested_arm_error_details_are_kept() {
        let api = FakeApi::new();
        api.expect(Method::Put, "/deployments/x", 400, json!({"error": {"code": "InvalidTemplateDeployment", "message": "See inner errors.", "details": [{"code": "SkuNotAvailable", "message": "Standard_D4s_v5 is not available in eastus2."}]}}));
        let error = api.call(Method::Put, "https://management.azure.com/deployments/x", None).await.unwrap_err();
        assert!(error.to_string().contains("SkuNotAvailable: Standard_D4s_v5"), "{error}");
    }

    #[test]
    fn an_mcp_answer_is_read_from_json_or_an_event_stream() {
        assert_eq!(mcp_answer("{\"result\":1}").unwrap()["result"], 1);
        let stream = "event: message\r\ndata: {\"method\":\"notifications/progress\"}\r\n\r\nevent: message\r\ndata: {\"id\":3,\"result\":{\"ok\":true}}\r\n\r\n";
        assert_eq!(mcp_answer(stream).unwrap()["result"]["ok"], true);
        assert!(mcp_answer("<html>").is_none());
    }

    #[test]
    fn tokens_only_go_to_known_audiences() {
        assert_eq!(audience_for("https://graph.microsoft.com/v1.0/me"), Some(Audience::Graph));
        assert_eq!(audience_for("https://management.azure.com/subscriptions"), Some(Audience::Arm));
        assert_eq!(audience_for("https://graph.microsoft.com.evil.test/x"), None);
        assert_eq!(audience_for("https://evil.test/https://graph.microsoft.com/"), None);
        assert_eq!(audience_for("https://aif-e7lab-x.services.ai.azure.com/api/projects/p/agents"), Some(Audience::Foundry));
        assert_eq!(audience_for("https://eastus.easm.defender.microsoft.com/subscriptions/s/resourceGroups/r/workspaces/w/assets"), Some(Audience::Easm));
        assert_eq!(audience_for("https://evil.example/eastus.easm.defender.microsoft.com/x"), None);
        assert_eq!(audience_for("https://a.b.easm.defender.microsoft.com/x"), None);
        assert_eq!(audience_for("https://eastus.easm.defender.microsoft.com"), None);
        assert_eq!(audience_for(PERCEPTION_MCP), Some(Audience::Perception));
        assert_eq!(audience_for("https://perception.microsoft.com/mcp/other"), None);
        assert_eq!(audience_for("https://perception.microsoft.com.evil.example/mcp"), None);
        assert_eq!(audience_for("https://a.b.services.ai.azure.com/x"), None);
        assert_eq!(audience_for("https://x.services.ai.azure.com.evil.test/x"), None);
        assert_eq!(audience_for("https://evil.test/x.services.ai.azure.com/"), None);
    }
}

#[cfg(test)]
mod resend_tests {
    use super::*;

    /// Microsoft and the network between, as a test says: one entry for each send.
    struct Scripted(Mutex<VecDeque<Result<RawAnswer, Lost>>>, Mutex<usize>);

    #[async_trait]
    impl Wire for std::sync::Arc<Scripted> {
        async fn answer(&self, _: Method, url: &str, _: Option<&Value>, _: Audience, _: &str) -> Result<RawAnswer, Lost> {
            if url.contains("/organization?") {
                return says(200, "{}");
            }
            *self.1.lock().unwrap() += 1;
            self.0.lock().unwrap().pop_front().unwrap_or(Err(Lost::NoConnection))
        }
    }

    #[test]
    fn azures_word_on_a_version_it_takes_away_is_logged_once() {
        let url = "https://management.azure.com/subscriptions/s/providers/Microsoft.Example/things?api-version=2001-01-01-preview";
        let said = first_deprecation(url, "Retires on 2027-06-30").unwrap();
        assert!(said.contains("2001-01-01-preview of Microsoft.Example") && said.contains("2027-06-30"), "{said}");
        assert_eq!(first_deprecation(url, "Retires on 2027-06-30"), None);
    }

    fn says(status: u16, text: &str) -> Result<RawAnswer, Lost> {
        Ok(RawAnswer { status, text: text.into(), request_id: "r".into(), ..RawAnswer::default() })
    }

    /// The signed-in session, until a renewal finds it ended.
    struct Tokens(bool);

    #[async_trait]
    impl TokenSource for Tokens {
        async fn token(&self, _: Audience) -> Result<String, ApiError> {
            Ok("token".into())
        }
        async fn renew(&self, _: Audience, _: &str) -> Result<String, ApiError> {
            if self.0 { Ok("fresh".into()) } else { Err(ApiError::SignedOut("Microsoft asks you to sign in again for Microsoft Graph.".into())) }
        }
    }

    /// A claims challenge: the renewal gets what Microsoft asked for, once;
    /// after that only a browser sign-in helps, and nothing more is sent.
    #[tokio::test(start_paused = true)]
    async fn a_claims_challenge_is_answered_once_by_a_renewal_and_then_by_the_browser() {
        struct Asked(Mutex<Vec<(String, bool)>>);
        #[async_trait]
        impl TokenSource for Asked {
            async fn token(&self, _: Audience) -> Result<String, ApiError> {
                Ok("token".into())
            }
            async fn answer_challenge(&self, _: Audience, _: &str, claims: &str, again: bool) -> Result<String, ApiError> {
                self.0.lock().unwrap().push((claims.into(), again));
                if again { Err(ApiError::SignedOut("Sign in.".into())) } else { Ok("fresh".into()) }
            }
        }
        let asks = || Ok(RawAnswer { status: 401, claims: Some("{\"c\":1}".into()), ..RawAnswer::default() });
        for (script, sent, times) in [(vec![asks(), says(200, "{}")], 2, 1), (vec![asks(), asks(), says(200, "{}")], 2, 2)] {
            let wire = std::sync::Arc::new(Scripted(Mutex::new(script.into()), Mutex::new(0)));
            let tokens = std::sync::Arc::new(Asked(Mutex::default()));
            let answer = HttpApi::over(Box::new(wire.clone()), tokens.clone(), "").call(Method::Put, &format!("{ARM}/x"), None).await;
            let asked = tokens.0.lock().unwrap().clone();
            assert_eq!((*wire.1.lock().unwrap(), asked.len()), (sent, times));
            assert!(asked.iter().enumerate().all(|(n, (claims, again))| claims == "{\"c\":1}" && *again == (n == 1)));
            assert_eq!(answer.is_ok(), times == 1);
        }
        // As Microsoft's header carries them.
        let header = r#"Bearer realm="", authorization_uri="https://login.microsoftonline.com/common/oauth2/authorize", error="insufficient_claims", claims="eyJhY2Nlc3NfdG9rZW4iOnsiYWNycyI6eyJlc3NlbnRpYWwiOnRydWUsInZhbHVlIjoicDEifX19""#;
        assert_eq!(crate::wire::challenge_claims(header).as_deref(), Some(r#"{"access_token":{"acrs":{"essential":true,"value":"p1"}}}"#));
        assert_eq!(crate::wire::challenge_claims(r#"Bearer claims="bm90IGpzb24=""#), None);
        assert_eq!(crate::wire::challenge_claims("Bearer error=\"invalid_token\""), None);
    }

    /// Sends one request over the script: its outcome, and how often it was sent.
    async fn over(script: Vec<Result<RawAnswer, Lost>>, renews: bool, method: Method, path: &str) -> (Result<Value, ApiError>, usize) {
        let wire = std::sync::Arc::new(Scripted(Mutex::new(script.into()), Mutex::new(0)));
        let api = HttpApi::over(Box::new(wire.clone()), std::sync::Arc::new(Tokens(renews)), "");
        let outcome = api.call(method, &format!("{GRAPH}/{path}"), None).await;
        let sent = *wire.1.lock().unwrap();
        (outcome, sent)
    }

    #[tokio::test(start_paused = true)]
    async fn a_lost_network_and_a_busy_microsoft_are_each_waited_out() {
        // Throttled five times, then the network drops for a moment: the
        // waits for the network are all still there.
        let mut script: Vec<_> = (0..5).map(|_| says(429, "")).collect();
        script.extend([Err(Lost::Broken), Err(Lost::NoConnection), says(200, r#"{"id":"1"}"#)]);
        let (read, sent) = over(script, true, Method::Get, "v1.0/groups").await;
        assert_eq!((read.unwrap()["id"].as_str(), sent), (Some("1"), 8));
        // An answer cut off on its way is asked for again, unless that would create twice.
        let (read, sent) = over(vec![Err(Lost::CutOff), says(200, "{}")], true, Method::Get, "v1.0/groups").await;
        assert!(read.is_ok() && sent == 2);
        let (made, sent) = over(vec![Err(Lost::CutOff)], true, Method::Post, "v1.0/groups").await;
        assert!(made.unwrap_err().to_string().contains("was cut off") && sent == 1);
        // A create without an answer fails its step, not the run, also after a busy answer.
        let busy = r#"{"error":{"code":"x","message":"concurrent requests"}}"#;
        let (made, sent) = over(vec![says(409, busy), Err(Lost::TimedOut)], true, Method::Post, "v1.0/users/u/assignLicense").await;
        let made = made.unwrap_err();
        assert!(sent == 2 && made.to_string().contains("did not answer this change") && !crate::engine::access_lost(&made.to_string()), "{made}");
        assert!(!made.definitely_refused());
    }

    #[tokio::test(start_paused = true)]
    async fn microsofts_own_wait_is_kept_in_full_and_a_long_one_ends_the_step() {
        let busy = |after| Ok(RawAnswer { status: 429, retry_after: Some(after), ..RawAnswer::default() });
        let started = tokio::time::Instant::now();
        let (read, sent) = over(vec![busy(300), says(200, "{}")], true, Method::Get, "v1.0/groups").await;
        let took = started.elapsed().as_secs();
        assert!(read.is_ok() && sent == 2 && (300..=305).contains(&took), "{took}");
        // Two long waits are past what one request waits.
        let started = tokio::time::Instant::now();
        let (read, sent) = over(vec![busy(400), busy(400)], true, Method::Post, "v1.0/groups").await;
        let error = read.unwrap_err();
        assert!(sent == 2 && started.elapsed().as_secs() <= 405 && !error.definitely_refused());
        let said = crate::engine::readable_message(&error.to_string());
        assert!(said.starts_with("Microsoft is limiting requests and asks the app to wait until ") && said.ends_with("the app checks what exists first."), "{said}");
        // No request is sent early, however long Microsoft asks for.
        let (_, sent) = over(vec![busy(u64::MAX / 2)], true, Method::Get, "v1.0/groups").await;
        assert_eq!(sent, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_change_that_may_have_been_made_is_never_a_definite_refusal() {
        let refused = || says(403, r#"{"error":{"code":"Forbidden","message":"no"}}"#);
        let (alone, _) = over(vec![refused()], true, Method::Patch, "beta/x").await;
        assert!(alone.unwrap_err().definitely_refused());
        for earlier in [Err(Lost::TimedOut), says(503, "")] {
            let (after, sent) = over(vec![earlier.clone(), refused()], true, Method::Patch, "beta/x").await;
            let after = after.unwrap_err();
            assert!(sent == 2 && after.status() == Some(403) && !after.definitely_refused(), "{after}");
            // The sign-in ended before the second try: the first may still have worked.
            let (after, _) = over(vec![earlier, says(401, "")], false, Method::Patch, "beta/x").await;
            assert!(!after.unwrap_err().definitely_refused());
        }
        // Without a connection nothing was sent, and a read changes nothing.
        let (after, _) = over(vec![Err(Lost::NoConnection), refused()], true, Method::Patch, "beta/x").await;
        assert!(after.unwrap_err().definitely_refused());
        let (after, _) = over(vec![Err(Lost::TimedOut), refused()], true, Method::Get, "beta/x").await;
        assert!(after.unwrap_err().definitely_refused());
    }

    #[test]
    fn only_requests_that_cannot_create_twice_are_sent_again() {
        assert!(safe_to_resend(Method::Get, "https://graph.microsoft.com/v1.0/groups"));
        // A change Graph did not answer, while Graph answers reads, stops only its step.
        assert!(!crate::engine::access_lost(&no_answer("timed out")));
        assert!(crate::engine::access_lost(&format!("Microsoft could not be reached (timed out) at {GRAPH}. Check the network.")));
        assert!(safe_to_resend(Method::Put, "https://management.azure.com/x"));
        assert!(!safe_to_resend(Method::Post, "https://graph.microsoft.com/v1.0/groups"));
        assert!(safe_to_resend(Method::Post, "https://management.azure.com/providers/Microsoft.ResourceGraph/resources?api-version=2022-10-01"));
        assert_eq!(crate::wire::retry_after_seconds("7"), Some(7));
        assert!(crate::wire::retry_after_seconds("Wed, 21 Oct 2099 07:28:00 GMT").is_some_and(|s| s > 60));
        assert_eq!(crate::wire::retry_after_seconds("soon"), None);
    }

    #[test]
    fn a_busy_tenant_is_waited_out_and_a_real_conflict_is_not() {
        let licensing = r#"{"error":{"code":"Request_BadRequest","message":"Error due to concurrent requests being made to the tenant. Please wait briefly and retry."}}"#;
        let azure = r#"{"error":{"code":"AnotherOperationInProgress","message":"Another operation on this or dependent resource is in progress."}}"#;
        let exists = r#"{"error":{"code":"RoleAssignmentExists","message":"The role assignment already exists."}}"#;
        let duplicate = r#"{"error":{"code":"Request_BadRequest","message":"Another object with the same value for property userPrincipalName already exists."}}"#;
        let run_command = r#"{"error":{"code":"Conflict","message":"Run command extension execution is in progress. Please wait for completion before invoking a run command."}}"#;
        assert!(busy_conflict(409, licensing) && busy_conflict(409, azure) && busy_conflict(409, run_command));
        assert!(!busy_conflict(409, exists) && !busy_conflict(409, duplicate) && !busy_conflict(400, licensing));
        let assign = "https://graph.microsoft.com/v1.0/users/u/assignLicense";
        // Refused, so nothing was made: a POST is sent again too, about two minutes in all.
        let waits: Vec<u64> = (1..10).map_while(|n| retry_wait(Method::Post, assign, 409, licensing, None, n)).collect();
        assert_eq!(waits, vec![2, 4, 8, 16, 32, 60]);
        assert_eq!(retry_wait(Method::Post, assign, 409, licensing, Some(5), 1), Some(5), "Microsoft's own wait first");
        assert_eq!(retry_wait(Method::Put, "https://management.azure.com/x", 409, exists, None, 1), None);
        assert_eq!(retry_wait(Method::Get, assign, 429, "", None, 6), Some(60), "throttling gets as long");
        assert_eq!(retry_wait(Method::Post, assign, 429, "Disco group 'x' was run 157 minutes ago. Please wait 563 more minutes.", None, 1), None, "hours are not a pause");
        let copy = "https://management.azure.com/subscriptions/s/providers/Microsoft.ContainerRegistry/locations/EASTUS2/operationResults/registries-1?api-version=2023-07-01";
        assert_eq!(retry_wait(Method::Get, copy, 429, "An error occurred when getting manifest. StatusCode: 429", None, 1), None, "another registry is asked instead");
        // A server error on a create may have created: never sent again.
        assert_eq!(retry_wait(Method::Post, "https://graph.microsoft.com/v1.0/groups", 503, "", None, 1), None);
        assert_eq!(retry_wait(Method::Get, "https://graph.microsoft.com/v1.0/groups", 503, "", None, 4), Some(16));
        assert_eq!(retry_wait(Method::Get, "https://graph.microsoft.com/v1.0/groups", 503, "", None, 5), None);
        let failed = classify(Method::Post, assign, ApiResponse { status: 409, body: serde_json::from_str(licensing).unwrap(), ..Default::default() }).unwrap_err();
        assert!(failed.to_string().contains("then run it again") && !failed.definitely_refused(), "{failed}");
        let foundry = r#"{"error":{"code":"RequestConflict","message":"Cannot modify resource with id 'x' because the resource entity provisioning state is not terminal. Please wait for the provisioning state to become terminal and then retry the request."}}"#;
        assert!(busy_conflict(409, foundry));
        // Foundry's agent left from an earlier project: retrying cannot help.
        let left_behind = r#"{"error":{"code":"conflict","message":"The project workspace identity changed during version creation. Read the current agent and retry."}}"#;
        assert!(!busy_conflict(409, left_behind));
        let summary = crate::engine::summarize_error(&failed.to_string());
        assert_eq!(summary, "Microsoft answered 409 because it was still busy with other changes in this tenant, after the app tried again for a few minutes: wait a few minutes, then choose Continue hydrating.");
        // Busy wording only in the code, as the retry saw it: the same advice.
        let coded = classify(Method::Put, "https://management.azure.com/x", ApiResponse { status: 409, body: serde_json::json!({"error": {"code": "AnotherOperationInProgress"}}), ..Default::default() }).unwrap_err();
        assert_eq!(crate::engine::summarize_error(&coded.to_string()), summary);
    }
}
