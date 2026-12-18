//! Lab option: OWASP Juice Shop, a web app that is vulnerable on purpose,
//! as the target of the Web App Pen Test Agent in Microsoft Perception.
//!
//! - Juice Shop runs in its own Azure Container Apps environment in the lab
//!   resource group: always one replica, public HTTPS, no Azure identity and
//!   no secrets, the image pinned by digest. Dehydrate and Save cost remove it.
//! - Perception tests only host names whose owner proves control with a TXT
//!   record `_msft-verify.<host>`, so each person brings their own domain and
//!   DNS. The app never asks for a DNS login: it shows the records to add,
//!   reads them back from public DNS, and connects the host name with Azure's
//!   free managed certificate once Azure accepts it.

use super::journal::Change;
use super::mcp::{environment_body, needs_put, not_chosen, state, text, wait_ready};
use super::secops::register_provider;
use super::{Inspection, LabOptions, Reversibility, Step, StepCtx, StepInfo, StepMode};
use crate::api::Method;
use async_trait::async_trait;
use serde::Serialize;
use serde_json::{json, Value};

const APP_API: &str = "api-version=2024-03-01";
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
const CUSTOM_DOMAINS_DOC: &str = "https://learn.microsoft.com/en-us/azure/container-apps/custom-domains-managed-certificates";
pub const PEN_TEST_DOC: &str = "https://learn.microsoft.com/en-us/security/agentic-security/web-app-pen-test-agent-setup";
const NO_HOST: &str = "Not chosen in Lab options: no host name, so Juice Shop answers only at its Azure address.";

pub fn environment_name(lab_id: &str) -> String {
    format!("cae-e7lab-{lab_id}-juice")
}

pub fn app_name(lab_id: &str) -> String {
    format!("e7lab-{lab_id}-juice")
}

/// The managed certificate's name for a host name (names allow letters,
/// digits and hyphens).
pub fn certificate_name(host: &str) -> String {
    let mut name = format!("e7lab-{}", host.replace('.', "-"));
    name.truncate(60);
    name.trim_end_matches('-').to_owned()
}

/// The full host name to test, such as juice.contoso.com, when both fields are set.
pub fn host_name(options: &LabOptions) -> Option<String> {
    let (host, domain) = (options.juice_host.trim(), options.juice_domain.trim().trim_end_matches('.'));
    (!host.is_empty() && !domain.is_empty()).then(|| format!("{host}.{domain}").to_ascii_lowercase())
}

fn valid_label(label: &str) -> bool {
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

fn environment_url(ctx: &StepCtx<'_>) -> String {
    format!("{}/providers/Microsoft.App/managedEnvironments/{}?{APP_API}", ctx.lab.rg_url(), environment_name(&ctx.lab.lab_id))
}

fn app_base(ctx: &StepCtx<'_>) -> String {
    format!("{}/providers/Microsoft.App/containerApps/{}", ctx.lab.rg_url(), app_name(&ctx.lab.lab_id))
}

fn app_url(ctx: &StepCtx<'_>) -> String {
    format!("{}?{APP_API}", app_base(ctx))
}

fn certificate_url(ctx: &StepCtx<'_>, host: &str) -> String {
    format!(
        "{}/providers/Microsoft.App/managedEnvironments/{}/managedCertificates/{}?{APP_API}",
        ctx.lab.rg_url(),
        environment_name(&ctx.lab.lab_id),
        certificate_name(host)
    )
}

pub fn app_body(lab_id: &str, region: &str, environment_id: &str, custom_domains: &[Value]) -> Value {
    json!({
        "location": region,
        "tags": { "e7lab": lab_id },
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

pub fn certificate_body(lab_id: &str, region: &str, host: &str) -> Value {
    json!({
        "location": region,
        "tags": { "e7lab": lab_id },
        "properties": { "subjectName": host, "domainControlValidation": "CNAME" }
    })
}

fn custom_domains(app: &Value) -> Vec<Value> {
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
    /// CNAME or TXT.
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
    match record.status {
        RecordStatus::Found if perception && record.value.is_empty() => "A TXT record is there. Paste Perception's token to check its value.".into(),
        RecordStatus::Found => "Found.".into(),
        RecordStatus::Missing => "Not found yet. Add it at your DNS provider; new records can take a few minutes to show.".into(),
        RecordStatus::Wrong => format!("Wrong value: DNS has {} now. Change it to the value shown.", record.seen.join(", ")),
        RecordStatus::Addresses => "The name answers with addresses instead of a CNAME. In Cloudflare, set this record to DNS only (grey cloud); elsewhere, replace the A record with this CNAME.".into(),
        RecordStatus::Unchecked => "Couldn't ask public DNS from this network. Azure's own check still decides when the host name can be connected.".into(),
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
async fn resolve(name: &str, kind: &str) -> Option<Answer> {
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
async fn resolve(_name: &str, _kind: &str) -> Option<Answer> {
    None
}

/// The records with what public DNS shows for each, all asked at once so a
/// network that blocks public DNS costs seconds, not minutes.
pub async fn look_up(records: &mut [DnsRecord]) {
    // An address query shows a CNAME chain, or the addresses a proxy answers with.
    let answers = futures_util::future::join_all(records.iter().map(|r| resolve(&r.fqdn, if r.kind == "CNAME" { "A" } else { "TXT" }))).await;
    for (record, answer) in records.iter_mut().zip(answers) {
        judge(record, answer.as_ref());
    }
}

/// The lab's records and their state now; empty when Juice Shop has no host name.
pub async fn current_records(ctx: &StepCtx<'_>) -> Result<Vec<DnsRecord>, String> {
    if !chosen(ctx) || host_name(&ctx.lab.options).is_none() {
        return Ok(Vec::new());
    }
    let app = ctx.api.get_opt(&app_url(ctx)).await?;
    let fqdn = app.as_ref().map(|a| text(a, "/properties/configuration/ingress/fqdn")).unwrap_or_default();
    let verification = app.as_ref().map(|a| text(a, "/properties/customDomainVerificationId")).unwrap_or_default();
    let mut records = expected_records(&ctx.lab.options, &fqdn, &verification);
    if !fqdn.is_empty() {
        look_up(&mut records).await;
    }
    Ok(records)
}

/// Azure's own check of the host name: (accepted, what it says when not).
async fn azure_accepts(ctx: &StepCtx<'_>, host: &str) -> Result<(bool, String), String> {
    let url = format!("{}/listCustomHostNameAnalysis?customHostname={host}&{APP_API}", app_base(ctx));
    let analysis = ctx.api.call(Method::Post, &url, None).await.map_err(|e| e.to_string())?;
    let passed = text(&analysis, "/customDomainVerificationTest") == "Passed" && analysis.get("hasConflictOnManagedEnvironment").and_then(Value::as_bool) != Some(true);
    let why = match text(&analysis, "/customDomainVerificationFailureInfo/message") {
        m if !m.is_empty() => m,
        _ if !text(&analysis, "/conflictingContainerAppResourceId").is_empty() => "another container app already uses this host name".into(),
        _ => "the CNAME or asuid record is not visible to Azure yet".into(),
    };
    Ok((passed, why))
}

// ------------------------------------------------------------ helpers

/// Asks Juice Shop for its version.
#[cfg(not(test))]
async fn version_at(origin: &str) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;
    let reply = client.get(format!("{origin}{VERSION_PATH}")).send().await.map_err(|e| format!("could not reach it ({e})"))?;
    let status = reply.status();
    let body: Value = reply.json().await.map_err(|_| format!("answered {status} without Juice Shop's version"))?;
    Ok(text(&body, "/version"))
}

#[cfg(test)]
async fn version_at(_origin: &str) -> Result<String, String> {
    Ok(VERSION.into())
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

pub struct JuiceShop;

#[async_trait]
impl Step for JuiceShop {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "juice-shop", stage: "Security operations", title: "Run OWASP Juice Shop for Perception's pen test",
            why: "Perception's Web App Pen Test Agent needs a web app on the internet that you own. OWASP Juice Shop is a shop app that is vulnerable on purpose, made for this kind of test. It runs in its own Azure Container Apps environment in the lab resource group, always on, with no Azure identity and no secrets, so a break-in reaches nothing else of the lab.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: PEN_TEST_DOC,
            portal_url: None,
            depends_on: &["resource-group"], est_monthly_usd: MONTHLY_USD,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(ctx) {
            return not_chosen(ctx, &app_url(ctx), "Juice Shop");
        }
        let name = app_name(&ctx.lab.lab_id);
        Ok(match ctx.get_opt_registered(&app_url(ctx)).await? {
            Some(app) if state(&app) == "Succeeded" && text(&app, "/properties/template/containers/0/image") != IMAGE => Inspection::Needed {
                changes: vec![format!("Update Juice Shop {name} to version {VERSION}")],
            },
            Some(app) if state(&app) == "Succeeded" && !text(&app, "/properties/configuration/ingress/fqdn").is_empty() => Inspection::Done {
                evidence: format!("Juice Shop {VERSION} runs at https://{}.", text(&app, "/properties/configuration/ingress/fqdn")),
            },
            Some(app) => Inspection::Needed { changes: vec![super::mcp::finish_or_again(&format!("Juice Shop {name}"), &app)] },
            None => Inspection::Needed {
                changes: vec![
                    format!("Create Container Apps environment {} in {}", environment_name(&ctx.lab.lab_id), ctx.lab.options.region),
                    format!("Run OWASP Juice Shop {VERSION} there as {name}: public, always on, about US${MONTHLY_USD} a month"),
                ],
            },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let id = ctx.lab.lab_id.clone();
        let region = ctx.lab.options.region.clone();
        register_provider(ctx, "Microsoft.App").await?;

        let env_url = environment_url(ctx);
        let env = match ctx.api.get_opt(&env_url).await? {
            Some(env) if state(&env) == "Succeeded" => env,
            existing => {
                if needs_put(existing.as_ref()) {
                    let entry = if existing.is_none() && !ctx.recorded(&env_url)? {
                        Some(ctx.record_first(&Change::Created { label: format!("Container Apps environment {}", environment_name(&id)), delete_url: env_url.clone(), purge_url: None })?)
                    } else {
                        None
                    };
                    if let Err(e) = ctx.api.call(Method::Put, &env_url, Some(environment_body(&id, &region))).await {
                        if let Some(entry) = entry {
                            ctx.abandon(entry, &e)?;
                        }
                        return Err(e.to_string());
                    }
                }
                wait_ready(ctx, &env_url, "Juice Shop's Container Apps environment", 20).await?
            }
        };
        let env_id = text(&env, "/id");

        let url = app_url(ctx);
        let existing = ctx.api.get_opt(&url).await?;
        let current = existing.as_ref().is_some_and(|app| state(app) == "Succeeded" && text(app, "/properties/template/containers/0/image") == IMAGE);
        let app = if current {
            existing.expect("checked above")
        } else {
            let entry = if existing.is_none() && !ctx.recorded(&url)? {
                Some(ctx.record_first(&Change::Created { label: format!("OWASP Juice Shop {}", app_name(&id)), delete_url: url.clone(), purge_url: None })?)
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
        let origin = format!("https://{fqdn}");
        ctx.set_output("juiceShopUrl", &origin)?;
        wait_for_version(ctx, &origin, 18, "Waiting for Juice Shop to start…").await?;
        Ok(format!("OWASP Juice Shop {VERSION} answers at {origin}."))
    }
}

pub struct JuiceDns;

#[async_trait]
impl Step for JuiceDns {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: "juice-dns", stage: "Security operations", title: "Add Juice Shop's DNS records at your DNS provider",
            why: "Your host name must point at Juice Shop before Azure can give it a certificate, and Perception tests only host names whose owner added its TXT record. The records go in your own domain's DNS (Cloudflare, GoDaddy, Azure DNS or your company's DNS team); the app never asks for a DNS login. It reads public DNS every 20 seconds and marks this step done when the records are there; Continue hydrating then connects your host name.",
            mode: StepMode::Guided, reversibility: Reversibility::Partial,
            learn_url: CUSTOM_DOMAINS_DOC,
            portal_url: Some("https://security.microsoft.com/"),
            depends_on: &["juice-shop"], est_monthly_usd: 0,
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
            return Ok(Inspection::Done { evidence: format!("Public DNS has the records for {host}.") });
        }
        // Public DNS can't be asked from here: Azure's own check decides.
        if missing.iter().all(|r| r.status == RecordStatus::Unchecked) && azure_accepts(ctx, &host).await?.0 {
            return Ok(Inspection::Done { evidence: format!("Azure sees the records for {host}.") });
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
                undo_hint: format!("At your DNS provider, remove the CNAME {label}, the TXT asuid.{label} and the TXT _msft-verify.{label}: Juice Shop is gone, so they point at nothing."),
                portal_url: CUSTOM_DOMAINS_DOC.into(),
            })?;
        }
        Ok("Waiting for your DNS records.".into())
    }

    async fn records(&self, ctx: &StepCtx<'_>) -> Vec<DnsRecord> {
        current_records(ctx).await.unwrap_or_default()
    }

    fn waiting_text(&self) -> Option<&'static str> {
        Some("Add the records below at your DNS provider. The app reads public DNS every 20 seconds and marks this step done once they are there; then choose Continue hydrating to connect your host name. Check now checks at once.")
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
            why: "Azure connects your host name to Juice Shop and gives it a free managed certificate, so Perception can test https://your-host-name. The certificate takes a few minutes, at most about 20. It goes with Juice Shop when you dehydrate.",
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
        let Some(app) = ctx.api.get_opt(&app_url(ctx)).await? else {
            return Ok(Inspection::Needed { changes: vec![format!("Connect {host} to Juice Shop with Azure's free certificate")] });
        };
        let others: Vec<String> = custom_domains(&app).iter().map(|d| text(d, "/name")).filter(|n| !n.eq_ignore_ascii_case(&host)).collect();
        if host_bound(&app, &host) && others.is_empty() {
            return Ok(Inspection::Done { evidence: format!("https://{host} serves Juice Shop with Azure's free certificate. In Perception > Approved targets, use the Verify button on {host}, then start the pen test.") });
        }
        let mut changes: Vec<String> = others.iter().map(|o| format!("Disconnect the earlier host name {o}")).collect();
        if !host_bound(&app, &host) {
            changes.push(format!("Connect {host} to Juice Shop and get Azure's free certificate (a few minutes, at most about 20)"));
        }
        Ok(Inspection::Needed { changes })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let host = host_name(&ctx.lab.options).ok_or("No host name in Lab options.")?;
        let (id, region) = (ctx.lab.lab_id.clone(), ctx.lab.options.region.clone());
        let url = app_url(ctx);
        let app = ctx.api.get_opt(&url).await?.ok_or("Juice Shop is not running yet. Choose Continue hydrating.")?;
        let env_id = text(&app, "/properties/environmentId");
        let mut domains = custom_domains(&app);

        // A host name chosen earlier: disconnect it and remove its certificate.
        let earlier: Vec<String> = domains.iter().map(|d| text(d, "/name")).filter(|n| !n.eq_ignore_ascii_case(&host)).collect();
        if !earlier.is_empty() {
            domains.retain(|d| text(d, "/name").eq_ignore_ascii_case(&host));
            ctx.api.call(Method::Put, &url, Some(app_body(&id, &region, &env_id, &domains))).await.map_err(|e| e.to_string())?;
            wait_ready(ctx, &url, "Juice Shop", 10).await?;
            for old in &earlier {
                ctx.api.delete(&certificate_url(ctx, old)).await.map_err(|e| e.to_string())?;
                ctx.note(format!("Disconnected the earlier host name {old}."));
            }
        }

        if !host_bound(&app, &host) || !earlier.is_empty() {
            let (accepted, why) = azure_accepts(ctx, &host).await?;
            if !accepted && domains.is_empty() {
                return Err(format!("Azure can't connect {host} yet: {why}. Check the records on the step before, then choose Continue hydrating."));
            }
            // 1. The host name, without a certificate yet.
            if domains.is_empty() {
                domains = vec![json!({ "name": host, "bindingType": "Disabled" })];
                ctx.api.call(Method::Put, &url, Some(app_body(&id, &region, &env_id, &domains))).await.map_err(|e| e.to_string())?;
                wait_ready(ctx, &url, "Juice Shop", 10).await?;
            }
            // 2. Azure's free certificate, checked through the CNAME. It lives in
            // Juice Shop's environment and goes with it, so it is not recorded on
            // its own: Azure refuses to delete a certificate the app still uses.
            let cert_url = certificate_url(ctx, &host);
            let existing = ctx.api.get_opt(&cert_url).await?;
            if needs_put(existing.as_ref()) {
                ctx.api.call(Method::Put, &cert_url, Some(certificate_body(&id, &region, &host))).await.map_err(|e| e.to_string())?;
            }
            let cert = wait_certificate(ctx, &cert_url, &host).await?;
            // 3. Serve the host name with it.
            domains = vec![json!({ "name": host, "bindingType": "SniEnabled", "certificateId": text(&cert, "/id") })];
            ctx.api.call(Method::Put, &url, Some(app_body(&id, &region, &env_id, &domains))).await.map_err(|e| e.to_string())?;
            wait_ready(ctx, &url, "Juice Shop", 10).await?;
        }
        let origin = format!("https://{host}");
        ctx.set_output("juiceShopHostUrl", &origin)?;
        wait_for_version(ctx, &origin, 30, &format!("Waiting for {origin} to answer…")).await?;
        Ok(format!("{origin} serves OWASP Juice Shop {VERSION} with Azure's free certificate. Next, in Perception > Approved targets, use the Verify button on {host}, then start the pen test."))
    }
}

/// Waits for the managed certificate (Azure checks the CNAME, then issues it).
async fn wait_certificate(ctx: &StepCtx<'_>, url: &str, host: &str) -> Result<Value, String> {
    for attempt in 0..(25 * 6) {
        let cert = ctx.api.get(url).await.map_err(|e| e.to_string())?;
        match state(&cert).as_str() {
            "Succeeded" => return Ok(cert),
            "Failed" | "Canceled" | "DeleteFailed" => {
                let why = text(&cert, "/properties/error");
                // Removed so the next run asks for a new one.
                ctx.api.delete(url).await.map_err(|e| e.to_string())?;
                return Err(format!(
                    "Azure could not issue the certificate for {host}{}. Check that the CNAME is set to DNS only (not proxied) and points at Juice Shop, then choose Continue hydrating.",
                    if why.is_empty() { String::new() } else { format!(" ({why})") }
                ));
            }
            _ => {
                if attempt % 6 == 5 {
                    ctx.note(format!("Azure is still issuing the certificate for {host} (this can take up to about 20 minutes)."));
                }
                super::stop::pause(&ctx.lab.lab_id, super::POLL).await?;
            }
        }
    }
    Err(format!("The certificate for {host} is still being issued. Choose Continue hydrating in a few minutes."))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_ne!(environment_name("abc123"), super::super::mcp::environment_name("abc123"), "Juice Shop has its own environment");
        assert_eq!(certificate_body("abc123", "eastus2", "juice.contoso.com")["properties"]["domainControlValidation"], "CNAME");
        assert_eq!(certificate_name("juice.contoso.com"), "e7lab-juice-contoso-com");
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
        let app = include_str!("../../../src/App.tsx");
        assert!(app.contains(&format!("const JUICE_MONTHLY_USD = {MONTHLY_USD};")));
        assert!(app.contains(&format!("const JUICE_BUSY_MONTHLY_USD = {BUSY_MONTHLY_USD};")));
    }

    #[test]
    fn a_host_counts_as_connected_only_with_its_certificate() {
        let app = |binding: &str, cert: &str| json!({ "properties": { "configuration": { "ingress": { "customDomains": [{ "name": "juice.contoso.com", "bindingType": binding, "certificateId": cert }] } } } });
        assert!(host_bound(&app("SniEnabled", "/cert"), "Juice.Contoso.com"));
        assert!(!host_bound(&app("Disabled", ""), "juice.contoso.com"));
        assert!(!host_bound(&app("SniEnabled", "/cert"), "other.contoso.com"));
    }
}
