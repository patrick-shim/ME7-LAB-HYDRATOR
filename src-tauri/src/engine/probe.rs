//! What a web app answers at its address, seen from this computer.

/// Whose DNS answers for the host name.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dns {
    ThisComputer,
    /// Public DNS, past this computer's own, which may keep an old answer
    /// (such as "no such name" for a name made a moment ago).
    Public,
}

/// How a reason starts when something answered, only not the app.
pub const ANSWERED: &str = "answered ";

/// The answer of `https://{host}{path}` as its status and body, waiting at
/// most `seconds`. Redirects are not followed: only the address itself counts.
#[cfg(not(test))]
pub async fn get(host: &str, path: &str, seconds: u64, dns: Dns) -> Result<(reqwest::StatusCode, String), String> {
    let mut client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(seconds)).redirect(reqwest::redirect::Policy::none());
    if dns == Dns::Public {
        let answer = super::dns::resolve(host, "A").await.ok_or("public DNS could not be asked")?;
        let address: std::net::IpAddr = answer.addresses.iter().find_map(|a| a.parse().ok()).ok_or("public DNS has no address for it")?;
        client = client.resolve(host, std::net::SocketAddr::new(address, 443));
    }
    let unreached = |e: reqwest::Error| format!("could not reach it ({})", chain(&e));
    let reply = client.build().map_err(|e| e.to_string())?.get(format!("https://{host}{path}")).send().await.map_err(unreached)?;
    Ok((reply.status(), reply.text().await.map_err(unreached)?))
}

/// An error with its causes: a refused certificate shows only in a cause.
#[cfg(not(test))]
fn chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}
