//! The DNS records a lab asks for: the rows the window shows, what public DNS
//! has now (asked over HTTPS, past this computer's own DNS), and the CAA
//! records that decide who may issue a certificate.

use super::arm::text;
use serde::Serialize;
use serde_json::Value;

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RecordStatus {
    /// Public DNS has the record with the right value.
    Found,
    /// Public DNS has no such record yet.
    Missing,
    /// Public DNS has the record with another value.
    Wrong,
    /// The name answers with addresses instead of a CNAME (Cloudflare's proxy, or an A record).
    Addresses,
    /// Public DNS could not be asked from this network.
    Unchecked,
    /// Nothing to check yet: the value is not known, or the record is optional and not entered.
    Waiting,
}

/// One DNS record the person adds at their own DNS provider.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DnsRecord {
    /// CNAME, TXT, CAA or NS.
    pub kind: &'static str,
    /// The name as most DNS providers want it, relative to the domain.
    pub name: String,
    /// The full name.
    pub fqdn: String,
    /// The value to enter; empty until it is known.
    pub value: String,
    /// Needed before the host name can be connected.
    pub required: bool,
    pub status: RecordStatus,
    /// What public DNS has now, when it differs.
    pub seen: Vec<String>,
    /// What to do, in plain words.
    pub note: String,
}

/// Plain words for a record's status.
pub fn note(record: &DnsRecord) -> String {
    let perception = record.name.starts_with("_msft-verify.");
    if record.kind == "CAA" {
        let allowed: Vec<&str> = record.seen.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
        let who = if allowed.is_empty() { "no certificate authority".to_owned() } else { allowed.join(", ") };
        return format!(
            "Your domain's CAA records let only {who} issue certificates, and Azure's free certificate comes from DigiCert. Add one more CAA record and keep the ones you have: name {}, flags 0, tag issue (Cloudflare calls it \"Only allow specific hostnames\"), value digicert.com.",
            record.name
        );
    }
    match record.status {
        RecordStatus::Found if perception && record.value.is_empty() => "A TXT record is there. Paste Perception's token to check its value.".into(),
        RecordStatus::Found => "Found.".into(),
        RecordStatus::Missing => "Not found yet. Add it at your DNS provider; a new record usually shows here within a minute or two.".into(),
        RecordStatus::Wrong if record.kind == "CNAME" => format!(
            "Points at {} now, not at Juice Shop. At your DNS provider, edit this CNAME and replace its value with the one shown (leave a proxy or CDN off).",
            record.seen.join(", ")
        ),
        RecordStatus::Wrong if record.kind == "NS" => format!(
            "This name already belongs to another DNS zone, at {}. If something of yours uses that zone, choose another name for the vulnerable web apps in Lab options. If it is left over from an earlier lab, replace its NS records with the ones shown.",
            record.seen.join(", ")
        ),
        RecordStatus::Wrong => format!("Has {} now. At your DNS provider, change its value to the one shown.", record.seen.join(", ")),
        RecordStatus::Addresses => "The name answers with addresses instead of a CNAME. If your provider has a proxy or CDN on for it, turn that off (in Cloudflare: Proxy status DNS only); otherwise delete the A record and add this CNAME.".into(),
        RecordStatus::Unchecked if record.kind == "NS" => "Couldn't ask public DNS from this network. This step is done once a network that lets the app reach cloudflare-dns.com or dns.google shows the record.".into(),
        RecordStatus::Unchecked => "Couldn't ask public DNS from this network. Azure's own check still decides when the host name can be connected.".into(),
        RecordStatus::Waiting if record.name.starts_with("_dnsauth.") => "Shown once Front Door is ready.".into(),
        RecordStatus::Waiting if record.kind == "CNAME" || record.name.starts_with("asuid.") => "Shown once Juice Shop runs.".into(),
        RecordStatus::Waiting => "Optional here: in Perception > Approved targets, add the host name and copy its token, then give it to the app.".into(),
    }
}

/// What public DNS answered for one name: CNAME targets, addresses and TXT values.
#[derive(Debug, Default, PartialEq)]
pub struct Answer {
    pub cnames: Vec<String>,
    pub addresses: Vec<String>,
    pub texts: Vec<String>,
    /// CAA records as text, such as `0 issue "digicert.com"`.
    pub caa: Vec<String>,
    pub name_servers: Vec<String>,
}

/// Reads a DNS-over-HTTPS JSON answer (Cloudflare and Google use the same form).
pub fn parse_answer(body: &Value) -> Answer {
    let mut answer = Answer::default();
    for record in body.pointer("/Answer").and_then(Value::as_array).into_iter().flatten() {
        let data = text(record, "/data");
        match record.get("type").and_then(Value::as_u64) {
            Some(5) => answer.cnames.push(data.trim_end_matches('.').to_ascii_lowercase()),
            Some(1) | Some(28) => answer.addresses.push(data),
            // A TXT value can come as several quoted strings that make one value.
            Some(16) => answer.texts.push(data.split('"').enumerate().filter(|(i, _)| i % 2 == 1).map(|(_, s)| s).collect::<String>().trim().to_owned()),
            Some(2) => answer.name_servers.push(data.trim_end_matches('.').to_ascii_lowercase()),
            Some(257) => answer.caa.push(data.trim().to_owned()),
            _ => {}
        }
    }
    answer
}

/// The status of one record from what public DNS answered (`None`: DNS could not be asked).
pub fn judge(record: &mut DnsRecord, answer: Option<&Answer>) {
    let perception = record.name.starts_with("_msft-verify.");
    record.seen.clear();
    record.status = match answer {
        _ if record.value.is_empty() && !perception => RecordStatus::Waiting,
        None => RecordStatus::Unchecked,
        Some(a) if record.kind == "NS" => {
            if a.name_servers.contains(&record.value) {
                RecordStatus::Found
            } else if a.name_servers.is_empty() {
                RecordStatus::Missing
            } else {
                record.seen = a.name_servers.clone();
                RecordStatus::Wrong
            }
        }
        Some(a) if record.kind == "CNAME" => {
            if a.cnames.iter().any(|c| c.eq_ignore_ascii_case(record.value.trim_end_matches('.'))) {
                RecordStatus::Found
            } else if !a.cnames.is_empty() {
                record.seen = a.cnames.clone();
                RecordStatus::Wrong
            } else if !a.addresses.is_empty() {
                record.seen = a.addresses.clone();
                RecordStatus::Addresses
            } else {
                RecordStatus::Missing
            }
        }
        Some(a) if record.value.is_empty() => if a.texts.is_empty() { RecordStatus::Waiting } else { RecordStatus::Found },
        Some(a) if a.texts.iter().any(|t| t == record.value.trim()) => RecordStatus::Found,
        Some(a) if !a.texts.is_empty() => {
            record.seen = a.texts.clone();
            RecordStatus::Wrong
        }
        Some(_) => RecordStatus::Missing,
    };
    record.note = note(record);
}

/// Asks public DNS over HTTPS: Cloudflare first, Google if Cloudflare can't be reached.
#[cfg(not(test))]
pub async fn resolve(name: &str, kind: &str) -> Option<Answer> {
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(4))
        .timeout(std::time::Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()?;
    for base in ["https://cloudflare-dns.com/dns-query", "https://dns.google/resolve"] {
        let reply = client.get(base).query(&[("name", name), ("type", kind)]).header("Accept", "application/dns-json").send().await;
        if let Ok(reply) = reply {
            if let Ok(body) = reply.json::<Value>().await {
                if body.get("Status").and_then(Value::as_u64).is_some() {
                    return Some(parse_answer(&body));
                }
            }
        }
    }
    None
}

/// Whether this computer finds an address for `host` that public DNS gives too.
#[cfg(not(test))]
pub async fn leads_to_public_address(host: &str) -> bool {
    let (Ok(here), Some(there)) = (tokio::net::lookup_host((host, 443)).await, resolve(host, "A").await) else { return false };
    here.into_iter().any(|a| there.addresses.contains(&a.ip().to_string()))
}

#[cfg(test)]
pub async fn leads_to_public_address(_host: &str) -> bool {
    false
}

#[cfg(test)]
pub async fn resolve(_name: &str, _kind: &str) -> Option<Answer> {
    None
}

/// The records with what public DNS shows for each, all asked at once so a
/// network that blocks public DNS costs seconds, not minutes.
pub async fn look_up(records: &mut [DnsRecord]) {
    // An address query shows a CNAME chain, or the addresses a proxy answers with.
    let answers = futures_util::future::join_all(records.iter().map(|r| resolve(&r.fqdn, match r.kind { "CNAME" => "A", "NS" => "NS", _ => "TXT" }))).await;
    for (record, answer) in records.iter_mut().zip(answers) {
        judge(record, answer.as_ref());
    }
}

/// The hosts public DNS says it has no address for. One that could not be
/// asked about is not among them.
pub async fn without_address(hosts: &[String]) -> Vec<String> {
    let answers = futures_util::future::join_all(hosts.iter().map(|host| resolve(host, "A"))).await;
    unanswered(hosts, &answers)
}

pub fn unanswered(hosts: &[String], answers: &[Option<Answer>]) -> Vec<String> {
    hosts.iter().zip(answers).filter(|(_, answer)| answer.as_ref().is_some_and(|a| a.addresses.is_empty())).map(|(host, _)| host.clone()).collect()
}

/// Certificate authority names in CAA records that let DigiCert issue.
/// Azure's free certificate comes from DigiCert.
const DIGICERT_CAA: &[&str] = &["digicert.com", "www.digicert.com", "digicert.ne.jp", "cybertrust.ne.jp", "geotrust.com", "rapidssl.com", "thawte.com", "symantec.com"];

/// The CAA record to add when a domain's CAA records leave DigiCert out.
pub const CAA_VALUE: &str = "0 issue \"digicert.com\"";

/// The authorities a CAA record set lets issue ordinary certificates: the
/// `issue` values (`0 issue "digicert.com"` gives digicert.com; an empty
/// value lets none issue).
pub fn caa_issuers(set: &[String]) -> Vec<String> {
    set.iter()
        .filter_map(|data| {
            let mut parts = data.trim().splitn(3, char::is_whitespace);
            let (_flags, tag, value) = (parts.next()?, parts.next()?, parts.next().unwrap_or(""));
            tag.eq_ignore_ascii_case("issue").then(|| value.trim().trim_matches('"').split(';').next().unwrap_or("").trim().to_ascii_lowercase())
        })
        .collect()
}

/// Whether a CAA record set keeps DigiCert from issuing: it names who may
/// issue, and DigiCert is not among them. A set with no `issue` record
/// limits nothing.
pub fn caa_blocks_digicert(set: &[String]) -> bool {
    let issuers = caa_issuers(set);
    !issuers.is_empty() && !issuers.iter().any(|i| DIGICERT_CAA.contains(&i.as_str()))
}

/// The names a certificate authority reads CAA records at, nearest first:
/// the host name, then each parent down to just above the top-level domain.
pub fn caa_names(host: &str) -> Vec<String> {
    let labels: Vec<&str> = host.split('.').collect();
    (0..labels.len().saturating_sub(1)).map(|i| labels[i..].join(".")).collect()
}

/// The row for a CAA record to add, from the CAA record sets found at each
/// name (nearest first): the first set found decides. None when nothing
/// keeps DigiCert from issuing.
pub fn caa_row(domain: &str, sets: &[(String, Vec<String>)]) -> Option<DnsRecord> {
    let (name, set) = sets.iter().find(|(_, set)| !set.is_empty())?;
    if !caa_blocks_digicert(set) {
        return None;
    }
    let relative = if name == domain {
        "@".to_owned()
    } else {
        name.strip_suffix(&format!(".{domain}")).map(str::to_owned).unwrap_or_else(|| name.clone())
    };
    let mut row = DnsRecord { kind: "CAA", name: relative, fqdn: name.clone(), value: CAA_VALUE.into(), required: true, status: RecordStatus::Missing, seen: caa_issuers(set), note: String::new() };
    row.note = note(&row);
    Some(row)
}

/// Reads the CAA records for `host` from public DNS, stopping at the first
/// name that has any. A network that can't ask public DNS shows no row:
/// Azure's own check still decides.
pub async fn caa_check(host: &str, domain: &str) -> Option<DnsRecord> {
    let mut sets = Vec::new();
    for name in caa_names(host) {
        let answer = resolve(&name, "CAA").await?;
        let found = !answer.caa.is_empty();
        sets.push((name, answer.caa));
        if found {
            break;
        }
    }
    caa_row(domain, &sets)
}

pub fn valid_label(label: &str) -> bool {
    !label.is_empty() && label.len() <= 63 && !label.starts_with('-') && !label.ends_with('-') && label.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_caa_record_that_leaves_out_digicert_asks_for_one_more() {
        let set = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(caa_names("juice.contoso.co.kr"), ["juice.contoso.co.kr", "contoso.co.kr", "co.kr"]);
        assert!(!caa_blocks_digicert(&set(&[])));
        assert!(!caa_blocks_digicert(&set(&["0 issue \"digicert.com\"", "0 issue \"letsencrypt.org\""])));
        assert!(!caa_blocks_digicert(&set(&["0 issuewild \"letsencrypt.org\"", "0 iodef \"mailto:a@contoso.com\""])), "no issue record limits nothing");
        assert!(!caa_blocks_digicert(&set(&["0 issue \"DigiCert.com; cansignhttpexchanges=yes\""])));
        assert!(caa_blocks_digicert(&set(&["0 issue \"letsencrypt.org\""])));
        assert!(caa_blocks_digicert(&set(&["0 issue \";\""])), "an empty value lets none issue");
        // The nearest set decides; the name is relative to the domain.
        let sets = vec![("juice.contoso.com".to_owned(), vec![]), ("contoso.com".to_owned(), set(&["0 issue \"letsencrypt.org\""]))];
        let row = caa_row("contoso.com", &sets).expect("a CAA row");
        assert_eq!((row.kind, row.name.as_str(), row.value.as_str(), row.required, row.status), ("CAA", "@", CAA_VALUE, true, RecordStatus::Missing));
        assert!(row.note.contains("letsencrypt.org") && row.note.contains("digicert.com") && row.note.contains("keep the ones you have"), "{}", row.note);
        let near = vec![("juice.contoso.com".to_owned(), set(&["0 issue \"digicert.com\""])), ("contoso.com".to_owned(), set(&["0 issue \"letsencrypt.org\""]))];
        assert!(caa_row("contoso.com", &near).is_none(), "the nearest set decides");
        assert_eq!(caa_row("contoso.com", &[("juice.contoso.com".to_owned(), set(&["0 issue \"pki.goog\""]))]).unwrap().name, "juice");
        assert!(caa_row("contoso.com", &[("juice.contoso.com".to_owned(), vec![]), ("contoso.com".to_owned(), vec![])]).is_none(), "no CAA records limit nothing");
        let answer = parse_answer(&json!({ "Status": 0, "Answer": [{ "type": 5, "data": "app.azurecontainerapps.io." }, { "type": 257, "data": "0 issue \"pki.goog\"" }] }));
        assert_eq!(answer.caa, ["0 issue \"pki.goog\""]);
    }
}
