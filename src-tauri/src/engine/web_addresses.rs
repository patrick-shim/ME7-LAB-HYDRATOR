//! The lab's web apps at your own domain, as one task: your domain, Azure's
//! addresses, the code Perception gives each host name, the DNS records, and Verify in
//! Perception. Three steps of the plan ask for records (Juice Shop's, those
//! of Juice Shop behind the WAF, and the NS records of DVWA and WebGoat);
//! read together, they take one visit to your DNS instead of three.

use super::dns::{self, DnsRecord, RecordStatus};
use super::journal::{Journal, StepState};
use super::{juice, juice_waf, ownership, targets, LabOptions, StepCtx};
use serde::Serialize;
use std::fmt::Write as _;

/// Output key: a run of this lab asked for DNS records, so Verify in
/// Perception is asked for too once they are there. A lab whose records
/// were all in place from before is asked for nothing.
const ASKED: &str = "webAddressesAsked";
/// Output key: the hosts you left without a code (no pen test on them).
const SKIPPED: &str = "webAddressesSkipped";
/// Output key: the hosts you verified in Perception, by your own word:
/// Perception offers no way to ask.
const VERIFIED: &str = "webAddressesVerified";

/// The steps whose records are read together, in the order they are shown.
pub const STEPS: [&str; 3] = ["juice-dns", juice_waf::DNS_STEP, targets::DNS_STEP];

/// Said of a step that waits until the domain is known.
pub const WAITS: &str = "Waits for your domain. Enter it on the Hydrate page, under Connect your web apps to your domain.";

/// Whether a lab's options choose a step.
type Chosen = fn(&LabOptions) -> bool;

/// The steps that cannot do anything before the domain is known, beside the
/// one that asks for it (juice-dns), each with whether the options choose it.
const NEED_DOMAIN: [(&str, Chosen); 8] = [
    (juice::DOMAIN_STEP, |o| o.juice_shop),
    (juice_waf::STEP, |o| o.juice_waf),
    (juice_waf::DNS_STEP, |o| o.juice_waf),
    (juice_waf::DOMAIN_STEP, |o| o.juice_waf),
    (targets::DNS_STEP, targets::chosen),
    ("dvwa", |o| o.dvwa),
    ("webgoat", |o| o.webgoat),
    (super::easm::DISCOVERY_STEP, |o| o.easm),
];

/// Whether this step waits for the domain. Every other step goes on.
pub fn waits(ctx: &StepCtx<'_>) -> Result<bool, String> {
    Ok(NEED_DOMAIN.iter().any(|(id, chosen)| *id == ctx.step_id && chosen(&ctx.lab.options)) && juice::awaits_domain(ctx)?)
}

/// What the plan shows for such a step, with what it will cost.
pub fn waiting_plan(options: &LabOptions, step_id: &str) -> Vec<String> {
    let mut lines = vec![WAITS.to_owned()];
    if step_id == juice_waf::STEP {
        lines.push(format!("Cost: about US${} a month while it runs", juice_waf::monthly_usd(options)));
    }
    lines
}

/// Whether a step works with the domain, the one that asks for it included.
pub fn is_about_domain(step_id: &str) -> bool {
    step_id == juice::DNS_STEP || NEED_DOMAIN.iter().any(|(id, _)| *id == step_id)
}

/// The names under the domain; one left out keeps what the lab has, or the
/// usual one (juice, juice-waf, lab).
#[derive(Clone, Debug, Default)]
pub struct Names {
    pub juice: Option<String>,
    pub waf: Option<String>,
    pub targets: Option<String>,
}

/// The options with your domain, or with your word that the lab goes on
/// without one (`domain` empty): what needs a domain is then off.
pub fn with_domain(options: &LabOptions, domain: &str, names: &Names) -> Result<LabOptions, String> {
    if !options.juice_shop {
        return Err("Turn on Juice Shop in Lab options first: the lab's web apps get their names from your domain.".into());
    }
    let mut now = options.clone();
    now.juice_domain = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    now.no_domain = now.juice_domain.is_empty();
    if now.no_domain {
        now.juice_host.clear();
        (now.juice_waf, now.dvwa, now.webgoat, now.easm) = (false, false, false, false);
        return Ok(now);
    }
    let put = |field: &mut String, name: &Option<String>| {
        if let Some(name) = name {
            *field = name.trim().to_ascii_lowercase();
        }
    };
    put(&mut now.juice_host, &names.juice);
    put(&mut now.juice_waf_host, &names.waf);
    put(&mut now.targets_label, &names.targets);
    if now.juice_host.trim().is_empty() {
        now.juice_host = "juice".into();
    }
    // Perception gives each host name a code of its own: one for a name the
    // lab does not have any more says nothing.
    if juice::host_name(&now) != juice::host_name(options) {
        now.juice_token.clear();
    }
    if juice_waf::host_name(&now) != juice_waf::host_name(options) {
        now.juice_waf_token.clear();
    }
    if targets::zone_name(&now) != targets::zone_name(options) {
        now.dvwa_token.clear();
        now.webgoat_token.clear();
    }
    Ok(now)
}

/// Lab options asks for no name. When an option turned on there has a name
/// another app of the lab uses already, it gets a free one: the app that was
/// on before keeps its own. `before`: the options saved until now.
pub fn free_names(options: &LabOptions, before: Option<&LabOptions>) -> LabOptions {
    let mut now = options.clone();
    if now.juice_waf {
        let taken = [Some(now.juice_host.trim().to_ascii_lowercase()), before.filter(|b| targets::chosen(b)).and_then(|_| targets::name_in_use(&now))];
        let free = |options: &LabOptions| dns::valid_label(&juice_waf::label(options)) && !taken.contains(&Some(juice_waf::label(options)));
        if !free(&now) {
            for name in ["", "juice-waf", "waf", "shop-waf"] {
                now.juice_waf_host = name.into();
                if free(&now) {
                    break;
                }
            }
            now.juice_waf_token.clear();
        }
    }
    targets::free_name(&mut now);
    now
}

/// The steps that need no domain and are built already, by name: they stay
/// when you go on without one.
pub fn built_already(journal: &Journal, lab_id: &str) -> Result<Vec<&'static str>, String> {
    let mut built = Vec::new();
    for (step, name) in [(targets::NETWORK_STEP, "the isolated network of DVWA and WebGoat"), (super::easm::WORKSPACE_STEP, "the Defender EASM workspace")] {
        if journal.step_state(lab_id, step)? == StepState::Done {
            built.push(name);
        }
    }
    Ok(built)
}

/// Takes your answer about the domain, saved while a run was going, into the
/// options that run works with. Whether there was a new one.
pub fn take_answer(run: &mut LabOptions, saved: &LabOptions) -> bool {
    let answer = |o: &LabOptions| (o.juice_domain.clone(), o.juice_host.clone(), o.juice_waf_host.clone(), o.targets_label.clone(), o.no_domain);
    if answer(run) == answer(saved) {
        return false;
    }
    (run.juice_domain, run.juice_host, run.juice_waf_host, run.targets_label, run.no_domain) = answer(saved);
    if run.no_domain {
        (run.juice_waf, run.dvwa, run.webgoat, run.easm) = (saved.juice_waf, saved.dvwa, saved.webgoat, saved.easm);
    }
    true
}

/// Where the domain's DNS is kept.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Provider {
    /// Its name, or its first name server when the app does not know it.
    pub name: String,
    /// Cloudflare has its own way to add all records at once, and a proxy that must stay off.
    pub cloudflare: bool,
}

/// A host name Perception tests.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WebHost {
    pub host: String,
    /// juice, waf, dvwa or webgoat.
    pub kind: &'static str,
    /// The step after which it opens in a browser.
    pub opens_after: &'static str,
    /// Perception's code for it, as you pasted it.
    pub code: String,
    /// What public DNS shows of its code.
    pub record: RecordStatus,
    pub skipped: bool,
    pub verified: bool,
}

/// The records one step asks for.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub step: &'static str,
    /// The name of your domain they are for.
    pub host: String,
    /// Azure has given every value: they can be added now.
    pub ready: bool,
    pub done: bool,
    pub records: Vec<DnsRecord>,
}

/// What is next for you.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Name your domain, or go on without one.
    Domain,
    /// Get each host's code from Perception.
    Codes,
    /// Add the records at your DNS provider.
    Dns,
    /// Choose Verify in Perception.
    Verify,
    Done,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebAddresses {
    pub domain: String,
    pub provider: Option<Provider>,
    pub hosts: Vec<WebHost>,
    pub groups: Vec<Group>,
    pub phase: Phase,
    /// While the domain is not known: how many steps of the lab wait for it,
    /// of how many.
    pub waiting: usize,
    pub steps: usize,
}

/// The DNS providers whose name servers the app knows, by how those end.
const PROVIDERS: &[(&str, &str)] = &[
    ("ns.cloudflare.com", "Cloudflare"),
    ("domaincontrol.com", "GoDaddy"),
    ("registrar-servers.com", "Namecheap"),
    ("googledomains.com", "Google Cloud DNS"),
    ("gabia.co.kr", "Gabia"),
];

/// Who runs these name servers.
pub fn provider_of(name_servers: &[String]) -> Option<Provider> {
    let first = name_servers.iter().min()?;
    let ends = |end: &str| first.strip_suffix(end).is_some_and(|rest| rest.ends_with('.'));
    let known = PROVIDERS.iter().find(|(end, _)| ends(end)).map(|(_, name)| *name).or_else(|| {
        // These two number their name servers' domains.
        let labels: Vec<&str> = first.split('.').collect();
        if labels.iter().any(|l| l.starts_with("azure-dns")) {
            Some("Azure DNS")
        } else if labels.iter().any(|l| l.starts_with("awsdns-")) {
            Some("Amazon Route 53")
        } else {
            None
        }
    });
    Some(Provider { name: known.map_or_else(|| first.clone(), str::to_owned), cloudflare: known == Some("Cloudflare") })
}

/// Asks public DNS who keeps the domain: its own name servers, or those of
/// the nearest name above it. None when public DNS could not be asked.
async fn provider(domain: &str) -> Option<Provider> {
    for name in dns::caa_names(domain) {
        let answer = dns::resolve(&name, "NS").await?;
        if !answer.name_servers.is_empty() {
            return provider_of(&answer.name_servers);
        }
    }
    None
}

/// The domain the lab's web apps get their names under.
fn domain(options: &LabOptions) -> String {
    options.juice_domain.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// The lab's host names, each with its kind and the step that connects it.
fn hosts(options: &LabOptions) -> Vec<(String, &'static str, &'static str)> {
    let mut hosts = Vec::new();
    if let Some(host) = juice::host_name(options).filter(|_| options.juice_shop) {
        hosts.push((host, "juice", "juice-domain"));
        if let Some(host) = juice_waf::host_name(options).filter(|_| options.juice_waf) {
            hosts.push((host, "waf", juice_waf::DOMAIN_STEP));
        }
        hosts.extend(targets::hosts(options).into_iter().map(|(target, host)| (host, target.id, target.id)));
    }
    hosts
}

fn list(journal: &Journal, lab_id: &str, key: &str) -> Result<Vec<String>, String> {
    Ok(journal.output(lab_id, key)?.unwrap_or_default().split(',').filter(|h| !h.is_empty()).map(str::to_owned).collect())
}

/// What is next, from what is there. `asked`: a run of this lab asked for records.
pub fn phase(hosts: &[WebHost], groups: &[Group], asked: bool) -> Phase {
    let dns_left = groups.iter().any(|g| !g.done);
    if !asked {
        Phase::Done
    } else if hosts.iter().any(|h| h.code.is_empty() && !h.skipped) {
        Phase::Codes
    } else if dns_left {
        Phase::Dns
    } else if hosts.iter().any(|h| !h.code.is_empty() && !h.verified) {
        Phase::Verify
    } else {
        Phase::Done
    }
}

/// Whether nothing of the records is left to do. A network that blocks
/// public DNS shows none of them: then the step's own check decides.
fn group_done(records: &[DnsRecord], step_done: bool) -> bool {
    !records.is_empty() && records.iter().filter(|r| r.required).all(|r| r.status == RecordStatus::Found || (step_done && r.status == RecordStatus::Unchecked))
}

/// The task as it stands now. Reads only.
pub async fn read(ctx: &StepCtx<'_>) -> Result<WebAddresses, String> {
    let options = &ctx.lab.options;
    let steps = super::steps::catalog().len();
    if juice::awaits_domain(ctx)? {
        // The step that asks waits too.
        let waiting = 1 + NEED_DOMAIN.iter().filter(|(_, chosen)| chosen(options)).count();
        return Ok(WebAddresses { domain: String::new(), provider: None, hosts: vec![], groups: vec![], phase: Phase::Domain, waiting, steps });
    }
    let (domain, named) = (domain(options), hosts(options));
    let names: Vec<String> = named.iter().map(|(host, ..)| host.clone()).collect();
    let (juice_records, waf_records, zone_records, codes, provider) = tokio::join!(
        juice::current_records(ctx),
        juice_waf::current_records(ctx),
        targets::delegation(ctx),
        ownership::records(options, &names),
        async { if named.is_empty() { None } else { provider(&domain).await } },
    );
    let (skipped, verified) = (list(ctx.journal, &ctx.lab.lab_id, SKIPPED)?, list(ctx.journal, &ctx.lab.lab_id, VERIFIED)?);
    let hosts: Vec<WebHost> = named
        .into_iter()
        .zip(codes)
        .map(|((host, kind, opens_after), record)| WebHost { skipped: skipped.contains(&host), verified: verified.contains(&host), code: record.value, record: record.status, host, kind, opens_after })
        .collect();
    let mut groups = Vec::new();
    let mut asked = ctx.output(ASKED)?.is_some();
    let zone = targets::zone_name(options).filter(|_| targets::chosen(options));
    let of = |kind: &str| hosts.iter().find(|h| h.kind == kind).map(|h| h.host.clone());
    for (step, host, records) in [(STEPS[0], of("juice"), juice_records?), (STEPS[1], of("waf"), waf_records?), (STEPS[2], zone, zone_records?)] {
        let Some(host) = host else { continue };
        let state = ctx.journal.step_state(&ctx.lab.lab_id, step)?;
        asked |= state == StepState::WaitingForUser;
        groups.push(Group { step, host, ready: !records.is_empty() && records.iter().all(|r| !r.required || !r.value.is_empty()), done: group_done(&records, state == StepState::Done), records });
    }
    Ok(WebAddresses { domain, provider, phase: phase(&hosts, &groups, asked), hosts, groups, waiting: 0, steps })
}

/// A run asks for DNS records now.
pub fn asked(ctx: &StepCtx<'_>) -> Result<(), String> {
    ask(ctx.journal, &ctx.lab.lab_id)
}

/// The card is open from here on, until all of it is done.
pub fn ask(journal: &Journal, lab_id: &str) -> Result<(), String> {
    journal.set_output(lab_id, ASKED, "yes")
}

/// Your word on the task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Go on without the codes that are missing.
    Skip,
    /// Perception shows the hosts as Verified.
    Verified,
}

impl Answer {
    pub fn parse(text: &str) -> Result<Answer, String> {
        match text {
            "skip" => Ok(Answer::Skip),
            "verified" => Ok(Answer::Verified),
            _ => Err("The answer must be skip or verified.".into()),
        }
    }
}

/// Keeps your word with the lab's record.
pub fn answer(journal: &Journal, lab_id: &str, options: &LabOptions, answer: Answer) -> Result<(), String> {
    let with_code = |wanted: bool| -> String {
        let hosts: Vec<String> = hosts(options).into_iter().map(|(host, ..)| host).filter(|host| ownership::record(options, host).value.is_empty() != wanted).collect();
        hosts.join(",")
    };
    match answer {
        Answer::Skip => journal.set_output(lab_id, SKIPPED, &with_code(false)),
        Answer::Verified => journal.set_output(lab_id, VERIFIED, &with_code(true)),
    }
}

/// A host got a new code: it is not skipped any more, and Perception has to
/// see the new one before it counts as verified.
pub fn new_code(journal: &Journal, lab_id: &str, host: &str) -> Result<(), String> {
    for key in [SKIPPED, VERIFIED] {
        let rest: Vec<String> = list(journal, lab_id, key)?.into_iter().filter(|h| h != host).collect();
        journal.set_output(lab_id, key, &rest.join(","))?;
    }
    Ok(())
}

/// Writes the codes of DVWA and WebGoat that were pasted while a run was
/// going (`before`: the options the run started with) into the lab's own
/// zone. One whose zone is not there yet is written by the next run.
pub async fn write_new_codes(ctx: &StepCtx<'_>, before: &LabOptions) -> Result<(), String> {
    for (target, _) in targets::hosts(&ctx.lab.options) {
        let code = target.token(&ctx.lab.options);
        if !code.is_empty() && code != target.token(before) {
            targets::write_owner_record(ctx, target).await?;
        }
    }
    Ok(())
}

/// The records still to add, as a DNS zone file (BIND's form, which
/// Cloudflare and other providers import). A record that exists with another
/// value is left out: a second one beside it would not put it right. Names
/// are full names, so they mean the same wherever the file is read.
pub fn zone_file(found: &WebAddresses) -> String {
    // Raw strings: the file is for a DNS provider, not a text of the window.
    let mut file = String::new();
    let _ = writeln!(file, r"; DNS records of the lab's web apps at {}", found.domain);
    let _ = writeln!(file, r"; Import this file at your DNS provider, or add the records by hand.");
    for record in to_add(found) {
        let value = match record.kind {
            // cf_tags is Cloudflare's own note: this record stays DNS only.
            "CNAME" => format!("{}. ; cf_tags=cf-proxied:false", record.value.trim_end_matches('.')),
            "NS" => format!("{}.", record.value.trim_end_matches('.')),
            "TXT" => format!("\"{}\"", record.value.replace('\\', "\\\\").replace('"', "\\\"")),
            _ => record.value.clone(),
        };
        let _ = writeln!(file, "{}. 300 IN {} {value}", record.fqdn, record.kind);
    }
    file
}

/// The records public DNS does not have yet, with their values known.
pub fn to_add(found: &WebAddresses) -> Vec<&DnsRecord> {
    found.groups.iter().flat_map(|g| &g.records).filter(|r| !r.value.is_empty() && matches!(r.status, RecordStatus::Missing | RecordStatus::Unchecked)).collect()
}

/// The file's name.
pub fn file_name(domain: &str) -> String {
    format!("dns-records-{domain}.txt")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> LabOptions {
        LabOptions { juice_shop: true, juice_domain: "Contoso.com.".into(), juice_host: "juice".into(), juice_waf: true, dvwa: true, webgoat: true, ..crate::initial_options() }
    }

    fn row(kind: &'static str, name: &str, value: &str, status: RecordStatus) -> DnsRecord {
        DnsRecord { kind, name: name.into(), fqdn: if name == "@" { "contoso.com".into() } else { format!("{name}.contoso.com") }, value: value.into(), required: true, status, seen: vec![], note: String::new() }
    }

    fn web_host(code: &str) -> WebHost {
        WebHost { host: "juice.contoso.com".into(), kind: "juice", opens_after: "juice-domain", code: code.into(), record: RecordStatus::Missing, skipped: false, verified: false }
    }

    fn group(done: bool) -> Group {
        Group { step: STEPS[0], host: "juice.contoso.com".into(), ready: true, done, records: vec![] }
    }

    #[test]
    fn the_provider_is_told_from_the_name_servers() {
        let of = |servers: &[&str]| provider_of(&servers.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>()).unwrap();
        assert_eq!(of(&["tom.ns.cloudflare.com", "amy.ns.cloudflare.com"]), Provider { name: "Cloudflare".into(), cloudflare: true });
        assert_eq!(of(&["ns1-03.azure-dns.com"]).name, "Azure DNS");
        assert_eq!(of(&["ns-12.awsdns-01.com"]).name, "Amazon Route 53");
        assert_eq!(of(&["ns51.domaincontrol.com"]).name, "GoDaddy");
        // Not known: its name server, never a guess.
        assert_eq!(of(&["ns2.example-dns.net", "ns1.example-dns.net"]), Provider { name: "ns1.example-dns.net".into(), cloudflare: false });
        assert!(!of(&["ns1.notns.cloudflare.com.example.net"]).cloudflare);
        assert_eq!(provider_of(&[]), None);
    }

    #[test]
    fn one_thing_is_next_at_a_time() {
        let verified = WebHost { verified: true, ..web_host("c") };
        let skipped = WebHost { skipped: true, ..web_host("") };
        assert_eq!(phase(&[web_host("c"), web_host("")], &[group(false)], true), Phase::Codes);
        assert_eq!(phase(&[web_host("c"), skipped.clone()], &[group(false)], true), Phase::Dns);
        assert_eq!(phase(&[web_host("c")], &[group(true), group(false)], true), Phase::Dns);
        assert_eq!(phase(&[web_host("c")], &[group(true)], true), Phase::Verify);
        assert_eq!(phase(&[verified, skipped.clone()], &[group(true)], true), Phase::Done);
        // Nobody uses the pen test: nothing to verify.
        assert_eq!(phase(&[skipped], &[group(true)], true), Phase::Done);
        // No run asked yet, or the records were there from an earlier lab.
        assert_eq!(phase(&[web_host("")], &[group(false)], false), Phase::Done);
        assert_eq!(phase(&[web_host("c")], &[group(true)], false), Phase::Done);
        assert_eq!(phase(&[web_host("")], &[group(true)], false), Phase::Done);
    }

    #[test]
    fn an_option_turned_on_later_gets_a_free_name() {
        let named = |juice: &str, waf: &str, targets: &str| LabOptions { juice_shop: true, juice_domain: "contoso.com".into(), juice_host: juice.into(), juice_waf_host: waf.into(), targets_label: targets.into(), juice_waf_token: "w".into(), dvwa_token: "d".into(), ..LabOptions { juice_waf: false, easm: false, ..crate::initial_options() } };
        let free = |now: &LabOptions, before: &LabOptions| {
            let free = free_names(now, Some(before));
            juice_waf::check_options(&free).and_then(|()| targets::check_options(&free)).unwrap();
            free
        };
        // Juice Shop has the apps' usual name.
        let before = named("lab", "", "");
        let now = free(&LabOptions { dvwa: true, ..before.clone() }, &before);
        assert_eq!((now.juice_host.as_str(), now.targets_label.as_str(), now.dvwa_token.as_str()), ("lab", "apps", ""));
        // The WAF's kept name is Juice Shop's now.
        let before = named("shop", "Shop", "");
        let now = free(&LabOptions { juice_waf: true, ..before.clone() }, &before);
        assert_eq!((juice_waf::label(&now).as_str(), now.juice_waf_token.as_str()), ("shop-waf", ""));
        // The app that was on before keeps its name, whichever it is.
        let before = LabOptions { dvwa: true, ..named("juice", "", "juice-waf") };
        let now = free(&LabOptions { juice_waf: true, ..before.clone() }, &before);
        assert_eq!((now.targets_label.as_str(), juice_waf::label(&now).as_str(), now.dvwa_token.as_str()), ("juice-waf", "waf", "d"));
        let before = LabOptions { juice_waf: true, ..named("juice", "lab", "") };
        let now = free(&LabOptions { webgoat: true, ..before.clone() }, &before);
        assert_eq!((now.targets_label.as_str(), now.juice_waf_host.as_str(), now.juice_waf_token.as_str()), ("apps", "lab", "w"));
        // A name too long for a certificate, and names that are fine.
        let before = LabOptions { juice_domain: "a-domain-name-that-is-quite-long-already.example.com".into(), ..named("juice", "", "vulnerable") };
        assert_eq!(free(&LabOptions { dvwa: true, ..before.clone() }, &before).targets_label, "");
        let fine = LabOptions { juice_waf: true, dvwa: true, ..named("juice", "", "") };
        assert_eq!(free(&fine, &named("juice", "", "")), fine);
    }

    #[test]
    fn a_domain_gives_every_app_its_name() {
        let start = LabOptions { dvwa: true, ..crate::initial_options() };
        let with = with_domain(&start, " Contoso.com. ", &Names::default()).unwrap();
        crate::validate_options(&with).unwrap();
        assert_eq!(hosts(&with).into_iter().map(|(host, ..)| host).collect::<Vec<_>>(), ["juice.contoso.com", "juice-waf.contoso.com", "dvwa.lab.contoso.com"]);
        let coded = LabOptions { juice_token: "a".into(), juice_waf_token: "b".into(), dvwa_token: "c".into(), ..with.clone() };
        let named = with_domain(&coded, "contoso.com", &Names { targets: Some("Range".into()), ..Names::default() }).unwrap();
        assert_eq!((named.juice_token.as_str(), named.juice_waf_token.as_str(), named.dvwa_token.as_str()), ("a", "b", ""), "only the renamed host needs a new code");
        assert_eq!(targets::zone_name(&named).unwrap(), "range.contoso.com");
        // Without one: what needs it is off, and that is an answer.
        let without = with_domain(&with, "", &Names::default()).unwrap();
        assert!(without.no_domain && without.juice_shop && !without.juice_waf && !without.dvwa && !without.easm);
        crate::validate_options(&without).unwrap();
        // A run takes the answer, and nothing else that was saved.
        let mut run = start.clone();
        assert!(take_answer(&mut run, &LabOptions { region: "japaneast".into(), ..with.clone() }));
        assert_eq!(run, with);
        assert!(!take_answer(&mut run, &with));
        assert!(take_answer(&mut run, &without) && !run.juice_waf && run.no_domain);
        assert!(with_domain(&LabOptions { juice_shop: false, ..start }, "contoso.com", &Names::default()).is_err());
    }

    #[test]
    fn your_word_is_kept_by_host() {
        let journal = Journal::in_memory().unwrap();
        let mut options = options();
        options.juice_token = "code-1".into();
        answer(&journal, "l", &options, Answer::Skip).unwrap();
        assert_eq!(list(&journal, "l", SKIPPED).unwrap(), ["juice-waf.contoso.com", "dvwa.lab.contoso.com", "webgoat.lab.contoso.com"]);
        answer(&journal, "l", &options, Answer::Verified).unwrap();
        assert_eq!(list(&journal, "l", VERIFIED).unwrap(), ["juice.contoso.com"]);
        // A new code for a host: skipped no more, and to be verified again.
        new_code(&journal, "l", "juice.contoso.com").unwrap();
        new_code(&journal, "l", "dvwa.lab.contoso.com").unwrap();
        assert_eq!(list(&journal, "l", SKIPPED).unwrap(), ["juice-waf.contoso.com", "webgoat.lab.contoso.com"]);
        assert!(list(&journal, "l", VERIFIED).unwrap().is_empty());
        assert!(Answer::parse("done").is_err());
    }

    #[test]
    fn a_network_without_public_dns_leaves_it_to_the_step() {
        let unchecked = [row("CNAME", "juice", "a", RecordStatus::Unchecked)];
        assert!(group_done(&unchecked, true) && !group_done(&unchecked, false));
        assert!(!group_done(&[row("TXT", "asuid.juice", "a", RecordStatus::Missing)], true));
        assert!(!group_done(&[], true), "the zone is not made yet");
    }

    #[test]
    fn the_file_holds_what_is_missing_with_full_names() {
        let records = vec![
            row("CNAME", "juice", "app.example.azurecontainerapps.io", RecordStatus::Missing),
            row("TXT", "asuid.juice", "ABC", RecordStatus::Missing),
            row("TXT", "_msft-verify.juice", "a;b\\c", RecordStatus::Unchecked),
            row("NS", "lab", "ns1-01.azure-dns.com", RecordStatus::Missing),
            row("CAA", "@", dns::CAA_VALUE, RecordStatus::Missing),
            row("CNAME", "there", "x.example", RecordStatus::Found),
            row("CNAME", "other", "y.example", RecordStatus::Wrong),
            row("TXT", "later", "", RecordStatus::Waiting),
        ];
        let found = WebAddresses { domain: "contoso.com".into(), provider: None, hosts: vec![], groups: vec![Group { records, ..group(false) }], phase: Phase::Dns, waiting: 0, steps: 0 };
        let file = zone_file(&found);
        assert_eq!(
            file.lines().filter(|l| !l.starts_with(';')).collect::<Vec<_>>(),
            [
                "juice.contoso.com. 300 IN CNAME app.example.azurecontainerapps.io. ; cf_tags=cf-proxied:false",
                "asuid.juice.contoso.com. 300 IN TXT \"ABC\"",
                "_msft-verify.juice.contoso.com. 300 IN TXT \"a;b\\\\c\"",
                "lab.contoso.com. 300 IN NS ns1-01.azure-dns.com.",
                "contoso.com. 300 IN CAA 0 issue \"digicert.com\"",
            ]
        );
    }
}
