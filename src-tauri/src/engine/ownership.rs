//! Perception tests a web app only at a host name whose owner it knows: you
//! add the host under Perception > Approved targets, a TXT record
//! `_msft-verify.<host>` holds the token Perception shows for it, and
//! Verify there reads the record. Perception offers no way to ask whether a
//! host is verified, so the app looks after the record and says the rest.

use super::dns::{self, DnsRecord, RecordStatus};
use super::{juice, juice_waf, targets, LabContext, LabOptions, StepCtx};
use serde::Serialize;

/// Where a host stands, as far as the app can tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proof {
    /// The record holds the token you gave the app.
    Ready,
    /// There is a record; the app does not know the token to compare.
    Present,
    /// No token yet, no record, or one with another value.
    Missing,
    /// Public DNS could not be asked.
    Unknown,
}

impl Proof {
    pub fn of(record: &DnsRecord, own_zone: bool) -> Proof {
        match record.status {
            // The app alone writes in the lab's own zone, and only with a token.
            _ if own_zone && record.value.is_empty() => Proof::Missing,
            RecordStatus::Unchecked => Proof::Unknown,
            RecordStatus::Found if record.value.is_empty() => Proof::Present,
            RecordStatus::Found => Proof::Ready,
            _ => Proof::Missing,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Proof::Ready => "verified",
            Proof::Present => "present",
            Proof::Missing => "missing",
            Proof::Unknown => "unchecked",
        }
    }
}

/// The token saved for one of the lab's own hosts; none for any other host.
fn token_of<'a>(options: &'a mut LabOptions, host: &str) -> Option<&'a mut String> {
    let is = |name: Option<String>| name.as_deref() == Some(host);
    if is(juice::host_name(options)) {
        Some(&mut options.juice_token)
    } else if options.juice_waf && is(juice_waf::host_name(options)) {
        Some(&mut options.juice_waf_token)
    } else if is(targets::DVWA.host(options)) {
        Some(&mut options.dvwa_token)
    } else if is(targets::WEBGOAT.host(options)) {
        Some(&mut options.webgoat_token)
    } else {
        None
    }
}

/// The record that proves you own `host`, not looked up yet. Its name is
/// relative to your domain, as DNS providers want it.
pub fn record(options: &LabOptions, host: &str) -> DnsRecord {
    let token = token_of(&mut options.clone(), host).map(|token| token.trim().to_owned()).unwrap_or_default();
    let domain = options.juice_domain.trim().trim_end_matches('.').to_ascii_lowercase();
    let label = host.strip_suffix(&format!(".{domain}")).unwrap_or(host);
    let mut record = DnsRecord {
        kind: "TXT",
        name: format!("_msft-verify.{label}"),
        fqdn: format!("_msft-verify.{host}"),
        value: token,
        required: true,
        status: RecordStatus::Waiting,
        seen: Vec::new(),
        note: String::new(),
    };
    record.note = dns::note(&record);
    record
}

/// The records of these hosts with what public DNS shows now, in the same
/// order. A record nobody wrote yet in the lab's own zone is not asked for:
/// DNS servers would remember for minutes that it is not there.
pub async fn records(options: &LabOptions, hosts: &[String]) -> Vec<DnsRecord> {
    let mut records: Vec<DnsRecord> = hosts.iter().map(|host| record(options, host)).collect();
    let mut asked: Vec<DnsRecord> = records.iter().zip(hosts).filter(|(record, host)| !(record.value.is_empty() && targets::is_host(options, host))).map(|(record, _)| record.clone()).collect();
    dns::look_up(&mut asked).await;
    for record in records.iter_mut() {
        if let Some(seen) = asked.iter().find(|a| a.fqdn == record.fqdn) {
            *record = seen.clone();
        }
        if record.value.is_empty() {
            // The page says where the token comes from.
            record.note.clear();
        }
    }
    records
}

/// Whether Perception refused a start because it does not know the owner.
pub fn refused_for_owner(said: &str) -> bool {
    let said = said.to_ascii_lowercase();
    said.contains("verified") && ["authorized domain", "ownership", "authorized target"].iter().any(|what| said.contains(what))
}

/// What to do about such a refusal.
pub fn not_verified(host: &str) -> String {
    format!("Perception does not show {host} as Verified yet, so nothing was started and nothing is billed. In the Defender portal, open Perception > Agents > Web App Pen Test Agent > Approved targets, add {host} if it is not there, choose Verify, then start again. With the Defender EASM option on, the Web app attack and defense page leads you through it.")
}

/// A token as you pasted it: Perception shows it alone, but a copy can bring
/// spaces or the quotes some DNS pages put around a value.
pub fn clean(token: &str) -> String {
    token.trim().trim_matches('"').trim().to_owned()
}

/// The options with the token for `host` put in.
pub fn with_token(options: &LabOptions, host: &str, token: &str) -> Result<LabOptions, String> {
    let token = clean(token);
    if token.is_empty() {
        return Err("Paste the token Perception shows for the host name.".into());
    }
    let mut options = options.clone();
    *token_of(&mut options, host).ok_or_else(|| format!("The app keeps tokens for the lab's own host names only, and {host} is not one of them. Add its TXT record at your DNS provider."))? = token;
    Ok(options)
}

/// What came of a pasted token.
#[derive(Clone, Debug, Serialize)]
pub struct Proven {
    /// Whether Verify in Perception is all that is left.
    pub ready: bool,
    pub message: String,
}

/// Puts the record in place where the app can (the lab's own DNS zone), and
/// says what is left. The token is saved in the options already.
pub async fn prove(ctx: &StepCtx<'_>, host: &str) -> Result<Proven, String> {
    let options = &ctx.lab.options;
    let verify = format!("Now choose Verify for {host} in Perception > Approved targets, then start the pen test.");
    if let Some(target) = targets::Target::all().into_iter().find(|target| target.host(options).as_deref() == Some(host)) {
        if !targets::write_owner_record(ctx, target).await? {
            let zone = targets::zone_name(options).unwrap_or_default();
            return Err(format!("The token is saved. The DNS zone {zone} is not there yet: choose Continue hydrating, and the app makes it and writes the record."));
        }
        return Ok(if shows(options, host).await {
            Proven { ready: true, message: format!("The TXT record of {host} is written. {verify}") }
        } else {
            Proven { ready: true, message: format!("The TXT record of {host} is written, but public DNS does not show it yet. Wait five minutes. {verify}") }
        });
    }
    let record = records(options, &[host.to_owned()]).await.remove(0);
    Ok(match Proof::of(&record, false) {
        Proof::Ready => Proven { ready: true, message: format!("Public DNS has the TXT record of {host}. {verify}") },
        Proof::Unknown => Proven { ready: false, message: format!("The token is saved. This network does not let the app ask public DNS, so check yourself that the TXT record {} holds it. {verify}", record.fqdn) },
        _ if record.status == RecordStatus::Wrong => Proven { ready: false, message: format!("The token is saved, but the TXT record {} holds another value. Change it to the token at your DNS provider.", record.fqdn) },
        _ => Proven { ready: false, message: format!("The token is saved. Add the TXT record {} with it at your DNS provider. A new record usually shows within a minute or two.", record.fqdn) },
    })
}

/// Waits up to half a minute for public DNS to show a record just written:
/// Verify in Perception reads it there. True too when DNS cannot be asked.
async fn shows(options: &LabOptions, host: &str) -> bool {
    for wait in [2, 4, 8, 16, 0] {
        let record = records(options, &[host.to_owned()]).await.remove(0);
        if Proof::of(&record, true) != Proof::Missing {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
    }
    false
}

/// The step whose record of changes the host's TXT record belongs to.
pub fn step_of(options: &LabOptions, host: &str) -> &'static str {
    targets::Target::all().into_iter().find(|target| target.host(options).as_deref() == Some(host)).map_or("juice-dns", |target| target.id)
}

/// Whether the app writes this host's record itself.
pub fn own_zone(lab: &LabContext, host: &str) -> bool {
    targets::is_host(&lab.options, host)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> LabOptions {
        LabOptions { juice_shop: true, juice_domain: "contoso.com".into(), juice_host: "juice".into(), juice_waf: true, dvwa: true, ..crate::initial_options() }
    }

    #[test]
    fn each_host_has_a_token_and_a_record_of_its_own() {
        let mut saved = options();
        for host in ["juice.contoso.com", "juice-waf.contoso.com", "dvwa.lab.contoso.com", "webgoat.lab.contoso.com"] {
            assert_eq!(record(&saved, host).value, "");
            saved = with_token(&saved, host, &format!(" \"t-{host}\" ")).unwrap();
            assert_eq!((record(&saved, host).fqdn, record(&saved, host).value), (format!("_msft-verify.{host}"), format!("t-{host}")));
        }
        assert_eq!(record(&saved, "dvwa.lab.contoso.com").name, "_msft-verify.dvwa.lab");
        assert!(with_token(&saved, "www.contoso.com", "t").unwrap_err().contains("www.contoso.com is not one of them"));
        assert!(with_token(&saved, "juice.contoso.com", " \"\" ").is_err());
    }

    #[test]
    fn a_host_without_a_record_is_not_ready() {
        let mut one = record(&options(), "juice.contoso.com");
        let mut proof = |value: &str, status, own_zone| {
            (one.value, one.status) = (value.into(), status);
            Proof::of(&one, own_zone)
        };
        assert_eq!(proof("", RecordStatus::Waiting, false), Proof::Missing);
        assert_eq!(proof("", RecordStatus::Found, false), Proof::Present);
        assert_eq!(proof("", RecordStatus::Unchecked, false), Proof::Unknown);
        assert_eq!(proof("", RecordStatus::Unchecked, true), Proof::Missing);
        assert_eq!(proof("t", RecordStatus::Found, true), Proof::Ready);
        assert_eq!(proof("t", RecordStatus::Wrong, false), Proof::Missing);
        assert_eq!(proof("t", RecordStatus::Unchecked, true), Proof::Unknown);
    }

    /// The first is what Perception said on 2026-12-26.
    #[test]
    fn perceptions_refusal_for_the_owner_is_known() {
        assert!(refused_for_owner("Perception answered: A playbook target is not a verified authorized domain."));
        assert!(refused_for_owner("Target ownership is not verified."));
        assert!(!refused_for_owner("Perception answered: The playbook is not available."));
    }
}
