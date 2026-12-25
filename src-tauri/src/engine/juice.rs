//! Lab option: OWASP Juice Shop, a web app that is vulnerable on purpose,
//! as the target of the Web App Pen Test Agent in Microsoft Perception.
//!
//! - Juice Shop runs in its own Azure Container Apps environment, the Juice
//!   Shop home (see [`Home`]), under a fixed name: always
//!   one replica, public HTTPS, no Azure identity and no secrets, the image
//!   pinned by digest. Dehydrate and Save cost remove Juice Shop; Dehydrate
//!   keeps the home unless you choose Remove, so the next Hydrate brings
//!   Juice Shop back at the same address and your DNS records keep working.
//! - Perception tests only host names whose owner proves control with a TXT
//!   record `_msft-verify.<host>`, so each person brings their own domain and
//!   DNS. The app never asks for a DNS login: it shows the records to add,
//!   reads them back from public DNS, and connects the host name with Azure's
//!   free managed certificate once Azure accepts it.

use super::journal::Change;
use super::naming::{self, named, Names};
use super::mcp::{needs_put, not_chosen, state, text, wait_ready};
use super::secops::register_provider;
use super::{Inspection, LabOptions, Reversibility, Step, StepCtx, StepInfo, StepMode};
use crate::api::{Method, ARM};
use async_trait::async_trait;
use serde::Serialize;
use serde_json::{json, Value};

pub(super) const APP_API: &str = "api-version=2024-03-01";
/// Juice Shop's published image, pinned to the digest of tag v20.5.0 so it
/// cannot change under the lab.
pub const IMAGE: &str = "docker.io/bkimminich/juice-shop@sha256:c9fee339f833aafdcd7da115c9b99409f2766de5e2882f0267838efafbfedd09";
/// Docker Hub limits anonymous downloads, and the limit clears within an hour.
const DOCKER_HUB: &str = "Docker Hub, where Azure downloads the Juice Shop image, limits anonymous downloads: if that is the cause, wait an hour, then choose Continue hydrating.";

pub const VERSION: &str = "20.5.0";
pub const PORT: u16 = 3000;
/// About US$12 a month while quiet (0.5 vCPU and 1 GiB always on, US list
/// prices); up to about US$40 if it is busy all month.
pub const MONTHLY_USD: u32 = 12;
pub const BUSY_MONTHLY_USD: u32 = 40;
/// Where Juice Shop tells its version (served by retrieveAppVersion).
pub const VERSION_PATH: &str = "/rest/admin/application-version";
pub const CUSTOM_DOMAINS_DOC: &str = "https://learn.microsoft.com/en-us/azure/container-apps/custom-domains-managed-certificates";
pub const PEN_TEST_DOC: &str = "https://learn.microsoft.com/en-us/security/agentic-security/web-app-pen-test-agent-setup";
const NO_HOST: &str = "Not chosen in Lab options: no host name, so Juice Shop answers only at its Azure address.";

/// Juice Shop's home: a resource group and Container Apps environment kept
/// between labs, so Juice Shop comes back at the same address. An empty
/// environment costs nothing; Azure deletes one that stays empty for 90 days,
/// and the next Hydrate then makes a new home (and says the address changed).
///
/// Its names are fixed: in the same home, Juice Shop always gets the same
/// address. A home made before 1.0.62 keeps the names it was made with, and
/// so its address and your DNS records, also for the labs of today.
#[derive(Clone, Debug, PartialEq)]
pub struct Home {
    names: Names,
    subscription_id: String,
}

impl Home {
    /// The homes a subscription can have, of the names of today first.
    pub fn all(subscription_id: &str) -> Vec<Home> {
        [Names::Today, Names::Earlier].map(|names| Home { names, subscription_id: subscription_id.to_owned() }).into()
    }

    /// The homes lab `lab_id` may use in a subscription, the preferred one
    /// first: a lab made before 1.0.62 knows only the one of its time.
    pub fn open_to(lab_id: &str, subscription_id: &str) -> Vec<Home> {
        let mut homes = Home::all(subscription_id);
        homes.retain(|home| super::is_me7(lab_id) || home.names == Names::Earlier);
        homes
    }

    /// The home a lab uses: the first one there is, or else the one its
    /// Hydrate makes.
    pub(super) async fn of(ctx: &StepCtx<'_>) -> Result<Home, String> {
        let mut homes = Home::open_to(&ctx.lab.lab_id, &ctx.lab.subscription_id);
        let there = first_group(ctx.api, homes.iter().map(Home::group_url)).await?;
        Ok(homes.swap_remove(there))
    }

    pub fn group(&self) -> String {
        self.names.name("rg-me7lab-shared")
    }

    pub fn environment(&self) -> String {
        self.names.name("cae-me7lab-juice-home")
    }

    /// Juice Shop itself.
    pub fn app(&self) -> String {
        self.names.name("me7lab-juice-shop")
    }

    /// The second Juice Shop, the one behind Front Door's WAF.
    pub fn waf_app(&self) -> String {
        self.names.name("me7lab-juice-waf")
    }

    fn base(&self) -> String {
        format!("{ARM}/subscriptions/{}/resourceGroups/{}", self.subscription_id, self.group())
    }

    pub fn group_url(&self) -> String {
        format!("{}?{RG_API}", self.base())
    }

    pub fn environment_url(&self) -> String {
        format!("{}/providers/Microsoft.App/managedEnvironments/{}?{APP_API}", self.base(), self.environment())
    }

    fn app_base(&self) -> String {
        format!("{}/providers/Microsoft.App/containerApps/{}", self.base(), self.app())
    }

    /// Juice Shop, as a lab's record names it: its tag names the lab that
    /// runs it.
    pub fn app_url(&self) -> String {
        format!("{}?{APP_API}", self.app_base())
    }

    /// The second Juice Shop: its tag names the lab Front Door serves.
    pub fn waf_app_url(&self) -> String {
        format!("{}/providers/Microsoft.App/containerApps/{}?{APP_API}", self.base(), self.waf_app())
    }

    fn certificates_url(&self) -> String {
        format!("{}/providers/Microsoft.App/managedEnvironments/{}/managedCertificates", self.base(), self.environment())
    }

    fn certificate_url(&self, host: &str) -> String {
        format!("{}/{}?{APP_API}", self.certificates_url(), self.certificate(host))
    }

    /// The managed certificate's name for a host name (names allow letters,
    /// digits and hyphens).
    pub fn certificate(&self, host: &str) -> String {
        let mut name = self.names.name(format!("me7lab-{}", host.replace('.', "-")));
        name.truncate(60);
        name.trim_end_matches('-').to_owned()
    }

    pub fn label(&self) -> String {
        format!("Juice Shop home {} (resource group {})", self.environment(), self.group())
    }

    pub fn app_label(&self) -> String {
        format!("OWASP Juice Shop {}", self.app())
    }

    pub fn waf_app_label(&self) -> String {
        format!("OWASP Juice Shop {}", self.waf_app())
    }

    fn tags(&self) -> Value {
        home_tags(self.names, "juice-shop")
    }

    /// The home's Container Apps environment.
    pub fn environment_body(&self, region: &str) -> Value {
        json!({
            "location": region,
            "tags": self.tags(),
            "properties": { "workloadProfiles": [{ "name": "Consumption", "workloadProfileType": "Consumption" }] }
        })
    }

    /// The certificate belongs to the home, not to a lab: it is free, stays with
    /// the home so the custom domain keeps working, and goes when the home goes.
    pub fn certificate_body(&self, region: &str, host: &str) -> Value {
        json!({
            "location": region,
            "tags": self.tags(),
            "properties": { "subjectName": host, "domainControlValidation": "CNAME" }
        })
    }

    /// The address Juice Shop has in this home, and the home's verification
    /// ID, from its environment.
    pub fn address(&self, env: &Value) -> (String, String) {
        let domain = text(env, "/properties/defaultDomain");
        let fqdn = if domain.is_empty() { String::new() } else { format!("{}.{domain}", self.app()) };
        (fqdn, text(env, "/properties/customDomainConfiguration/customDomainVerificationId"))
    }
}

/// The address (`url`) of a Juice Shop on the lab's record, in whichever home
/// it is, or the one it would have in the home of today.
pub(super) fn recorded_or_first(ctx: &StepCtx<'_>, url: fn(&Home) -> String) -> Result<String, String> {
    let urls: Vec<String> = Home::open_to(&ctx.lab.lab_id, &ctx.lab.subscription_id).iter().map(url).collect();
    for url in &urls {
        if ctx.recorded(url)? {
            return Ok(url.clone());
        }
    }
    Ok(urls.into_iter().next().unwrap_or_default())
}

/// What else lives in the home: the DNS zone of [`super::targets`].
impl Home {
    /// The DNS zone `zone` in the home's resource group.
    pub(super) fn zone_base(&self, zone: &str) -> String {
        format!("{}/providers/Microsoft.Network/dnsZones/{zone}", self.base())
    }

    pub(super) fn zone_tags(&self) -> Value {
        self.tags()
    }
}

/// Marks a home (Juice Shop's or Front Door's) as the app's. Deliberately
/// not the tag that marks one lab's objects for the leftover search and the
/// other-labs check.
const HOME_TAG: &str = "me7lab-home";

/// On the home's resource group: Juice Shop's last address, so a new home can
/// say the address changed.
const ADDRESS_TAG: &str = "me7lab-juice-address";

/// The tags of a home of `kind`, with the names it is made with.
pub(super) fn home_tags(names: Names, kind: &str) -> Value {
    json!({ (names.name(HOME_TAG)): kind, "managed-by": names.name("Microsoft ME7 Lab Hydrator") })
}

/// The value of a home's tag, of either time.
fn home_tag(group: &Value, tag: &str) -> String {
    [Names::Today, Names::Earlier].iter().map(|names| text(group, &format!("/tags/{}", names.name(tag)))).find(|v| !v.is_empty()).unwrap_or_default()
}

/// The kind of home a resource group is ("juice-shop", "juice-waf"), empty
/// when the app did not make it.
pub(super) fn home_kind(group: &Value) -> String {
    home_tag(group, HOME_TAG)
}

/// Which of a lab's homes to use, by their resource groups in order of
/// preference: the first one the app made that is not being deleted, or 0.
/// A lab with one home to use needs no look.
pub(super) async fn first_group(api: &dyn super::Api, groups: impl ExactSizeIterator<Item = String>) -> Result<usize, String> {
    if groups.len() > 1 {
        for (i, url) in groups.enumerate() {
            let group = api.get_opt(&url).await.map_err(|e| e.to_string())?;
            if group.is_some_and(|g| !home_kind(&g).is_empty() && text(&g, "/properties/provisioningState") != "Deleting") {
                return Ok(i);
            }
        }
    }
    Ok(0)
}

/// The lab's record notes the home under this id. Dehydrate offers Remove or
/// Keep for next time, and keeps it unless you choose Remove.
pub const HOME_STEP: &str = "juice-home";
pub const STEP: &str = "juice-shop";
const RG_API: &str = "api-version=2021-04-01";

/// Where 1.0.20 to 1.0.22 ran Juice Shop: its own environment in the lab
/// resource group. The first Hydrate after the update moves it to the home.
pub fn old_environment_name(lab_id: &str) -> String {
    named(lab_id, format!("cae-me7lab-{lab_id}-juice"))
}

pub fn old_app_name(lab_id: &str) -> String {
    named(lab_id, format!("me7lab-{lab_id}-juice"))
}

/// The full host name to test, such as juice.contoso.com, when both fields are set.
pub fn host_name(options: &LabOptions) -> Option<String> {
    let (host, domain) = (options.juice_host.trim(), options.juice_domain.trim().trim_end_matches('.'));
    (!host.is_empty() && !domain.is_empty()).then(|| format!("{host}.{domain}").to_ascii_lowercase())
}

pub(super) fn valid_label(label: &str) -> bool {
    !label.is_empty() && label.len() <= 63 && !label.starts_with('-') && !label.ends_with('-') && label.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The rules for the three Juice Shop fields; the window applies the same ones.
pub fn check_options(options: &LabOptions) -> Result<(), String> {
    let domain = options.juice_domain.trim().trim_end_matches('.');
    let host = options.juice_host.trim();
    if !domain.is_empty() {
        if domain.contains("://") || domain.contains('/') || domain.contains(':') {
            return Err("Enter the domain alone, such as contoso.com, without https:// or a path.".into());
        }
        if domain.len() > 253 || domain.split('.').count() < 2 || !domain.split('.').all(valid_label) {
            return Err("Enter a domain such as contoso.com: lowercase letters, digits and hyphens, with a dot.".into());
        }
    }
    if !host.is_empty() && !valid_label(host) {
        return Err("Enter one host name label, such as juice: lowercase letters, digits and hyphens, no dots.".into());
    }
    if domain.is_empty() != host.is_empty() {
        return Err("Enter both the domain and the host name for Juice Shop, or leave both empty.".into());
    }
    let token = options.juice_token.trim();
    if token.len() > 255 || !token.chars().all(|c| c.is_ascii_graphic() && c != '"') {
        return Err("Paste Perception's token as it is shown: at most 255 characters, no spaces or quotes.".into());
    }
    Ok(())
}

fn chosen(ctx: &StepCtx<'_>) -> bool {
    ctx.lab.options.juice_shop
}

fn old_app_url(ctx: &StepCtx<'_>) -> String {
    format!("{}/providers/Microsoft.App/containerApps/{}?{APP_API}", ctx.lab.rg_url(), old_app_name(&ctx.lab.lab_id))
}

fn old_environment_url(ctx: &StepCtx<'_>) -> String {
    format!("{}/providers/Microsoft.App/managedEnvironments/{}?{APP_API}", ctx.lab.rg_url(), old_environment_name(&ctx.lab.lab_id))
}

/// The other lab that still runs the shared Juice Shop app, if any: the lab
/// its tag names, while that lab's resource group is there or this computer
/// has its Juice Shop step done. A lab that is gone left it to be taken over.
async fn live_owner(ctx: &StepCtx<'_>, app: &Value) -> Result<Option<String>, String> {
    owner_of(ctx, app, STEP).await
}

/// The other lab that still uses a shared app this lab's `step` runs (see
/// `live_owner`).
pub(super) async fn owner_of(ctx: &StepCtx<'_>, app: &Value, step: &str) -> Result<Option<String>, String> {
    let owner = naming::lab_of(app).to_owned();
    if owner == ctx.lab.lab_id || !super::is_lab_id(&owner) {
        return Ok(None);
    }
    for other in &ctx.lab.other_labs {
        if other.lab_id == owner && super::plan::has_built(ctx.journal, &owner, step)? {
            return Ok(Some(owner));
        }
    }
    Ok(lab_group_there(ctx.api, &ctx.lab.subscription_id, &owner).await?.then_some(owner))
}

/// Whether a lab still has its resource group in this subscription.
pub(super) async fn lab_group_there(api: &dyn super::Api, subscription: &str, lab_id: &str) -> Result<bool, String> {
    let group = api.get_opt(&format!("{ARM}/subscriptions/{subscription}/resourcegroups/{}?{RG_API}", named(lab_id, format!("rg-me7lab-{lab_id}")))).await?;
    Ok(group.is_some_and(|g| text(&g, "/properties/provisioningState") != "Deleting"))
}

/// Why this lab cannot take the shared Juice Shop app.
fn in_use_by(app: &str, owner: &str) -> String {
    format!("Juice Shop {app} is still used by lab {owner}, and one Juice Shop serves one lab. Dehydrate lab {owner} first, or turn Juice Shop off in this lab's options.")
}

pub fn app_body(lab_id: &str, region: &str, environment_id: &str, custom_domains: &[Value]) -> Value {
    json!({
        "location": region,
        "tags": { (naming::tag(lab_id)): lab_id },
        "properties": {
            "environmentId": environment_id,
            "configuration": {
                "activeRevisionsMode": "Single",
                "ingress": { "external": true, "targetPort": PORT, "transport": "auto", "allowInsecure": false, "customDomains": custom_domains }
            },
            "template": {
                "containers": [{ "name": "juice-shop", "image": IMAGE, "resources": { "cpu": 0.5, "memory": "1Gi" } }],
                "scale": { "minReplicas": 1, "maxReplicas": 1 }
            }
        }
    })
}

pub(super) fn custom_domains(app: &Value) -> Vec<Value> {
    app.pointer("/properties/configuration/ingress/customDomains").and_then(Value::as_array).cloned().unwrap_or_default()
}

/// Whether the app serves `host` with a certificate.
pub fn host_bound(app: &Value, host: &str) -> bool {
    custom_domains(app).iter().any(|d| text(d, "/name").eq_ignore_ascii_case(host) && text(d, "/bindingType") == "SniEnabled" && !text(d, "/certificateId").is_empty())
}

// ------------------------------------------------------------ DNS records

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

/// The three records, before anything is looked up.
pub fn expected_records(options: &LabOptions, app_fqdn: &str, verification_id: &str) -> Vec<DnsRecord> {
    let Some(host) = host_name(options) else { return Vec::new() };
    let label = options.juice_host.trim().to_ascii_lowercase();
    let token = options.juice_token.trim();
    let row = |kind, name: String, fqdn: String, value: &str, required| DnsRecord {
        kind, name, fqdn, value: value.to_owned(), required, status: RecordStatus::Waiting, seen: Vec::new(), note: String::new(),
    };
    let mut rows = vec![
        row("CNAME", label.clone(), host.clone(), app_fqdn, true),
        row("TXT", format!("asuid.{label}"), format!("asuid.{host}"), verification_id, true),
        row("TXT", format!("_msft-verify.{label}"), format!("_msft-verify.{host}"), token, !token.is_empty()),
    ];
    for r in &mut rows {
        r.note = note(r);
    }
    rows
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
            "Points at {} now, not at Juice Shop. At your DNS provider, edit this CNAME and replace its value with the one shown (keep it DNS only).",
            record.seen.join(", ")
        ),
        RecordStatus::Wrong if record.kind == "NS" => format!(
            "This name already belongs to another DNS zone, at {}. If something of yours uses that zone, choose another name for the vulnerable web apps in Lab options. If it is left over from an earlier lab, replace its NS records with the ones shown.",
            record.seen.join(", ")
        ),
        RecordStatus::Wrong => format!("Has {} now. At your DNS provider, change its value to the one shown.", record.seen.join(", ")),
        RecordStatus::Addresses => "The name answers with addresses instead of a CNAME. In Cloudflare, edit this record and set Proxy status to DNS only (grey cloud); elsewhere, delete the A record and add this CNAME.".into(),
        RecordStatus::Unchecked if record.kind == "NS" => "Couldn't ask public DNS from this network. This step is done once a network that lets the app reach cloudflare-dns.com or dns.google shows the record.".into(),
        RecordStatus::Unchecked => "Couldn't ask public DNS from this network. Azure's own check still decides when the host name can be connected.".into(),
        RecordStatus::Waiting if record.name.starts_with("_dnsauth.") => "Shown once Front Door is ready.".into(),
        RecordStatus::Waiting if record.kind == "CNAME" || record.name.starts_with("asuid.") => "Shown once Juice Shop runs.".into(),
        RecordStatus::Waiting => "Optional here: in Perception > Approved targets, add the host name and copy its token, then paste it in the box below.".into(),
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
pub(super) async fn resolve(name: &str, kind: &str) -> Option<Answer> {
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

#[cfg(test)]
pub(super) async fn resolve(_name: &str, _kind: &str) -> Option<Answer> {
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
pub(super) async fn caa_check(host: &str, domain: &str) -> Option<DnsRecord> {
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

/// Juice Shop's address and Azure's domain verification ID: from Juice Shop
/// when it runs, otherwise from its home, where the address is fixed (the
/// app's name on the home's domain) and the ID is the same. So a Hydrate
/// after Dehydrate reads the records as they are before Juice Shop is back.
async fn address(ctx: &StepCtx<'_>) -> Result<(String, String), String> {
    let home = Home::of(ctx).await?;
    if let Some(app) = ctx.api.get_opt(&home.app_url()).await? {
        let fqdn = text(&app, "/properties/configuration/ingress/fqdn");
        if !fqdn.is_empty() {
            return Ok((fqdn, text(&app, "/properties/customDomainVerificationId")));
        }
    }
    Ok(match ctx.api.get_opt(&home.environment_url()).await? {
        Some(env) if state(&env) == "Succeeded" => home.address(&env),
        _ => (String::new(), String::new()),
    })
}

/// The lab's records and their state now; empty when Juice Shop has no host name.
pub async fn current_records(ctx: &StepCtx<'_>) -> Result<Vec<DnsRecord>, String> {
    let Some(host) = host_name(&ctx.lab.options).filter(|_| chosen(ctx)) else { return Ok(Vec::new()) };
    let (fqdn, verification) = address(ctx).await?;
    let mut records = expected_records(&ctx.lab.options, &fqdn, &verification);
    if !fqdn.is_empty() {
        let domain = ctx.lab.options.juice_domain.trim().trim_end_matches('.').to_ascii_lowercase();
        let (_, caa) = futures_util::future::join(look_up(&mut records), caa_check(&host, &domain)).await;
        records.extend(caa);
    }
    Ok(records)
}

/// Azure's own check of the host name.
pub struct Analysis {
    pub accepted: bool,
    /// Another container app already uses the host name: waiting does not help.
    pub conflict: bool,
    /// What Azure says when it does not accept it.
    pub why: String,
}

pub fn analysis(body: &Value) -> Analysis {
    let conflict = body.get("hasConflictOnManagedEnvironment").and_then(Value::as_bool) == Some(true) || !text(body, "/conflictingContainerAppResourceId").is_empty();
    let why = match text(body, "/customDomainVerificationFailureInfo/message") {
        m if !m.is_empty() => m,
        _ if conflict => "another container app already uses this host name".into(),
        _ => "the CNAME or asuid record is not visible to Azure yet".into(),
    };
    Analysis { accepted: text(body, "/customDomainVerificationTest") == "Passed" && !conflict, conflict, why }
}

/// Azure's check of `host` for the container app at `app` (its address
/// without api-version).
async fn azure_accepts(ctx: &StepCtx<'_>, app: &str, host: &str) -> Result<Analysis, String> {
    let url = format!("{app}/listCustomHostNameAnalysis?customHostname={host}&{APP_API}");
    let body = ctx.api.call(Method::Post, &url, None).await.map_err(|e| e.to_string())?;
    Ok(analysis(&body))
}

/// How long to wait for Azure to see new DNS records: public DNS shows a
/// change at once, Azure's DNS can keep the old answer for a few minutes.
const ACCEPT_TRIES: u32 = 20;

/// Waits until Azure accepts the host name for the container app at `app`, up
/// to about 10 minutes. `advice`: what to do when it does not.
pub(super) async fn wait_accepted(ctx: &StepCtx<'_>, app: &str, host: &str, advice: &str) -> Result<(), String> {
    let mut why = String::new();
    for attempt in 0..ACCEPT_TRIES {
        let check = azure_accepts(ctx, app, host).await?;
        if check.accepted {
            return Ok(());
        }
        if check.conflict {
            return Err(format!("Azure can't connect {host}: {}. Remove the host name from the other container app, or choose another host name in Lab options, then choose Continue hydrating.", check.why));
        }
        why = check.why;
        if attempt % 2 == 0 {
            ctx.note(format!(
                "Azure doesn't see the records for {host} yet ({why}). A DNS change can take a few minutes to reach Azure; the app checks every 30 seconds, for up to 10 minutes."
            ));
        }
        super::stop::pause(&ctx.lab.lab_id, super::POLL * 3).await?;
    }
    // Two texts: what happened, and what to do for this app.
    Err([format!("Azure still can't connect {host} after 10 minutes: {why}."), advice.to_owned()].join(" "))
}

/// What to do when Azure does not accept Juice Shop's host name.
const NOT_ACCEPTED: &str = "Check the records on the step before: the CNAME must point straight at Juice Shop and be DNS only (not proxied). Then choose Continue hydrating.";
/// What to do when Azure cannot give Juice Shop's host name a certificate.
const NOT_ISSUED: &str = "Check that the CNAME points straight at Juice Shop and is DNS only (not proxied), and that no CAA record at your domain leaves out digicert.com. Then choose Continue hydrating: the app asks for a new certificate.";

/// Whether the home keeps a certificate for `host` that Azure issued.
async fn kept_certificate(ctx: &StepCtx<'_>, home: &Home, host: &str) -> Result<bool, String> {
    Ok(ctx.api.get_opt(&home.certificate_url(host)).await?.is_some_and(|c| state(&c) == "Succeeded"))
}

// ------------------------------------------------------------ helpers

/// Asks Juice Shop for its version.
pub(super) async fn version_at(origin: &str) -> Result<String, String> {
    version_within(origin, 30).await
}

/// Asks Juice Shop for its version, waiting at most `seconds`.
#[cfg(not(test))]
pub(super) async fn version_within(origin: &str, seconds: u64) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(seconds))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;
    let reply = client.get(format!("{origin}{VERSION_PATH}")).send().await.map_err(|e| format!("could not reach it ({})", chain(&e)))?;
    let status = reply.status();
    let body: Value = reply.json().await.map_err(|_| format!("answered {status} without Juice Shop's version"))?;
    Ok(text(&body, "/version"))
}

#[cfg(test)]
pub(super) async fn version_within(_origin: &str, _seconds: u64) -> Result<String, String> {
    Ok(VERSION.into())
}

/// Asks Juice Shop at `host` for its version through the address public DNS
/// gives, past this computer's own DNS, which may keep an old answer (such as
/// "no such name" for a record added with a placeholder value).
#[cfg(not(test))]
pub(super) async fn version_by_public_dns(host: &str, seconds: u64) -> Result<String, String> {
    let answer = resolve(host, "A").await.ok_or("public DNS could not be asked")?;
    let address: std::net::IpAddr = answer.addresses.iter().find_map(|a| a.parse().ok()).ok_or("public DNS has no address for it")?;
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(seconds))
        .redirect(reqwest::redirect::Policy::none())
        .resolve(host, std::net::SocketAddr::new(address, 443))
        .build()
        .map_err(|e| e.to_string())?;
    let reply = client.get(format!("https://{host}{VERSION_PATH}")).send().await.map_err(|e| format!("could not reach it ({})", chain(&e)))?;
    let status = reply.status();
    let body: Value = reply.json().await.map_err(|_| format!("answered {status} without Juice Shop's version"))?;
    Ok(text(&body, "/version"))
}

#[cfg(test)]
pub(super) async fn version_by_public_dns(_host: &str, _seconds: u64) -> Result<String, String> {
    Err(String::new())
}

/// An error with its causes: a refused certificate shows only in a cause.
#[cfg(not(test))]
pub(super) fn chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

/// Waits until `origin` answers with Juice Shop's version (it starts, or DNS and the certificate settle).
async fn wait_for_version(ctx: &StepCtx<'_>, origin: &str, tries: u32, waiting: &str) -> Result<(), String> {
    let mut last = String::new();
    for _ in 0..tries {
        match version_at(origin).await {
            Ok(v) if v == VERSION => return Ok(()),
            Ok(v) => last = format!("answered version {v:?}"),
            Err(e) => last = e,
        }
        ctx.note(waiting);
        super::stop::pause(&ctx.lab.lab_id, super::POLL).await?;
    }
    Err(format!("{origin} did not answer as Juice Shop {VERSION}: {last}. Choose Continue hydrating in a few minutes."))
}

// ------------------------------------------------------------ steps

/// Your Juice Shop home, made when it is not there: (the environment, made
/// now, Juice Shop's address before). The lab's record notes it so Dehydrate
/// can offer Remove; it keeps it unless you choose so.
async fn open_home(ctx: &StepCtx<'_>, home: &Home) -> Result<(Value, bool, Option<String>), String> {
    let (group, environment) = (home.group(), home.environment());
    let rg_url = home.group_url();
    let rg = ctx.api.get_opt(&rg_url).await?;
    let previous = rg.as_ref().map(|g| home_tag(g, ADDRESS_TAG)).filter(|a| !a.is_empty());
    match &rg {
        Some(g) if text(g, "/properties/provisioningState") == "Deleting" => {
            return Err(format!("Your Juice Shop home's resource group {group} is being deleted. Choose Continue hydrating in a few minutes: the app then makes a new home."));
        }
        Some(g) if home_kind(g).is_empty() => {
            return Err(format!("A resource group named {group} exists, but Microsoft ME7 Lab Hydrator did not make it, so the app leaves it alone. Rename or delete it in the Azure portal, then choose Continue hydrating."));
        }
        Some(_) => {}
        None => {
            let body = json!({ "location": ctx.lab.options.region, "tags": home.tags() });
            ctx.api.call(Method::Put, &rg_url, Some(body)).await.map_err(|e| e.to_string())?;
        }
    }
    let env_url = home.environment_url();
    let existing = ctx.api.get_opt(&env_url).await?;
    let made = existing.is_none();
    let env = match existing {
        Some(env) if state(&env) == "Succeeded" => env,
        Some(env) if super::mcp::deleting(&env) => {
            return Err(format!("Your Juice Shop home {environment} is being deleted. Choose Continue hydrating in a few minutes: the app then makes a new home."));
        }
        existing => {
            if needs_put(existing.as_ref()) {
                let region = existing.as_ref().map(|e| text(e, "/location")).filter(|l| !l.is_empty()).unwrap_or_else(|| ctx.lab.options.region.clone());
                ctx.api.call(Method::Put, &env_url, Some(home.environment_body(&region))).await.map_err(|e| e.to_string())?;
                // On the record before the wait, which can be stopped.
                if made {
                    record_home(ctx, home)?;
                }
            }
            wait_ready(ctx, &env_url, "Your Juice Shop home", 20).await?
        }
    };
    record_home(ctx, home)?;
    Ok((env, made, previous))
}

fn record_home(ctx: &StepCtx<'_>, home: &Home) -> Result<(), String> {
    let env_url = home.environment_url();
    if !ctx.recorded(&env_url)? {
        ctx.journal.record(&ctx.lab.lab_id, HOME_STEP, &Change::Created { label: home.label(), delete_url: env_url, purge_url: None })?;
    }
    Ok(())
}

/// Dehydrate's line for the home when it stays.
pub const HOME_KEPT: &str = "Kept: Juice Shop's home stays for next time, at no cost while empty, so Juice Shop comes back at the same address and your DNS records keep working. Azure removes an environment left empty for 90 days; the next Hydrate then makes a new one and shows the new CNAME. To remove it, choose Dehydrate lab again and Remove.";

/// Dehydrate's line for the DNS records while the home stays.
pub const DNS_KEPT: &str = "Left as is: keep these records at your DNS provider. The Juice Shop home stays, so the next Hydrate brings Juice Shop back at the same address.";

/// Dehydrate's line for the DNS records once the home is gone too.
pub fn dns_remove_hint(label: &str) -> String {
    let host = label.strip_prefix("DNS records for ").unwrap_or(label);
    format!("At your DNS provider, remove the CNAME, the asuid TXT and the _msft-verify TXT records for {host}: Juice Shop and its home are gone, so they point at nothing.")
}

/// Once Dehydrate removed the Juice Shop home, its resource group is left
/// with nothing in it: delete the group too, but only when the app made it
/// (its tag) and it holds nothing but the home. Some when it is gone or
/// going, with the DNS zones that went with it.
pub async fn remove_empty_home_group(api: &dyn crate::api::Api, home: &Home) -> Result<Option<Vec<String>>, String> {
    let Some(group) = api.get_opt(&home.group_url()).await.map_err(|e| e.to_string())? else {
        return Ok(Some(vec![]));
    };
    if home_kind(&group).is_empty() {
        return Ok(None);
    }
    if text(&group, "/properties/provisioningState") == "Deleting" {
        return Ok(Some(vec![]));
    }
    let inside = api.list(&format!("{}/resources?{RG_API}", home.base())).await.map_err(|e| e.to_string())?;
    let mut zones = vec![];
    for resource in &inside {
        let id = text(resource, "/id").to_ascii_lowercase();
        match id.split_once("/dnszones/") {
            Some((_, zone)) if !home_kind(resource).is_empty() => zones.push(zone.to_owned()),
            // Azure may still list the home for a moment after deleting it.
            None if id.contains(&format!("/managedenvironments/{}", home.environment())) => {}
            _ => return Ok(None),
        }
    }
    api.delete(&home.group_url()).await.map_err(|e| e.to_string())?;
    Ok(Some(zones))
}

/// Takes Juice Shop out of the lab resource group, where 1.0.20 to 1.0.22
/// ran it, once it runs in the home. True when there was something to move.
async fn remove_old_place(ctx: &StepCtx<'_>) -> Result<bool, String> {
    let (app, env) = (old_app_url(ctx), old_environment_url(ctx));
    let found = ctx.get_opt_registered(&app).await?.is_some() | ctx.get_opt_registered(&env).await?.is_some();
    if !found {
        return Ok(false);
    }
    ctx.note("Removing Juice Shop's old place in the lab resource group…");
    for url in [&app, &env] {
        let gone = async {
            ctx.api.delete(url).await.map_err(|e| e.to_string())?;
            // The environment can go only once its app is gone.
            for _ in 0..36 {
                if ctx.api.get_opt(url).await?.is_none() {
                    return Ok(());
                }
                super::stop::pause(&ctx.lab.lab_id, std::time::Duration::from_secs(10)).await?;
            }
            Err::<(), String>("Azure is still deleting it".into())
        }
        .await;
        match gone {
            Ok(()) => {
                for entry in ctx.journal.open_entries(&ctx.lab.lab_id)? {
                    if matches!(&entry.change, Change::Created { delete_url, .. } if delete_url.eq_ignore_ascii_case(url)) {
                        ctx.journal.mark_undone(entry.id)?;
                    }
                }
            }
            Err(e) => {
                ctx.note(format!("The old Juice Shop place is not removed yet ({e}): Dehydrate removes it."));
                break;
            }
        }
    }
    Ok(true)
}

pub struct JuiceShop;

#[async_trait]
impl Step for JuiceShop {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: STEP, stage: "Security operations", title: "Run OWASP Juice Shop for Perception's pen test",
            why: "Perception's Web App Pen Test Agent needs a web app on the internet that you own. OWASP Juice Shop is a shop app that is vulnerable on purpose, made for this kind of test. It runs in your Juice Shop home, its own Azure Container Apps environment outside the lab, always on, with no Azure identity and no secrets, so a break-in reaches nothing else of the lab. Dehydrate removes Juice Shop but keeps the home (free while empty), so the next Hydrate brings it back at the same address and your DNS records keep working.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: PEN_TEST_DOC,
            portal_url: None,
            depends_on: &["resource-group"], est_monthly_usd: MONTHLY_USD,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(ctx) {
            let url = if ctx.recorded(&old_app_url(ctx))? { old_app_url(ctx) } else { recorded_or_first(ctx, Home::app_url)? };
            return not_chosen(ctx, &url, "Juice Shop");
        }
        let home = Home::of(ctx).await?;
        let (group, environment, name) = (home.group(), home.environment(), home.app());
        let env = ctx.get_opt_registered(&home.environment_url()).await?;
        let old = ctx.get_opt_registered(&old_app_url(ctx)).await?;
        let app = if env.is_some() { ctx.get_opt_registered(&home.app_url()).await? } else { None };
        let mut changes = Vec::new();
        match &env {
            None => changes.push(format!(
                "Create your Juice Shop home {environment} in resource group {group} ({}): Dehydrate keeps it, free while empty, so Juice Shop comes back at the same address and your DNS records keep working",
                ctx.lab.options.region
            )),
            Some(e) if super::mcp::deleting(e) => changes.push(format!("Wait for the Juice Shop home {environment} to finish deleting, then make a new one (Juice Shop then gets a new address)")),
            Some(e) if state(e) != "Succeeded" => changes.push(super::mcp::finish_or_again(&format!("Juice Shop home {environment}"), e)),
            Some(_) if app.is_none() => changes.push(format!("Use your Juice Shop home {environment} from earlier: Juice Shop comes back at the same address, so your DNS records keep working")),
            Some(_) => {}
        }
        if old.is_some() {
            changes.push(format!("Move Juice Shop out of {} into the home: its address changes one last time, so update the CNAME once", ctx.lab.resource_group()));
        }
        match &app {
            Some(app) if state(app) == "Succeeded" && naming::lab_of(app) != ctx.lab.lab_id => {
                if let Some(owner) = live_owner(ctx, app).await? {
                    return Ok(Inspection::Blocked { reason: in_use_by(&name, &owner) });
                }
                changes.push(format!("Take over Juice Shop {name}, left by an earlier lab, for this lab"));
            }
            Some(app) if state(app) == "Succeeded" && text(app, "/properties/template/containers/0/image") != IMAGE => {
                changes.push(format!("Update Juice Shop {name} to version {VERSION}"));
            }
            Some(app) if state(app) == "Succeeded" && !text(app, "/properties/configuration/ingress/fqdn").is_empty() => {
                if changes.is_empty() {
                    return Ok(Inspection::Done {
                        evidence: format!("Juice Shop {VERSION} runs at https://{} in your Juice Shop home.", text(app, "/properties/configuration/ingress/fqdn")),
                    });
                }
            }
            Some(app) => changes.push(super::mcp::finish_or_again(&format!("Juice Shop {name}"), app)),
            None => changes.push(format!("Run OWASP Juice Shop {VERSION} there as {name}: public, always on, about US${MONTHLY_USD} a month while the lab runs")),
        }
        Ok(Inspection::Needed { changes })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let id = ctx.lab.lab_id.clone();
        register_provider(ctx, "Microsoft.App").await?;
        let home = Home::of(ctx).await?;
        let (env, made, previous) = open_home(ctx, &home).await?;
        let env_id = text(&env, "/id");
        // Juice Shop runs where its home is, whatever this lab's region.
        let region = Some(text(&env, "/location")).filter(|l| !l.is_empty()).unwrap_or_else(|| ctx.lab.options.region.clone());

        let url = home.app_url();
        let existing = ctx.api.get_opt(&url).await?;
        if let Some(app) = &existing {
            if let Some(owner) = live_owner(ctx, app).await? {
                return Err(in_use_by(&home.app(), &owner));
            }
        }
        let current = existing.as_ref().is_some_and(|app| {
            state(app) == "Succeeded" && text(app, "/properties/template/containers/0/image") == IMAGE && naming::lab_of(app) == id
        });
        let app = if current && ctx.recorded(&url)? {
            existing.expect("checked above")
        } else {
            // Recorded for this lab even when an earlier lab made it: this
            // lab's Dehydrate removes it.
            let entry = if !ctx.recorded(&url)? {
                Some(ctx.record_first(&Change::Created { label: home.app_label(), delete_url: url.clone(), purge_url: None })?)
            } else {
                None
            };
            // Writing it again keeps the host names already connected.
            let domains = existing.as_ref().map(custom_domains).unwrap_or_default();
            if let Err(e) = ctx.api.call(Method::Put, &url, Some(app_body(&id, &region, &env_id, &domains))).await {
                if let Some(entry) = entry {
                    ctx.abandon(entry, &e)?;
                }
                let e = e.to_string();
                let lower = e.to_ascii_lowercase();
                // Only an image that could not be pulled: other errors name the image too.
                let pull = lower.contains("toomanyrequests") || ["pull", "manifest", "unauthorized", "not found"].iter().any(|w| lower.contains("image") && lower.contains(w));
                return Err(if pull { format!("{e} {DOCKER_HUB}") } else { e });
            }
            wait_ready(ctx, &url, "Juice Shop", 15).await.map_err(|e| {
                // A pull Docker Hub limited often leaves no reason at all, or
                // keeps the app "being created" until the wait runs out.
                let lower = e.to_ascii_lowercase();
                let named = ["toomanyrequests", "pull", "manifest", "image"].iter().any(|w| lower.contains(w));
                if named || lower.contains("gave no reason") || lower.contains("still being created") {
                    format!("{e} {DOCKER_HUB}")
                } else {
                    e
                }
            })?
        };
        let fqdn = text(&app, "/properties/configuration/ingress/fqdn");
        if fqdn.is_empty() {
            return Err("Juice Shop has no public address yet. Choose Continue hydrating in a minute.".into());
        }
        let moved = remove_old_place(ctx).await?;
        let origin = format!("https://{fqdn}");
        ctx.set_output("juiceShopUrl", &origin)?;
        wait_for_version(ctx, &origin, 18, "Waiting for Juice Shop to start…").await?;
        // Kept on the home, so a later new home can say the address changed.
        let tags = json!({ "operation": "Merge", "properties": { "tags": { (home.names.name(ADDRESS_TAG)): fqdn } } });
        if let Err(e) = ctx.api.call(Method::Patch, &format!("{}/providers/Microsoft.Resources/tags/default?{RG_API}", home.base()), Some(tags)).await {
            ctx.note(format!("Could not note Juice Shop's address on its home ({e}); nothing else depends on it."));
        }
        // Two texts: where it runs is one of several sentences of its own.
        Ok([format!("OWASP Juice Shop {VERSION} answers at {origin}."), where_it_runs(made, moved, previous.as_deref(), &fqdn)].join(" "))
    }
}

/// What a person needs to know about the address after Juice Shop starts.
pub fn where_it_runs(made: bool, moved: bool, previous: Option<&str>, fqdn: &str) -> String {
    if moved {
        return "Juice Shop moved to your Juice Shop home, so its address changed one last time: at your DNS provider, change the CNAME's value to the new one the next step shows. From now on it stays the same.".into();
    }
    match (made, previous) {
        (true, Some(old)) if !old.eq_ignore_ascii_case(fqdn) => format!(
            "Your Juice Shop home from before was gone (Azure removes one that stays empty for 90 days, or it was deleted), so the app made a new one and the address changed from {old}: at your DNS provider, change the CNAME's value to the new one the next step shows."
        ),
        (true, _) => "This is your new Juice Shop home: Dehydrate keeps it, so Juice Shop comes back at this address and the DNS records you add keep working.".into(),
        (false, _) => "Found your Juice Shop home from earlier: Juice Shop is back at the same address, so your DNS records keep working.".into(),
    }
}

pub struct JuiceDns;

#[async_trait]
impl Step for JuiceDns {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "juice-dns", stage: "Security operations", title: "Add Juice Shop's DNS records at your DNS provider",
            why: "Your host name must point at Juice Shop before Azure can give it a certificate, and Perception tests only host names whose owner added its TXT record. The records go in your own domain's DNS (Cloudflare, GoDaddy, Azure DNS or your company's DNS team); the app never asks for a DNS login. It reads public DNS by itself and marks this step done when the records are there; a run that is still going then connects your host name, and after the run has ended Continue hydrating does.",
            mode: StepMode::Guided, reversibility: Reversibility::Partial,
            learn_url: CUSTOM_DOMAINS_DOC,
            portal_url: Some("https://security.microsoft.com/"),
            depends_on: &[STEP], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(ctx) {
            return Ok(Inspection::Done { evidence: "Not chosen in Lab options.".into() });
        }
        let Some(host) = host_name(&ctx.lab.options) else { return Ok(Inspection::Done { evidence: NO_HOST.into() }) };
        let records = current_records(ctx).await?;
        if records.first().is_none_or(|r| r.value.is_empty()) {
            return Ok(Inspection::Needed { changes: vec![format!("Add a CNAME and two TXT records for {host} at your DNS provider")] });
        }
        let missing: Vec<&DnsRecord> = records.iter().filter(|r| r.required && r.status != RecordStatus::Found).collect();
        if missing.is_empty() {
            return Ok(Inspection::Done { evidence: format!("Public DNS has the records for {host}.{}", what_next(ctx, &host).await) });
        }
        // Public DNS can't be asked from here: Azure's own check decides.
        let home = Home::of(ctx).await?;
        if missing.iter().all(|r| r.status == RecordStatus::Unchecked) && ctx.api.get_opt(&home.app_url()).await?.is_some() && azure_accepts(ctx, &home.app_base(), &host).await?.accepted {
            return Ok(Inspection::Done { evidence: format!("Azure sees the records for {host}.{}", what_next(ctx, &host).await) });
        }
        Ok(Inspection::Needed {
            changes: missing.iter().map(|r| format!("{} {} → {}: {}", r.kind, r.name, r.value, r.note.trim_end_matches('.'))).collect(),
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        if let Some(host) = host_name(&ctx.lab.options) {
            let label = ctx.lab.options.juice_host.trim().to_ascii_lowercase();
            ctx.record(Change::Manual {
                label: format!("DNS records for {host}"),
                undo_hint: format!("The CNAME {label}, the TXT asuid.{label} and the TXT _msft-verify.{label} at your DNS provider. Keep them while you keep the Juice Shop home; Dehydrate says when to remove them."),
                portal_url: CUSTOM_DOMAINS_DOC.into(),
            })?;
        }
        Ok("Waiting for your DNS records.".into())
    }

    async fn records(&self, ctx: &StepCtx<'_>) -> Result<Vec<DnsRecord>, String> {
        current_records(ctx).await
    }

    fn waiting_text(&self) -> Option<&'static str> {
        Some(DNS_WAITING)
    }

    fn verify_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_secs(30)
    }
}

pub struct JuiceDomain;

#[async_trait]
impl Step for JuiceDomain {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "juice-domain", stage: "Security operations", title: "Connect your host name to Juice Shop with a free certificate",
            why: "Azure connects your host name to Juice Shop and gives it a free managed certificate, so Perception can test https://your-host-name. The certificate usually takes 5 to 15 minutes, at most about 20. Until this step is done, your host name does not open in a browser: a connection error such as ERR_CONNECTION_RESET is expected. The certificate stays in the Juice Shop home, so the next Hydrate connects your host name again in about a minute (or asks for a new certificate if the kept one ran out).",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: CUSTOM_DOMAINS_DOC,
            portal_url: None,
            depends_on: &["juice-dns"], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(ctx) {
            return Ok(Inspection::Done { evidence: "Not chosen in Lab options.".into() });
        }
        let Some(host) = host_name(&ctx.lab.options) else { return Ok(Inspection::Done { evidence: NO_HOST.into() }) };
        let home = Home::of(ctx).await?;
        let app = ctx.api.get_opt(&home.app_url()).await?;
        let others: Vec<String> = app.iter().flat_map(custom_domains).map(|d| text(&d, "/name")).filter(|n| !n.eq_ignore_ascii_case(&host)).collect();
        let bound = app.as_ref().is_some_and(|a| host_bound(a, &host));
        if bound && others.is_empty() {
            return Ok(Inspection::Done { evidence: format!("https://{host} serves Juice Shop with Azure's free certificate. In Perception > Approved targets, use the Verify button on {host}, then start the pen test.") });
        }
        let mut changes: Vec<String> = others.iter().map(|o| format!("Disconnect the earlier host name {o}")).collect();
        if !bound {
            changes.push(if kept_certificate(ctx, &home, &host).await? {
                format!("Connect {host} to Juice Shop again, with the certificate kept in your Juice Shop home (about a minute)")
            } else {
                format!("Connect {host} to Juice Shop and get Azure's free certificate (usually 5 to 15 minutes, at most about 20; until then https://{host} does not open in a browser)")
            });
        }
        Ok(Inspection::Needed { changes })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let host = host_name(&ctx.lab.options).ok_or("No host name in Lab options.")?;
        let id = ctx.lab.lab_id.clone();
        let home = Home::of(ctx).await?;
        let url = home.app_url();
        let app = ctx.api.get_opt(&url).await?.ok_or("Juice Shop is not running yet. Choose Continue hydrating.")?;
        let env_id = text(&app, "/properties/environmentId");
        // Juice Shop and its certificate live where its home is.
        let region = Some(text(&app, "/location")).filter(|l| !l.is_empty()).unwrap_or_else(|| ctx.lab.options.region.clone());
        let mut domains = custom_domains(&app);

        // A host name chosen earlier: disconnect it and remove its certificate.
        let earlier: Vec<String> = domains.iter().map(|d| text(d, "/name")).filter(|n| !n.eq_ignore_ascii_case(&host)).collect();
        if !earlier.is_empty() {
            domains.retain(|d| text(d, "/name").eq_ignore_ascii_case(&host));
            ctx.api.call(Method::Put, &url, Some(app_body(&id, &region, &env_id, &domains))).await.map_err(|e| e.to_string())?;
            wait_ready(ctx, &url, "Juice Shop", 10).await?;
            for old in &earlier {
                ctx.api.delete(&home.certificate_url(old)).await.map_err(|e| e.to_string())?;
                ctx.note(format!("Disconnected the earlier host name {old}."));
            }
        }

        let mut issued = false;
        if !host_bound(&app, &host) || !earlier.is_empty() {
            // 1. The host name, without a certificate yet, once Azure sees the records.
            if domains.is_empty() {
                ctx.note(format!("Checking that Azure sees the DNS records for {host}…"));
                wait_accepted(ctx, &home.app_base(), &host, NOT_ACCEPTED).await?;
                ctx.note(format!("Azure sees the records. Connecting {host} to Juice Shop…"));
                domains = vec![json!({ "name": host, "bindingType": "Disabled" })];
                ctx.api.call(Method::Put, &url, Some(app_body(&id, &region, &env_id, &domains))).await.map_err(|e| e.to_string())?;
                wait_ready(ctx, &url, "Juice Shop", 10).await?;
            }
            // 2. Azure's free certificate, checked through the CNAME. It lives in
            // Juice Shop's home and stays there for the next Hydrate, so it is
            // not recorded on its own (Azure also refuses to delete a
            // certificate an app still uses).
            let cert_url = home.certificate_url(&host);
            let existing = ctx.api.get_opt(&cert_url).await?;
            if needs_put(existing.as_ref()) {
                ctx.note(issuing_note(&host));
                ctx.api.call(Method::Put, &cert_url, Some(home.certificate_body(&region, &host))).await.map_err(|e| e.to_string())?;
                issued = true;
            } else if existing.as_ref().is_some_and(|c| state(c) == "Succeeded") {
                ctx.note(format!("Using the certificate for {host} kept in your Juice Shop home."));
            } else {
                ctx.note(issuing_note(&host));
            }
            let cert = wait_certificate(ctx, &cert_url, &host, NOT_ISSUED).await?;
            ctx.note(format!("The certificate for {host} is ready. Serving {host} with it…"));
            // 3. Serve the host name with it.
            domains = vec![json!({ "name": host, "bindingType": "SniEnabled", "certificateId": text(&cert, "/id") })];
            ctx.api.call(Method::Put, &url, Some(app_body(&id, &region, &env_id, &domains))).await.map_err(|e| e.to_string())?;
            wait_ready(ctx, &url, "Juice Shop", 10).await?;
        }
        let origin = format!("https://{host}");
        // A certificate kept in the home while no Juice Shop used it is not
        // renewed by Azure and may have run out: ask for a new one.
        if !issued {
            if let Err(e) = version_at(&origin).await {
                if e.to_ascii_lowercase().contains("certificate") {
                    ctx.note(format!("The certificate for {host} is not accepted ({e}). Asking Azure for a new one…"));
                    renew_certificate(ctx, &home, &region, &env_id, &host).await?;
                }
            }
        }
        remove_unused_certificates(ctx, &home, &host).await;
        ctx.set_output("juiceShopHostUrl", &origin)?;
        wait_for_version(ctx, &origin, 30, &format!("Waiting for {origin} to answer…")).await?;
        Ok(format!("{origin} serves OWASP Juice Shop {VERSION} with Azure's free certificate. Next, in Perception > Approved targets, use the Verify button on {host}, then start the pen test."))
    }
}

/// Swaps a run-out certificate for a new one: the host name stays connected
/// without a certificate while Azure issues the new one.
async fn renew_certificate(ctx: &StepCtx<'_>, home: &Home, region: &str, env_id: &str, host: &str) -> Result<(), String> {
    let (url, id) = (&home.app_url(), &ctx.lab.lab_id);
    let unbound = vec![json!({ "name": host, "bindingType": "Disabled" })];
    ctx.api.call(Method::Put, url, Some(app_body(id, region, env_id, &unbound))).await.map_err(|e| e.to_string())?;
    wait_ready(ctx, url, "Juice Shop", 10).await?;
    let cert_url = home.certificate_url(host);
    ctx.api.delete(&cert_url).await.map_err(|e| e.to_string())?;
    for _ in 0..12 {
        if ctx.api.get_opt(&cert_url).await?.is_none() {
            break;
        }
        super::stop::pause(&ctx.lab.lab_id, std::time::Duration::from_secs(5)).await?;
    }
    ctx.api.call(Method::Put, &cert_url, Some(home.certificate_body(region, host))).await.map_err(|e| e.to_string())?;
    let cert = wait_certificate(ctx, &cert_url, host, NOT_ISSUED).await?;
    let bound = vec![json!({ "name": host, "bindingType": "SniEnabled", "certificateId": text(&cert, "/id") })];
    ctx.api.call(Method::Put, url, Some(app_body(id, region, env_id, &bound))).await.map_err(|e| e.to_string())?;
    wait_ready(ctx, url, "Juice Shop", 10).await?;
    Ok(())
}

/// Removes the home's certificates for host names no longer chosen (from an
/// earlier lab). Only the app's own (named me7lab-…); a failure is only noted.
async fn remove_unused_certificates(ctx: &StepCtx<'_>, home: &Home, host: &str) {
    let keep = home.certificate(host);
    let Ok(certificates) = ctx.api.list(&format!("{}?{APP_API}", home.certificates_url())).await else { return };
    for cert in certificates {
        let name = text(&cert, "/name");
        if name.starts_with(&home.names.name("me7lab-")) && !name.eq_ignore_ascii_case(&keep) {
            match ctx.api.delete(&format!("{}/{name}?{APP_API}", home.certificates_url())).await {
                Ok(()) => ctx.note(format!("Removed the unused certificate for {} from the Juice Shop home.", text(&cert, "/properties/subjectName"))),
                Err(e) => ctx.note(format!("Could not remove the unused certificate {name} ({e}); it costs nothing.")),
            }
        }
    }
}

/// Waits for the managed certificate (Azure checks the CNAME, then issues
/// it). `advice`: what to do when Azure cannot.
pub(super) async fn wait_certificate(ctx: &StepCtx<'_>, url: &str, host: &str, advice: &str) -> Result<Value, String> {
    for attempt in 0..(25 * 6) {
        let cert = ctx.api.get(url).await.map_err(|e| e.to_string())?;
        match state(&cert).as_str() {
            "Succeeded" => return Ok(cert),
            "Failed" | "Canceled" | "DeleteFailed" => {
                let why = text(&cert, "/properties/error");
                // Removed so the next run asks for a new one.
                ctx.api.delete(url).await.map_err(|e| e.to_string())?;
                // Two texts: what happened, and what to do for this app.
                let failed = format!("Azure could not issue the certificate for {host}{}.", if why.is_empty() { String::new() } else { format!(" ({why})") });
                return Err([failed, advice.to_owned()].join(" "));
            }
            _ => {
                // About once a minute (the app checks every 10 seconds).
                if attempt % 6 == 5 {
                    ctx.note(still_issuing_note(host, (attempt + 1) / 6));
                }
                super::stop::pause(&ctx.lab.lab_id, super::POLL).await?;
            }
        }
    }
    Err(format!("The certificate for {host} is still being issued after 25 minutes. Choose Continue hydrating in a few minutes: the app picks up where it left off."))
}

/// Said when the app asks Azure for the certificate.
pub fn issuing_note(host: &str) -> String {
    format!("Asking Azure for a free certificate for {host}. This usually takes 5 to 15 minutes, at most about 20. Until it is done, https://{host} does not open in a browser: a connection error such as ERR_CONNECTION_RESET is expected.")
}

/// Said about once a minute while Azure issues the certificate.
pub fn still_issuing_note(host: &str, minutes: u32) -> String {
    format!("Azure is still issuing the certificate for {host}: {minutes} min so far, usually 5 to 15, at most about 20. https://{host} opens once this step is done.")
}

/// What the DNS step says while it waits for you, each sentence a text of
/// its own. It gives no interval, because how often public DNS is read
/// depends on whether a run is going (the note under the step's clicks
/// says which), and it names Continue hydrating only for after a run: one
/// that is still going builds the next step itself.
pub const DNS_WAITING: &str = concat!(
    "Add the records below where your domain's DNS is kept (in Cloudflare: your domain > DNS > Records > Add record).",
    " ",
    "Make the CNAME DNS only (grey cloud).",
    " ",
    "The app reads public DNS by itself and marks this step done once the records are there.",
    " ",
    "A run that is still going then goes on with the next step; once it has ended, choose Continue hydrating.",
    " ",
    "The next step connects your host name and gets its certificate, usually 5 to 15 minutes.",
    " ",
    "Until that step is done, your host name does not open in a browser; a connection error there is expected.",
    " ",
    "Check now checks at once.",
);

/// What happens after the DNS records are there, when the host name is not
/// connected yet (empty once it is).
async fn what_next(ctx: &StepCtx<'_>, host: &str) -> String {
    let app = match Home::of(ctx).await {
        Ok(home) => ctx.api.get_opt(&home.app_url()).await.map_err(|e| e.to_string()),
        Err(e) => Err(e),
    };
    match app {
        Ok(Some(app)) if host_bound(&app, host) => String::new(),
        _ => format!(" The next step connects {host} and gets its free certificate (usually 5 to 15 minutes); https://{host} opens only once that step is done."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> Home {
        Home::open_to("abc123", "s").remove(0)
    }

    fn options(domain: &str, host: &str, token: &str) -> LabOptions {
        LabOptions { juice_shop: true, juice_domain: domain.into(), juice_host: host.into(), juice_token: token.into(), ..crate::initial_options() }
    }

    #[test]
    fn juice_shop_runs_the_pinned_image_alone_always_on_and_without_secrets() {
        let body = app_body("abc123", "eastus2", "/env", &[]);
        assert!(IMAGE.contains("@sha256:") && IMAGE.contains("bkimminich/juice-shop"));
        assert_eq!(body["properties"]["template"]["containers"][0]["image"], IMAGE);
        assert_eq!(body["properties"]["template"]["scale"]["minReplicas"], 1);
        assert_eq!(body["properties"]["template"]["scale"]["maxReplicas"], 1);
        assert_eq!(body["properties"]["configuration"]["ingress"]["targetPort"], PORT);
        assert_eq!(body["properties"]["configuration"]["ingress"]["allowInsecure"], false);
        assert!(body.get("identity").is_none());
        assert!(body["properties"]["configuration"].get("secrets").is_none());
        assert!(body["properties"]["template"]["containers"][0].get("env").is_none());
        let home = home();
        assert_ne!(home.environment(), super::super::mcp::environment_name("abc123"), "Juice Shop has its own environment");
        let body = home.environment_body("eastus2");
        assert_eq!(body["tags"]["e7lab-home"], "juice-shop", "the home carries its own tag");
        assert!(body["tags"].get("e7lab").is_none(), "not a lab's tag: the leftover search and the other-labs check must not count the home");
        assert_eq!(body["properties"]["workloadProfiles"][0]["workloadProfileType"], "Consumption", "no dedicated profile: an empty home costs nothing");
        let cert = home.certificate_body("eastus2", "juice.contoso.com");
        assert_eq!(cert["properties"]["domainControlValidation"], "CNAME");
        assert!(cert["tags"].get("e7lab").is_none(), "the home's, not a lab's: kept with the home, never a lab's leftover");
        assert_eq!(cert["tags"]["e7lab-home"], "juice-shop");
        assert_eq!(home.certificate("juice.contoso.com"), "e7lab-juice-contoso-com");
    }

    #[test]
    fn the_juice_shop_fields_follow_dns_rules() {
        assert!(check_options(&options("", "", "")).is_ok());
        assert!(check_options(&options("contoso.com", "juice", "abc-123_XYZ")).is_ok());
        assert!(check_options(&options("contoso.com.", "juice", "")).is_ok());
        for (domain, host, token) in [
            ("https://contoso.com", "juice", ""),
            ("contoso", "juice", ""),
            ("Contoso.com", "juice", ""),
            ("contoso.com", "juice.lab", ""),
            ("contoso.com", "", ""),
            ("", "juice", ""),
            ("-a.com", "juice", ""),
            ("contoso.com", "juice", "has space"),
            ("contoso.com", "juice", "\"quoted\""),
        ] {
            assert!(check_options(&options(domain, host, token)).is_err(), "{domain} {host} {token}");
        }
        assert_eq!(host_name(&options("contoso.com.", "juice", "")).as_deref(), Some("juice.contoso.com"));
        assert_eq!(host_name(&options("", "", "")), None);
    }

    #[test]
    fn the_records_use_names_relative_to_the_domain() {
        let rows = expected_records(&options("contoso.com", "juice", ""), "app.example.azurecontainerapps.io", "ABC");
        let names: Vec<(&str, &str, &str)> = rows.iter().map(|r| (r.kind, r.name.as_str(), r.fqdn.as_str())).collect();
        assert_eq!(names, [("CNAME", "juice", "juice.contoso.com"), ("TXT", "asuid.juice", "asuid.juice.contoso.com"), ("TXT", "_msft-verify.juice", "_msft-verify.juice.contoso.com")]);
        assert!(rows[0].required && rows[1].required && !rows[2].required, "Perception's record is required only with a token");
        assert!(expected_records(&options("contoso.com", "juice", "tok"), "a", "b")[2].required);
        assert!(expected_records(&options("", "", ""), "a", "b").is_empty());
    }

    #[test]
    fn public_dns_answers_become_plain_statuses() {
        let doh = |answers: Value| parse_answer(&json!({ "Status": 0, "Answer": answers }));
        let mut rows = expected_records(&options("contoso.com", "juice", "tok"), "app.azurecontainerapps.io", "ABC");
        let cname = doh(json!([{ "type": 5, "data": "App.azurecontainerapps.io." }, { "type": 1, "data": "20.1.2.3" }]));
        judge(&mut rows[0], Some(&cname));
        assert_eq!(rows[0].status, RecordStatus::Found);
        judge(&mut rows[0], Some(&doh(json!([{ "type": 1, "data": "104.16.1.1" }]))));
        assert_eq!(rows[0].status, RecordStatus::Addresses);
        assert!(rows[0].note.contains("DNS only"));
        judge(&mut rows[0], Some(&doh(json!([{ "type": 5, "data": "old.example.com." }]))));
        assert_eq!((rows[0].status, rows[0].seen.clone()), (RecordStatus::Wrong, vec!["old.example.com".to_owned()]));
        judge(&mut rows[0], Some(&doh(json!([]))));
        assert_eq!(rows[0].status, RecordStatus::Missing);
        judge(&mut rows[0], None);
        assert_eq!(rows[0].status, RecordStatus::Unchecked);

        judge(&mut rows[1], Some(&doh(json!([{ "type": 16, "data": "\"AB\" \"C\"" }]))));
        assert_eq!(rows[1].status, RecordStatus::Found, "split TXT strings join into one value");
        judge(&mut rows[2], Some(&doh(json!([{ "type": 16, "data": "\"other\"" }]))));
        assert_eq!(rows[2].status, RecordStatus::Wrong);

        let mut no_token = expected_records(&options("contoso.com", "juice", ""), "a", "b");
        judge(&mut no_token[2], Some(&doh(json!([]))));
        assert_eq!(no_token[2].status, RecordStatus::Waiting);
        judge(&mut no_token[2], Some(&doh(json!([{ "type": 16, "data": "\"anything\"" }]))));
        assert_eq!(no_token[2].status, RecordStatus::Found);
        let mut unknown = expected_records(&options("contoso.com", "juice", ""), "", "");
        judge(&mut unknown[0], None);
        assert_eq!(unknown[0].status, RecordStatus::Waiting, "nothing to compare before Juice Shop runs");
    }

    #[test]
    fn the_window_states_the_same_cost() {
        let app = include_str!("../../../src/OptionsPage.tsx");
        // The estimate in Lab options adds up the same numbers.
        let view = include_str!("../../../src/lab-view.ts");
        for (name, usd) in [
            ("JUICE", MONTHLY_USD),
            ("MCP", super::super::mcp::MONTHLY_USD),
            ("EASM", super::super::easm::MONTHLY_USD),
        ] {
            assert!(view.contains(&format!("const {name}_MONTHLY_USD = {usd};")), "{name}");
        }
        assert!(app.contains(&format!("const JUICE_BUSY_MONTHLY_USD = {BUSY_MONTHLY_USD};")));
    }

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

    #[test]
    fn juice_shop_keeps_the_address_and_verification_id_of_its_home() {
        let env = json!({ "properties": { "provisioningState": "Succeeded", "defaultDomain": "happy-sky.eastus2.azurecontainerapps.io", "customDomainConfiguration": { "customDomainVerificationId": "ABC" } } });
        assert_eq!(home().address(&env), ("e7lab-juice-shop.happy-sky.eastus2.azurecontainerapps.io".to_owned(), "ABC".to_owned()));
        assert_eq!(home().address(&json!({})), (String::new(), String::new()));
    }

    #[test]
    fn azure_check_tells_a_conflict_from_records_it_does_not_see_yet() {
        let ok = analysis(&json!({ "customDomainVerificationTest": "Passed", "hasConflictOnManagedEnvironment": false }));
        assert!(ok.accepted && !ok.conflict);
        let not_yet = analysis(&json!({ "customDomainVerificationTest": "Failed", "customDomainVerificationFailureInfo": { "message": "A CNAME record pointing from juice.contoso.com to app was not found." } }));
        assert!(!not_yet.accepted && !not_yet.conflict && not_yet.why.contains("CNAME"));
        let taken = analysis(&json!({ "customDomainVerificationTest": "Passed", "hasConflictOnManagedEnvironment": true }));
        assert!(!taken.accepted && taken.conflict && taken.why.contains("another container app"));
    }

    #[test]
    fn the_dns_and_certificate_steps_say_what_to_expect() {
        let issuing = issuing_note("juice.contoso.com");
        assert!(issuing.contains("5 to 15 minutes") && issuing.contains("connection error such as ERR_CONNECTION_RESET is expected"), "{issuing}");
        assert!(still_issuing_note("juice.contoso.com", 3).contains("3 min so far"));
        for needed in ["Add record", "DNS only", "Continue hydrating", "5 to 15 minutes", "connection error"] {
            assert!(DNS_WAITING.contains(needed), "{needed}");
        }
        // The sentences stand one after another, a space between them.
        assert!(DNS_WAITING.starts_with("Add the records below where your domain's DNS is kept (in Cloudflare: your domain > DNS > Records > Add record). Make the CNAME DNS only (grey cloud). The app reads public DNS by itself"), "{DNS_WAITING}");
        let mut row = expected_records(&options("contoso.com", "juice", ""), "app.azurecontainerapps.io", "ABC").remove(0);
        row.status = RecordStatus::Wrong;
        row.seen = vec!["old.azurecontainerapps.io".into()];
        assert!(note(&row).contains("Points at old.azurecontainerapps.io now") && note(&row).contains("replace its value"), "{}", note(&row));
    }

    /// The DNS step seen done says what the next step does for as long as
    /// the host name is not connected, and names no button for it: a run
    /// that is still going builds that step itself, and Continue hydrating
    /// does only after a run. Once the host name is connected it says only
    /// that the records are there. No public DNS is asked under test, so
    /// Azure's own check of the host name decides.
    #[tokio::test]
    async fn the_dns_step_seen_done_says_what_the_next_step_does_until_the_host_is_connected() {
        use super::super::journal::Journal;
        use super::super::LabContext;
        use crate::api::FakeApi;
        let lab = LabContext {
            lab_id: "abc123".into(),
            tenant_id: "11111111-1111-1111-1111-111111111111".into(),
            default_domain: "contoso.onmicrosoft.com".into(),
            operator_id: "op".into(),
            operator_upn: "admin@contoso.onmicrosoft.com".into(),
            subscription_id: "22222222-2222-2222-2222-222222222222".into(),
            options: options("contoso.com", "juice", ""),
            other_labs: vec![],
        };
        let app = |domains: Value| json!({ "properties": { "provisioningState": "Succeeded", "customDomainVerificationId": "ABC", "configuration": { "ingress": { "fqdn": "e7lab-juice-shop.happy-sky.koreacentral.azurecontainerapps.io", "customDomains": domains } } } });
        for (domains, evidence) in [
            (json!([]), "Azure sees the records for juice.contoso.com. The next step connects juice.contoso.com and gets its free certificate (usually 5 to 15 minutes); https://juice.contoso.com opens only once that step is done."),
            (json!([{ "name": "juice.contoso.com", "bindingType": "SniEnabled", "certificateId": "/cert" }]), "Azure sees the records for juice.contoso.com."),
        ] {
            let api = FakeApi::new();
            let journal = Journal::in_memory().unwrap();
            // Juice Shop is read for its records, before Azure is asked, and for what comes next.
            api.expect(Method::Get, "containerApps/e7lab-juice-shop?", 200, app(domains.clone()))
                .expect(Method::Get, "containerApps/e7lab-juice-shop?", 200, app(domains.clone()))
                .expect(Method::Post, "e7lab-juice-shop/listCustomHostNameAnalysis?customHostname=juice.contoso.com", 200, json!({ "customDomainVerificationTest": "Passed" }))
                .expect(Method::Get, "containerApps/e7lab-juice-shop?", 200, app(domains));
            let ctx = StepCtx { lab: &lab, api: &api, journal: &journal, step_id: "juice-dns" };
            assert_eq!(JuiceDns.inspect(&ctx).await.unwrap(), Inspection::Done { evidence: evidence.into() });
            assert_eq!(api.remaining(), 0);
        }
    }

    #[test]
    fn a_host_counts_as_connected_only_with_its_certificate() {
        let app = |binding: &str, cert: &str| json!({ "properties": { "configuration": { "ingress": { "customDomains": [{ "name": "juice.contoso.com", "bindingType": binding, "certificateId": cert }] } } } });
        assert!(host_bound(&app("SniEnabled", "/cert"), "Juice.Contoso.com"));
        assert!(!host_bound(&app("Disabled", ""), "juice.contoso.com"));
        assert!(!host_bound(&app("SniEnabled", "/cert"), "other.contoso.com"));
    }
}
