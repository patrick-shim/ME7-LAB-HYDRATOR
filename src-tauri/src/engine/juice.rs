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

use super::arm::{gone_within, needs_put, not_chosen, register_provider, state, text, wait_ready, GROUP_API};
use super::container_apps::{azure_accepts, custom_domains, host_bound, issuing_note, wait_accepted, wait_certificate, APP_API};
use super::dns::{caa_check, look_up, note, valid_label, DnsRecord, RecordStatus};
use super::probe::Dns;
use super::journal::Change;
use super::naming::{self, named, Names};
use super::{Inspection, LabOptions, Reversibility, Step, StepCtx, StepInfo, StepMode};
use crate::api::{Method, ARM};
use async_trait::async_trait;
use serde_json::{json, Value};

/// Juice Shop's published image, pinned to the digest of tag v20.5.0 so it
/// cannot change under the lab.
const IMAGE: &str = "bkimminich/juice-shop@sha256:c9fee339f833aafdcd7da115c9b99409f2766de5e2882f0267838efafbfedd09";
/// Where Azure downloads it: Docker Hub, then Google's public mirror of it.
/// Both limit anonymous downloads, which are counted for everyone who uses
/// the same Azure address.
const REGISTRIES: [&str; 2] = ["docker.io", "mirror.gcr.io"];
const PULL_LIMIT: &str = "Docker Hub and its mirror, where Azure downloads the Juice Shop image, limit anonymous downloads: if that is the cause, wait an hour, then choose Continue hydrating.";

pub const VERSION: &str = "20.5.0";
pub const PORT: u16 = 3000;
/// About US$12 a month while quiet (0.5 vCPU and 1 GiB always on, US list
/// prices); up to about US$40 if it is busy all month.
pub const MONTHLY_USD: u32 = 12;
/// For the test of the window's prices (src/costs.json).
#[cfg(test)]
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
        format!("{}?{GROUP_API}", self.base())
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
pub const DNS_STEP: &str = "juice-dns";
pub const DOMAIN_STEP: &str = "juice-domain";

/// What the first DNS step asks while your domain is not known.
pub const DOMAIN_ASK: &str = concat!(
    "Enter the domain for the lab's web apps, or go on without one.",
    " ",
    "Only the steps that need the domain wait for it; the rest of the lab is built meanwhile.",
);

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

/// Whether the lab still waits for you to name your domain, or to say that
/// it goes on without one. A lab built before 1.0.78 without a domain said so
/// in Lab options: its record shows it, and it is not asked.
pub fn awaits_domain(ctx: &StepCtx<'_>) -> Result<bool, String> {
    let options = &ctx.lab.options;
    if !options.juice_shop || !options.juice_domain.trim().is_empty() {
        return Ok(false);
    }
    // What is only there with a domain was turned on since: ask again.
    if options.juice_waf || options.easm || super::targets::chosen(options) {
        return Ok(true);
    }
    Ok(!options.no_domain && !ctx.journal.steps(&ctx.lab.lab_id)?.iter().any(|r| r.step_id == DNS_STEP && r.state == super::journal::StepState::Done && r.message == NO_HOST))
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
    let group = api.get_opt(&format!("{ARM}/subscriptions/{subscription}/resourcegroups/{}?{GROUP_API}", super::resource_group_name(lab_id))).await?;
    Ok(group.is_some_and(|g| text(&g, "/properties/provisioningState") != "Deleting"))
}

/// Why this lab cannot take the shared Juice Shop app.
fn in_use_by(app: &str, owner: &str) -> String {
    format!("Juice Shop {app} is still used by lab {owner}, and one Juice Shop serves one lab. Dehydrate lab {owner} first, or turn Juice Shop off in this lab's options.")
}

pub fn app_body(lab_id: &str, region: &str, environment_id: &str, image: &str, custom_domains: &[Value]) -> Value {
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
                "containers": [{ "name": "juice-shop", "image": image, "resources": { "cpu": 0.5, "memory": "1Gi" } }],
                "scale": { "minReplicas": 1, "maxReplicas": 1 }
            }
        }
    })
}

/// The image Juice Shop runs from `registry`.
fn image(registry: &str) -> String {
    format!("{registry}/{IMAGE}")
}

/// The image tests give a Juice Shop that runs.
#[cfg(test)]
pub fn first_image() -> String {
    image(REGISTRIES[0])
}

/// The image a container app runs.
fn image_of(app: &Value) -> String {
    text(app, "/properties/template/containers/0/image")
}

/// Whether a container app runs this version's Juice Shop, from wherever it was downloaded.
pub fn runs_this_version(app: &Value) -> bool {
    REGISTRIES.iter().any(|registry| image_of(app) == image(registry))
}

/// Whether a Juice Shop did not start because its image was not downloaded.
/// Azure often gives no reason then, or keeps the app "being created" until
/// the wait runs out.
fn not_downloaded(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    ["toomanyrequests", "gave no reason", "still being created"].iter().any(|w| error.contains(w))
        || (error.contains("image") && ["pull", "manifest", "unauthorized", "not found"].iter().any(|w| error.contains(w)))
}

/// Runs a Juice Shop as the container app at `url`, on the lab's record:
/// from Docker Hub, or from its mirror when Azure could not download it
/// there. `body` is the app for one image, `what` its name in a sentence.
pub async fn run_shop(ctx: &StepCtx<'_>, url: &str, label: &str, what: &str, body: impl Fn(&str) -> Value) -> Result<Value, String> {
    let mut failed = String::new();
    for registry in REGISTRIES {
        if !failed.is_empty() {
            ctx.note(format!("{what} did not start, maybe because Azure could not download its image. Trying the copy at {registry}…"));
        }
        let made = match ctx.put_recorded(url, label, body(&image(registry))).await {
            Ok(_) => wait_ready(ctx, url, what, 15).await,
            Err(e) => Err(e.to_string()),
        };
        match made {
            Err(e) if not_downloaded(&e) => failed = e,
            done => return done,
        }
    }
    Err(format!("{failed} {PULL_LIMIT}"))
}

// ------------------------------------------------------------ DNS records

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

/// What to do when Azure does not accept Juice Shop's host name.
const NOT_ACCEPTED: &str = "Check the records on the step before: the CNAME must point straight at Juice Shop and be DNS only (not proxied). Then choose Continue hydrating.";
/// What to do when Azure cannot give Juice Shop's host name a certificate.
const NOT_ISSUED: &str = "Check that the CNAME points straight at Juice Shop and is DNS only (not proxied), and that no CAA record at your domain leaves out digicert.com. Then choose Continue hydrating: the app asks for a new certificate.";

/// Whether the home keeps a certificate for `host` that Azure issued.
async fn kept_certificate(ctx: &StepCtx<'_>, home: &Home, host: &str) -> Result<bool, String> {
    Ok(ctx.api.get_opt(&home.certificate_url(host)).await?.is_some_and(|c| state(&c) == "Succeeded"))
}

// ------------------------------------------------------------ helpers

/// Juice Shop's version, as it says itself at `host`.
#[cfg(not(test))]
pub(super) async fn version_at(host: &str, seconds: u64, dns: Dns) -> Result<String, String> {
    let (status, body) = super::probe::get(host, VERSION_PATH, seconds, dns).await?;
    let body: Value = serde_json::from_str(&body).map_err(|_| format!("answered {status} without Juice Shop's version"))?;
    Ok(text(&body, "/version"))
}

#[cfg(test)]
pub(super) async fn version_at(_host: &str, _seconds: u64, dns: Dns) -> Result<String, String> {
    if dns == Dns::ThisComputer { Ok(VERSION.into()) } else { Err(String::new()) }
}

/// Waits until `host` answers with Juice Shop's version (it starts, or DNS and
/// the certificate settle), and says through whose DNS it did.
async fn wait_for_version(ctx: &StepCtx<'_>, host: &str, tries: u32, waiting: &str) -> Result<Dns, String> {
    let mut last = String::new();
    for _ in 0..tries {
        match version_at(host, 30, Dns::ThisComputer).await {
            Ok(v) if v == VERSION => return Ok(Dns::ThisComputer),
            Ok(v) => last = format!("answered version {v:?}"),
            Err(e) => last = e,
        }
        // A DNS server on your network may not know the name: the internet does.
        if matches!(version_at(host, 30, Dns::Public).await, Ok(v) if v == VERSION) {
            return Ok(Dns::Public);
        }
        ctx.note(waiting);
        super::stop::pause(&ctx.lab.lab_id, super::POLL).await?;
    }
    let origin = format!("https://{host}");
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
        Some(env) if super::arm::deleting(&env) => {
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
    let inside = api.list(&format!("{}/resources?{GROUP_API}", home.base())).await.map_err(|e| e.to_string())?;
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
            if gone_within(ctx, url, 6).await? { Ok(()) } else { Err::<(), String>("Azure is still deleting it".into()) }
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
            Some(e) if super::arm::deleting(e) => changes.push(format!("Wait for the Juice Shop home {environment} to finish deleting, then make a new one (Juice Shop then gets a new address)")),
            Some(e) if state(e) != "Succeeded" => changes.push(super::arm::finish_or_again(&format!("Juice Shop home {environment}"), e)),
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
            Some(app) if state(app) == "Succeeded" && !runs_this_version(app) => {
                changes.push(format!("Update Juice Shop {name} to version {VERSION}"));
            }
            Some(app) if state(app) == "Succeeded" && !text(app, "/properties/configuration/ingress/fqdn").is_empty() => {
                if changes.is_empty() {
                    return Ok(Inspection::Done {
                        evidence: format!("Juice Shop {VERSION} runs at https://{} in your Juice Shop home.", text(app, "/properties/configuration/ingress/fqdn")),
                    });
                }
            }
            Some(app) => changes.push(super::arm::finish_or_again(&format!("Juice Shop {name}"), app)),
            None => changes.push(format!("Run OWASP Juice Shop {VERSION} there as {name}: public, always on, about US${MONTHLY_USD} a month while the lab runs")),
        }
        if app.is_none() {
            changes.extend(super::plan::cost_again(ctx, MONTHLY_USD)?);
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
            state(app) == "Succeeded" && runs_this_version(app) && naming::lab_of(app) == id
        });
        let app = if current && ctx.recorded(&url)? {
            existing.expect("checked above")
        } else {
            // Recorded for this lab even when an earlier lab made it: this
            // lab's Dehydrate removes it.
            // Writing it again keeps the host names already connected.
            let domains = existing.as_ref().map(custom_domains).unwrap_or_default();
            run_shop(ctx, &url, &home.app_label(), "Juice Shop", |image| app_body(&id, &region, &env_id, image, &domains)).await?
        };
        let fqdn = text(&app, "/properties/configuration/ingress/fqdn");
        if fqdn.is_empty() {
            return Err("Juice Shop has no public address yet. Choose Continue hydrating in a minute.".into());
        }
        let moved = remove_old_place(ctx).await?;
        let origin = format!("https://{fqdn}");
        ctx.set_output("juiceShopUrl", &origin)?;
        wait_for_version(ctx, &fqdn, 18, "Waiting for Juice Shop to start…").await?;
        // Kept on the home, so a later new home can say the address changed.
        let tags = json!({ "operation": "Merge", "properties": { "tags": { (home.names.name(ADDRESS_TAG)): fqdn } } });
        if let Err(e) = ctx.api.call(Method::Patch, &format!("{}/providers/Microsoft.Resources/tags/default?{GROUP_API}", home.base()), Some(tags)).await {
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
            id: DNS_STEP, stage: "Security operations", title: "Add Juice Shop's DNS records at your DNS provider",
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
        let Some(host) = host_name(&ctx.lab.options) else {
            return Ok(if awaits_domain(ctx)? { Inspection::Needed { changes: vec![DOMAIN_ASK.into()] } } else { Inspection::Done { evidence: NO_HOST.into() } });
        };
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
        super::web_addresses::asked(ctx)?;
        let Some(host) = host_name(&ctx.lab.options) else { return Ok(DOMAIN_ASK.into()) };
        let label = ctx.lab.options.juice_host.trim().to_ascii_lowercase();
        ctx.record(Change::Manual {
            label: format!("DNS records for {host}"),
            undo_hint: format!("The CNAME {label}, the TXT asuid.{label} and the TXT _msft-verify.{label} at your DNS provider. Keep them while you keep the Juice Shop home; Dehydrate says when to remove them."),
            portal_url: CUSTOM_DOMAINS_DOC.into(),
        })?;
        Ok(DNS_WAITING.into())
    }

    /// The clicks are about the records: none before there is a domain.
    fn guide(&self, _lab: &super::LabContext, found: &Inspection) -> Vec<super::guides::GuideItem> {
        if matches!(found, Inspection::Needed { changes } if changes.iter().any(|c| c == DOMAIN_ASK)) { Vec::new() } else { super::guides::for_step(DNS_STEP) }
    }

    async fn records(&self, ctx: &StepCtx<'_>) -> Result<Vec<DnsRecord>, String> {
        current_records(ctx).await
    }

    fn apply_asks(&self) -> bool {
        true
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
            id: DOMAIN_STEP, stage: "Security operations", title: "Connect your host name to Juice Shop with a free certificate",
            why: "Azure connects your host name to Juice Shop and gives it a free managed certificate, so Perception can test https://your-host-name. The certificate usually takes 5 to 15 minutes, at most about 20. Until this step is done, your host name does not open in a browser: a connection error such as ERR_CONNECTION_RESET is expected. The certificate stays in the Juice Shop home, so the next Hydrate connects your host name again in about a minute (or asks for a new certificate if the kept one ran out).",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: CUSTOM_DOMAINS_DOC,
            portal_url: None,
            depends_on: &[DNS_STEP], est_monthly_usd: 0,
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
            if super::reach::of(super::reach::App::JuiceShop, &host, 10).await == super::reach::Reach::NotHere {
                return Ok(Inspection::Done { evidence: super::reach::not_here("OWASP Juice Shop", &host, &host) });
            }
            return Ok(Inspection::Done { evidence: format!("In Azure, {host} is connected to Juice Shop with its free certificate. Before its first pen test, use the Verify button on {host} in Perception > Approved targets.") });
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
        let host = host_name(&ctx.lab.options).ok_or("The lab has no domain yet. Enter it on the Hydrate page, under Connect your web apps to your domain.")?;
        let home = Home::of(ctx).await?;
        let app = ctx.api.get_opt(&home.app_url()).await?.ok_or("Juice Shop is not running yet. Choose Continue hydrating.")?;
        let running = Running::of(ctx, &home, &app);
        let mut domains = custom_domains(&app);

        // A host name chosen earlier: disconnect it and remove its certificate.
        let earlier: Vec<String> = domains.iter().map(|d| text(d, "/name")).filter(|n| !n.eq_ignore_ascii_case(&host)).collect();
        if !earlier.is_empty() {
            domains.retain(|d| text(d, "/name").eq_ignore_ascii_case(&host));
            running.serve(ctx, &domains).await?;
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
                running.serve(ctx, &domains).await?;
            }
            // 2. Azure's free certificate, checked through the CNAME. It lives in
            // Juice Shop's home and stays there for the next Hydrate, so it is
            // not recorded on its own (Azure also refuses to delete a
            // certificate an app still uses).
            let cert_url = home.certificate_url(&host);
            let existing = ctx.api.get_opt(&cert_url).await?;
            if needs_put(existing.as_ref()) {
                ctx.note(issuing_note(&host));
                ctx.api.call(Method::Put, &cert_url, Some(home.certificate_body(&running.region, &host))).await.map_err(|e| e.to_string())?;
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
            running.serve(ctx, &domains).await?;
        }
        let origin = format!("https://{host}");
        // A certificate kept in the home while no Juice Shop used it is not
        // renewed by Azure and may have run out: ask for a new one.
        if !issued {
            if let Err(e) = version_at(&host, 30, Dns::ThisComputer).await {
                if e.to_ascii_lowercase().contains("certificate") {
                    ctx.note(format!("The certificate for {host} is not accepted ({e}). Asking Azure for a new one…"));
                    renew_certificate(ctx, &home, &running, &host).await?;
                }
            }
        }
        remove_unused_certificates(ctx, &home, &host).await;
        ctx.set_output("juiceShopHostUrl", &origin)?;
        if wait_for_version(ctx, &host, 30, &format!("Waiting for {origin} to answer…")).await? == Dns::Public {
            return Ok(super::reach::not_here("OWASP Juice Shop", &host, &host));
        }
        Ok(format!("{origin} serves OWASP Juice Shop {VERSION} with Azure's free certificate. Next, in Perception > Approved targets, use the Verify button on {host}, then start the pen test."))
    }
}

/// The Juice Shop that runs, as its host names are changed: everything else
/// about it stays.
struct Running {
    url: String,
    /// Where its home is, whatever this lab's region.
    region: String,
    env_id: String,
    image: String,
}

impl Running {
    fn of(ctx: &StepCtx<'_>, home: &Home, app: &Value) -> Self {
        Self {
            url: home.app_url(),
            region: Some(text(app, "/location")).filter(|l| !l.is_empty()).unwrap_or_else(|| ctx.lab.options.region.clone()),
            env_id: text(app, "/properties/environmentId"),
            image: image_of(app),
        }
    }

    /// Serves these host names from now on.
    async fn serve(&self, ctx: &StepCtx<'_>, domains: &[Value]) -> Result<(), String> {
        let body = app_body(&ctx.lab.lab_id, &self.region, &self.env_id, &self.image, domains);
        ctx.api.call(Method::Put, &self.url, Some(body)).await.map_err(|e| e.to_string())?;
        wait_ready(ctx, &self.url, "Juice Shop", 10).await.map(|_| ())
    }
}

/// Swaps a run-out certificate for a new one: the host name stays connected
/// without a certificate while Azure issues the new one.
async fn renew_certificate(ctx: &StepCtx<'_>, home: &Home, running: &Running, host: &str) -> Result<(), String> {
    running.serve(ctx, &[json!({ "name": host, "bindingType": "Disabled" })]).await?;
    let cert_url = home.certificate_url(host);
    ctx.api.delete(&cert_url).await.map_err(|e| e.to_string())?;
    if !gone_within(ctx, &cert_url, 2).await? {
        return Err(format!("Azure is still deleting the run-out certificate for {host}. Choose Continue hydrating in a few minutes: the app then asks for a new one."));
    }
    ctx.api.call(Method::Put, &cert_url, Some(home.certificate_body(&running.region, host))).await.map_err(|e| e.to_string())?;
    let cert = wait_certificate(ctx, &cert_url, host, NOT_ISSUED).await?;
    running.serve(ctx, &[json!({ "name": host, "bindingType": "SniEnabled", "certificateId": text(&cert, "/id") })]).await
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

/// What the DNS step says while it waits for you, each sentence a text of
/// its own. It gives no interval, because how often public DNS is read
/// depends on whether a run is going (the note under the step's clicks
/// says which), and it names Continue hydrating only for after a run: one
/// that is still going builds the next step itself.
pub const DNS_WAITING: &str = concat!(
    "Add the records shown here where your domain's DNS is kept.",
    " ",
    "Leave a proxy or CDN off for the CNAME (in Cloudflare: DNS only).",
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
    use super::super::container_apps::still_issuing_note;
    use super::super::dns::{judge, parse_answer};
    use super::*;

    fn home() -> Home {
        Home::open_to("abc123", "s").remove(0)
    }

    fn options(domain: &str, host: &str, token: &str) -> LabOptions {
        LabOptions { juice_shop: true, juice_domain: domain.into(), juice_host: host.into(), juice_token: token.into(), ..crate::initial_options() }
    }

    #[test]
    fn juice_shop_runs_the_pinned_image_alone_always_on_and_without_secrets() {
        let body = app_body("abc123", "eastus2", "/env", &image("docker.io"), &[]);
        assert!(IMAGE.contains("@sha256:"), "one build, whatever the registry");
        assert!(runs_this_version(&body) && runs_this_version(&app_body("abc123", "eastus2", "/env", &image("mirror.gcr.io"), &[])));
        assert!(!runs_this_version(&app_body("abc123", "eastus2", "/env", "docker.io/bkimminich/juice-shop:latest", &[])));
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
    fn juice_shop_keeps_the_address_and_verification_id_of_its_home() {
        let env = json!({ "properties": { "provisioningState": "Succeeded", "defaultDomain": "happy-sky.eastus2.azurecontainerapps.io", "customDomainConfiguration": { "customDomainVerificationId": "ABC" } } });
        assert_eq!(home().address(&env), ("e7lab-juice-shop.happy-sky.eastus2.azurecontainerapps.io".to_owned(), "ABC".to_owned()));
        assert_eq!(home().address(&json!({})), (String::new(), String::new()));
    }

    #[test]
    fn the_dns_and_certificate_steps_say_what_to_expect() {
        let issuing = issuing_note("juice.contoso.com");
        assert!(issuing.contains("5 to 15 minutes") && issuing.contains("connection error such as ERR_CONNECTION_RESET is expected"), "{issuing}");
        assert!(still_issuing_note("juice.contoso.com", 3).contains("3 min so far"));
        for needed in ["DNS only", "Continue hydrating", "5 to 15 minutes", "connection error"] {
            assert!(DNS_WAITING.contains(needed), "{needed}");
        }
        // The sentences stand one after another, a space between them.
        assert!(DNS_WAITING.starts_with("Add the records shown here where your domain's DNS is kept. Leave a proxy or CDN off for the CNAME (in Cloudflare: DNS only). The app reads public DNS by itself"), "{DNS_WAITING}");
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

}
