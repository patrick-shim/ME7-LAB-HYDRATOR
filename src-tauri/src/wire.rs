//! One request to Microsoft as it goes over the network: sent once, its
//! answer read whole. When to send it again is [`crate::api::HttpApi`]'s to
//! decide; tests give it a wire of their own.

use crate::api::{Audience, Method, MCP_VERSION};
use async_trait::async_trait;
use serde_json::Value;

/// Why a request has no answer that can be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lost {
    /// No connection was made, so the request never left this computer. A
    /// connection that timed out is one of these: the address does not answer.
    NoConnection,
    TimedOut,
    Broken,
    /// A success of which only a part arrived. Read as an empty answer, a new
    /// object's id would be lost.
    CutOff,
}

impl Lost {
    /// Microsoft may have the request, and may have done what it asks.
    pub fn may_have_arrived(self) -> bool {
        self != Lost::NoConnection
    }

    pub fn kind(self) -> &'static str {
        match self {
            Lost::NoConnection => "could not connect",
            Lost::TimedOut => "timed out",
            Lost::Broken => "network error",
            Lost::CutOff => "the answer was cut off",
        }
    }
}

impl From<reqwest::Error> for Lost {
    fn from(error: reqwest::Error) -> Self {
        if error.is_connect() {
            Lost::NoConnection
        } else if error.is_timeout() {
            Lost::TimedOut
        } else {
            Lost::Broken
        }
    }
}

/// Microsoft's answer as it came: its body still a text.
#[derive(Clone, Debug, Default)]
pub struct RawAnswer {
    pub status: u16,
    /// Where a long-running operation is followed (202 only).
    pub follow: Option<String>,
    /// How many seconds Microsoft asks to wait.
    pub retry_after: Option<u64>,
    pub request_id: String,
    /// What a new token has to carry, as JSON, when Microsoft refused this
    /// one for lack of it (a claims challenge).
    pub claims: Option<String>,
    /// What Azure says of an API version it is about to take away
    /// (`azure-deprecating`).
    pub deprecating: Option<String>,
    pub text: String,
}

#[async_trait]
pub trait Wire: Send + Sync {
    /// Sends the request once and reads the whole answer.
    async fn answer(&self, method: Method, url: &str, body: Option<&Value>, audience: Audience, token: &str) -> Result<RawAnswer, Lost>;
}

pub struct HttpWire {
    client: reqwest::Client,
    /// The session Perception's MCP server gave this client, if it keeps one:
    /// every later request carries it.
    mcp_session: std::sync::Mutex<Option<String>>,
}

impl HttpWire {
    pub fn new(client: reqwest::Client) -> Self {
        Self { client, mcp_session: Default::default() }
    }

    fn request(&self, method: Method, url: &str, body: Option<&Value>, audience: Audience, token: &str) -> reqwest::RequestBuilder {
        let mut request = match method {
            Method::Get => self.client.get(url),
            Method::Post => self.client.post(url),
            Method::Put => self.client.put(url),
            Method::Patch => self.client.patch(url),
            Method::Delete => self.client.delete(url),
        }
        .bearer_auth(token);
        if audience == Audience::Perception {
            request = request.header("Accept", "application/json, text/event-stream").header("MCP-Protocol-Version", MCP_VERSION);
            if let Some(id) = self.mcp_session.lock().ok().and_then(|s| s.clone()) {
                request = request.header("Mcp-Session-Id", id);
            }
        }
        match body {
            Some(body) => request.json(body),
            None if matches!(method, Method::Post | Method::Put) => request.header("Content-Length", "0"),
            None => request,
        }
    }
}

#[async_trait]
impl Wire for HttpWire {
    async fn answer(&self, method: Method, url: &str, body: Option<&Value>, audience: Audience, token: &str) -> Result<RawAnswer, Lost> {
        let response = self.request(method, url, body, audience, token).send().await?;
        let status = response.status().as_u16();
        let header = |names: &[&str]| names.iter().find_map(|name| response.headers().get(*name).and_then(|v| v.to_str().ok()).map(str::to_owned));
        if audience == Audience::Perception {
            if let (Some(id), Ok(mut kept)) = (header(&["mcp-session-id"]), self.mcp_session.lock()) {
                *kept = Some(id);
            }
        }
        let follow = if status == 202 { header(&["azure-asyncoperation", "location"]) } else { None };
        // Cost Management names its wait in its own header.
        let retry_after = ["retry-after", "x-ms-ratelimit-microsoft.consumption-retry-after"].iter().find_map(|name| header(&[*name]).as_deref().and_then(retry_after_seconds));
        let request_id = header(&["request-id", "x-ms-request-id", "x-ms-correlation-request-id"]).unwrap_or_default();
        let deprecating = header(&["azure-deprecating"]);
        let claims = if matches!(status, 401 | 403) {
            response.headers().get_all("www-authenticate").iter().filter_map(|v| v.to_str().ok()).find_map(challenge_claims)
        } else {
            None
        };
        let text = match response.text().await {
            Ok(text) => text,
            Err(_) if (200..300).contains(&status) => return Err(Lost::CutOff),
            Err(_) => String::new(),
        };
        Ok(RawAnswer { status, follow, retry_after, request_id, claims, deprecating, text })
    }
}

/// The claims in a WWW-Authenticate header, decoded: `Bearer ...,
/// error="insufficient_claims", claims="<base64 of JSON>"`.
pub(crate) fn challenge_claims(header: &str) -> Option<String> {
    use base64::Engine;
    let (_, rest) = header.split_once("claims=\"")?;
    let coded = rest.split('"').next()?.trim_end_matches('=');
    let url_safe = coded.replace('+', "-").replace('/', "_");
    let text = String::from_utf8(base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(url_safe).ok()?).ok()?;
    serde_json::from_str::<Value>(&text).ok().filter(Value::is_object).map(|_| text)
}

/// Retry-After as seconds, given as a number or as an HTTP date.
pub(crate) fn retry_after_seconds(value: &str) -> Option<u64> {
    let value = value.trim();
    value.parse::<u64>().ok().or_else(|| {
        let at = chrono::DateTime::parse_from_rfc2822(value).ok()?;
        Some((at.timestamp() - chrono::Utc::now().timestamp()).max(1) as u64)
    })
}
