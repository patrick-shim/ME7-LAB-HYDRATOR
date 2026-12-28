//! Lab option: DVWA and WebGoat, two more web apps that are vulnerable on
//! purpose, for Defender EASM to find by itself and for Perception (or a
//! pen test tool of your own) to test.
//!
//! - They run apart from everything else of the lab: a resource group, a
//!   private network and a Container Apps environment of their own
//!   ([`TargetsNetwork`]). The network's rules let nothing out but what Azure
//!   needs to start the apps, and one address of yours if you ask for it.
//!   The apps get no Azure identity and hold no secrets, so a break-in ends
//!   where it began.
//! - Their images are copied, pinned by digest, into a small registry of the
//!   lab, because the network does not reach the public ones.
//! - Their host names are in a DNS zone of their own, such as
//!   lab.contoso.com ([`TargetsDns`]). You point the name at Azure's name
//!   servers once; the app then writes every record itself. The zone stays in
//!   the Juice Shop home with Juice Shop's address, so the next Hydrate asks
//!   for nothing. Defender EASM starts from that name, not from the apps.

use super::arm::{deleting, gone_within, id_of, location, needs_put, not_chosen, put_ready, register_provider, state, still_deleting, text, wait_ready, Group, GROUP_API, ROLE_API};
use super::container_apps::{self, APP_API};
use super::dns::{self, DnsRecord, RecordStatus};
use super::juice::{self, Home};
use super::probe::Dns;
use super::reach::{self, App, Reach};
use super::journal::Change;
use super::naming::{self, named};
use super::{Inspection, LabOptions, Reversibility, Step, StepCtx, StepInfo, StepMode};
use crate::api::{Api, ApiError, Method, ARM};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::time::Duration;

pub const DNS_STEP: &str = "targets-dns";
pub const NETWORK_STEP: &str = "targets-network";
/// The network's load balancer (about US$18) and two public addresses (7),
/// and the registry (5), at US list prices.
pub const NETWORK_USD: u32 = 31;
/// Each app: 0.5 vCPU and 1 GiB, always on, while quiet.
pub const APP_USD: u32 = 12;

const NET_API: &str = "api-version=2024-05-01";
const DNS_API: &str = "api-version=2018-05-01";
const REGISTRY_API: &str = "api-version=2023-07-01";
const IDENTITY_API: &str = "api-version=2023-01-31";
/// The first version that can keep an identity from the app it pulls for.
const TARGET_API: &str = "api-version=2025-01-01";
/// Azure's built-in role AcrPull.
const ACR_PULL: &str = "7f951dda-4ed3-4680-a7ca-43fe172d538d";
const SUBNET: &str = "10.90.0.0/27";
/// Output key: the zone public DNS was once seen pointing at Azure.
const DELEGATED: &str = "targetsDelegatedZone";
const NETWORK_DOC: &str = "https://learn.microsoft.com/en-us/azure/container-apps/firewall-integration";
const DELEGATE_DOC: &str = "https://learn.microsoft.com/en-us/azure/dns/delegate-subdomain";

/// An image as its publisher offers it, and as the lab's registry holds it.
pub struct Image {
    /// Where to copy it from: registry and name, the next one when a
    /// registry refuses. Public registries limit anonymous downloads, which
    /// Azure's many customers share. The digest makes every copy the same.
    sources: &'static [(&'static str, &'static str)],
    repository: &'static str,
    digest: &'static str,
}

/// DVWA of May 2026, for Intel and ARM.
const DVWA_IMAGE: Image = Image {
    sources: &[("ghcr.io", "digininja/dvwa")], repository: "dvwa",
    digest: "sha256:563ed76f172b2199824bf02a091c22187f9b3771ad022a887979e0bf34ed9d1d",
};
/// MariaDB 10.11, DVWA's database: Docker's own image, from Google's or
/// Amazon's copy before Docker Hub itself.
const MARIADB_IMAGE: Image = Image {
    sources: &[("mirror.gcr.io", "library/mariadb"), ("public.ecr.aws", "docker/library/mariadb"), ("docker.io", "library/mariadb")], repository: "mariadb",
    digest: "sha256:c337adf7a93246ddfda55015e45c8c7a0c7cb04674e4fcde7f8c471dd4f1cf71",
};
/// WebGoat v2026.5.
const WEBGOAT_IMAGE: Image = Image {
    sources: &[("docker.io", "webgoat/webgoat"), ("mirror.gcr.io", "webgoat/webgoat")], repository: "webgoat",
    digest: "sha256:95c23e70502d0e0e11a826a73889e2ca93f965171202c17c0c59353ba67be86a",
};

impl Image {
    fn at(&self, server: &str) -> String {
        format!("{server}/{}@{}", self.repository, self.digest)
    }
}

/// One of the apps.
pub struct Target {
    /// The step's id, the app's host name label and the end of its Azure name.
    pub id: &'static str,
    pub name: &'static str,
    step_title: &'static str,
    why: &'static str,
    learn_url: &'static str,
    port: u16,
    images: &'static [&'static Image],
    /// A page only a working app shows, and what its HTML has on it (as the
    /// pinned image sends it).
    page: &'static str,
    shows: &'static str,
}

pub static DVWA: Target = Target {
    id: "dvwa", name: "DVWA",
    step_title: "Run DVWA for Defender EASM and pen tests",
    why: "DVWA (Damn Vulnerable Web Application) is a PHP app with the classic holes: SQL injection, command injection, file upload, cross-site scripting. It runs at security level low with its sign-in turned off, so a pen test reaches every page. It has no WAF, no Azure identity and no secrets, its database is made again by itself when a test breaks it, and the network around it blocks every connection out except to the Azure services that start it.",
    learn_url: juice::PEN_TEST_DOC,
    port: 80, images: &[&DVWA_IMAGE, &MARIADB_IMAGE],
    page: "/vulnerabilities/sqli/?id=1&Submit=Submit", shows: r"First name",
};
pub static WEBGOAT: Target = Target {
    id: "webgoat", name: "WebGoat",
    step_title: "Run WebGoat for Defender EASM and pen tests",
    why: "WebGoat is OWASP's Java app of lessons on web security holes. Its lessons are behind a sign-in: anyone can register on its first page, so a pen test that is given no account sees only what is in front of it. It has no WAF, no Azure identity and no secrets, and the network around it blocks every connection out except to the Azure services that start it.",
    learn_url: juice::PEN_TEST_DOC,
    port: 8080, images: &[&WEBGOAT_IMAGE],
    page: "/login", shows: r"<span>Web</span>Goat",
};

/// DVWA's start: its web server, and beside it a loop that makes the
/// database, at the start and whenever a test has emptied it. DVWA asks for
/// no sign-in and no form token here, so one request does it.
const DVWA_START: &str = r"(while :; do curl -s 'http://127.0.0.1/vulnerabilities/sqli/?id=1&Submit=Submit' | grep -q 'First name' || curl -s -o /dev/null -d create_db=1 http://127.0.0.1/setup.php; sleep 15; done) & exec docker-php-entrypoint apache2-foreground";
/// DVWA's database listens only inside the app and holds DVWA's own
/// practice data, so its name, user and password are no secret.
const DVWA_DB: &str = "dvwa";

impl Target {
    /// Whether an answer is this app's page, not one of Azure's while it starts.
    fn is_page(&self, success: bool, body: &str) -> bool {
        success && body.contains(self.shows)
    }

    pub fn all() -> [&'static Target; 2] {
        [&DVWA, &WEBGOAT]
    }

    pub fn chosen(&self, options: &LabOptions) -> bool {
        match self.id {
            "dvwa" => options.dvwa,
            _ => options.webgoat,
        }
    }

    /// Perception's token for its host name.
    pub fn token<'a>(&self, options: &'a LabOptions) -> &'a str {
        match self.id {
            "dvwa" => options.dvwa_token.trim(),
            _ => options.webgoat_token.trim(),
        }
    }

    pub fn host(&self, options: &LabOptions) -> Option<String> {
        zone_name(options).map(|zone| format!("{}.{zone}", self.id))
    }

    pub fn app_name(&self, lab_id: &str) -> String {
        named(lab_id, format!("me7lab-{lab_id}-{}", self.id))
    }

    fn app_base(&self, subscription_id: &str, lab_id: &str) -> String {
        format!("{}/providers/Microsoft.App/containerApps/{}", group_base(subscription_id, lab_id), self.app_name(lab_id))
    }

    pub fn app_url(&self, subscription_id: &str, lab_id: &str) -> String {
        format!("{}?{TARGET_API}", self.app_base(subscription_id, lab_id))
    }

    fn containers(&self, server: &str) -> Value {
        let env = |pairs: &[(&str, &str)]| pairs.iter().map(|(name, value)| json!({ "name": name, "value": value })).collect::<Vec<_>>();
        match self.id {
            "dvwa" => json!([
                {
                    "name": "dvwa", "image": DVWA_IMAGE.at(server), "command": ["/bin/sh", "-c", DVWA_START],
                    "env": env(&[
                        ("DB_SERVER", "127.0.0.1"), ("DB_DATABASE", DVWA_DB), ("DB_USER", DVWA_DB), ("DB_PASSWORD", DVWA_DB),
                        ("DEFAULT_SECURITY_LEVEL", "low"), ("DISABLE_AUTHENTICATION", "true"),
                    ]),
                    "resources": { "cpu": 0.25, "memory": "0.5Gi" }
                },
                {
                    "name": "database", "image": MARIADB_IMAGE.at(server), "args": ["--bind-address=127.0.0.1"],
                    "env": env(&[
                        ("MARIADB_RANDOM_ROOT_PASSWORD", "1"), ("MARIADB_DATABASE", DVWA_DB), ("MARIADB_USER", DVWA_DB), ("MARIADB_PASSWORD", DVWA_DB),
                    ]),
                    "resources": { "cpu": 0.25, "memory": "0.5Gi" }
                }
            ]),
            // At the root of its host name; the third setting tells it that
            // visitors came over HTTPS, so it does not send them to HTTP.
            _ => json!([{
                "name": "webgoat", "image": WEBGOAT_IMAGE.at(server),
                "env": env(&[
                    ("WEBGOAT_HOST", "0.0.0.0"), ("WEBGOAT_CONTEXT", "/"), ("SERVER_FORWARD_HEADERS_STRATEGY", "native"),
                    ("JAVA_TOOL_OPTIONS", "-XX:MaxRAMPercentage=60"),
                ]),
                "resources": { "cpu": 0.5, "memory": "1Gi" }
            }]),
        }
    }

    /// The app. Its identity only downloads its image: `lifecycle` None keeps
    /// it out of the app's reach.
    pub fn app_body(&self, lab_id: &str, region: &str, environment_id: &str, identity_id: &str, server: &str, custom_domains: &[Value]) -> Value {
        json!({
            "location": region,
            "tags": tags(lab_id),
            "identity": { "type": "UserAssigned", "userAssignedIdentities": { (identity_id): {} } },
            "properties": {
                "environmentId": environment_id,
                "configuration": {
                    "activeRevisionsMode": "Single",
                    "ingress": { "external": true, "targetPort": self.port, "transport": "auto", "allowInsecure": false, "customDomains": custom_domains },
                    "registries": [{ "server": server, "identity": identity_id }],
                    "identitySettings": [{ "identity": identity_id, "lifecycle": "None" }]
                },
                "template": { "containers": self.containers(server), "scale": { "minReplicas": 1, "maxReplicas": 1 } }
            }
        })
    }

    /// Whether `app` runs this version, for this lab.
    fn current(&self, app: &Value, lab_id: &str) -> bool {
        state(app) == "Succeeded" && naming::lab_of(app) == lab_id && self.runs_its_images(app)
    }

    /// Whether every container of `app` has the image of this version.
    fn runs_its_images(&self, app: &Value) -> bool {
        let running = app.pointer("/properties/template/containers").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        running.len() == self.images.len() && running.iter().zip(self.images).all(|(container, image)| text(container, "/image").ends_with(image.digest))
    }
}

/// Whether you stopped the app (Azure then bills nothing for it).
fn stopped(app: &Value) -> bool {
    text(app, "/properties/runningStatus").eq_ignore_ascii_case("Stopped")
}

// ------------------------------------------------------------ options

/// Whether the lab has any of the apps.
pub fn chosen(options: &LabOptions) -> bool {
    Target::all().iter().any(|target| target.chosen(options))
}

/// The label the apps' host names are under, "lab" when none is given.
fn label(options: &LabOptions) -> String {
    let label = options.targets_label.trim();
    if label.is_empty() { "lab".into() } else { label.to_ascii_lowercase() }
}

/// A certificate holds a host name of at most 64 characters.
const CERTIFICATE_NAME: usize = 64;

fn too_long(options: &LabOptions) -> bool {
    Target::all().iter().filter_map(|target| target.host(options)).any(|host| host.len() > CERTIFICATE_NAME)
}

/// Whether the apps' name can be used beside those of Juice Shop.
fn name_fits(options: &LabOptions) -> bool {
    let label = label(options);
    dns::valid_label(&label) && label != options.juice_host.trim().to_ascii_lowercase() && !(options.juice_waf && label == super::juice_waf::label(options)) && !too_long(options)
}

/// Gives the apps the first usual name that is free when theirs cannot be
/// used. Their codes from Perception were for the old host names.
pub fn free_name(options: &mut LabOptions) {
    if !chosen(options) || name_fits(options) {
        return;
    }
    let had = options.targets_label.clone();
    for name in ["", "apps", "web", "w"] {
        options.targets_label = name.into();
        if name_fits(options) {
            options.dvwa_token.clear();
            options.webgoat_token.clear();
            return;
        }
    }
    options.targets_label = had;
}

/// The name the apps' host names are under.
pub fn name_in_use(options: &LabOptions) -> Option<String> {
    chosen(options).then(|| label(options))
}

/// The DNS zone of the apps, such as lab.contoso.com.
pub fn zone_name(options: &LabOptions) -> Option<String> {
    let domain = options.juice_domain.trim().trim_end_matches('.').to_ascii_lowercase();
    (!domain.is_empty()).then(|| format!("{}.{domain}", label(options)))
}

/// The host names of the chosen apps, with their step ids.
pub fn hosts(options: &LabOptions) -> Vec<(&'static Target, String)> {
    Target::all().into_iter().filter(|target| target.chosen(options)).filter_map(|target| Some((target, target.host(options)?))).collect()
}

/// Whether `host` is the host name of one of the apps, chosen or not.
pub fn is_host(options: &LabOptions, host: &str) -> bool {
    Target::all().iter().any(|target| target.host(options).as_deref() == Some(host))
}

/// An address on the internet, for the one connection the apps may open.
fn public_address(value: &str) -> bool {
    value.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| {
        let [a, b, ..] = ip.octets();
        !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_documentation() || a == 0 || a >= 224 || (a == 100 && (64..128).contains(&b)))
            // Azure's own platform address.
            && value != "168.63.129.16"
    })
}

/// The rules for the fields; the window applies the same ones.
pub fn check_options(options: &LabOptions) -> Result<(), String> {
    for target in Target::all() {
        let token = target.token(options);
        if token.len() > 255 || !token.chars().all(|c| c.is_ascii_graphic() && c != '"') {
            return Err("Paste Perception's token as it is shown: at most 255 characters, no spaces or quotes.".into());
        }
    }
    let callback = options.targets_callback.trim();
    if !callback.is_empty() && !public_address(callback) {
        return Err("Enter one public IPv4 address for the pen test tool, such as the one your tool's server has on the internet, or leave it empty.".into());
    }
    if !chosen(options) {
        return Ok(());
    }
    if !options.juice_shop {
        return Err("DVWA and WebGoat get their host names under Juice Shop's domain: turn Juice Shop on too, or turn both off.".into());
    }
    let domain = options.juice_domain.trim().trim_end_matches('.');
    // webgoat, a name of one letter and the two dots.
    if domain.len() + "webgoat.a.".len() > CERTIFICATE_NAME {
        return Err("This domain is too long for DVWA and WebGoat: their host names would be longer than the 64 characters a certificate allows. Use a shorter domain, or turn both off.".into());
    }
    let label = label(options);
    if !dns::valid_label(&label) {
        return Err("Enter one name for the vulnerable web apps, such as lab: lowercase letters, digits and hyphens, no dots.".into());
    }
    let zone = zone_name(options);
    if zone.is_none() {
        // The domain comes with Hydrate; the names are checked with it.
        return Ok(());
    }
    if zone == juice::host_name(options) || (options.juice_waf && zone == super::juice_waf::host_name(options)) {
        return Err(format!("The name {label} is already a Juice Shop's host name. Choose another one for the vulnerable web apps, such as lab."));
    }
    if too_long(options) {
        return Err("The host names of the vulnerable web apps would be longer than the 64 characters a certificate allows. Choose a shorter name.".into());
    }
    Ok(())
}

// ------------------------------------------------------------ names

pub fn rg_name(lab_id: &str) -> String {
    named(lab_id, format!("rg-me7lab-{lab_id}-targets"))
}

/// Where Azure keeps the network's load balancer and addresses. Azure makes
/// and deletes it with the environment.
pub fn infrastructure_group(lab_id: &str) -> String {
    named(lab_id, format!("rg-me7lab-{lab_id}-targets-azure"))
}

fn group_base(subscription_id: &str, lab_id: &str) -> String {
    format!("{ARM}/subscriptions/{subscription_id}/resourceGroups/{}", rg_name(lab_id))
}

pub fn group_url(subscription_id: &str, lab_id: &str) -> String {
    format!("{}?{GROUP_API}", group_base(subscription_id, lab_id))
}

pub fn group_label(lab_id: &str) -> String {
    format!("Resource group {} of DVWA and WebGoat", rg_name(lab_id))
}

pub fn environment_name(lab_id: &str) -> String {
    named(lab_id, format!("cae-me7lab-{lab_id}-targets"))
}

pub fn security_group_name(lab_id: &str) -> String {
    named(lab_id, format!("nsg-me7lab-{lab_id}-targets"))
}

pub fn network_name(lab_id: &str) -> String {
    named(lab_id, format!("vnet-me7lab-{lab_id}-targets"))
}

pub fn identity_name(lab_id: &str) -> String {
    named(lab_id, format!("id-me7lab-{lab_id}-targets"))
}

/// Unique in all of Azure, letters and digits only.
pub fn registry_name(lab_id: &str, tenant_id: &str) -> String {
    named(lab_id, format!("acrme7lab{lab_id}{}", super::global_tail(lab_id, tenant_id))).replace('-', "")
}

/// The managed certificate's name for a host name.
pub fn certificate_name(lab_id: &str, host: &str) -> String {
    let mut name = named(lab_id, format!("me7lab-{}", host.replace('.', "-")));
    name.truncate(60);
    name.trim_end_matches('-').to_owned()
}

fn tags(lab_id: &str) -> Value {
    json!({ (naming::tag(lab_id)): lab_id, "managed-by": named(lab_id, "Microsoft ME7 Lab Hydrator") })
}

fn in_group(ctx: &StepCtx<'_>, path: &str) -> String {
    format!("{}/providers/{path}", group_base(&ctx.lab.subscription_id, &ctx.lab.lab_id))
}

fn environment_url(ctx: &StepCtx<'_>) -> String {
    in_group(ctx, &format!("Microsoft.App/managedEnvironments/{}?{APP_API}", environment_name(&ctx.lab.lab_id)))
}

fn registry_base(ctx: &StepCtx<'_>) -> String {
    in_group(ctx, &format!("Microsoft.ContainerRegistry/registries/{}", registry_name(&ctx.lab.lab_id, &ctx.lab.tenant_id)))
}

fn security_group_base(ctx: &StepCtx<'_>) -> String {
    in_group(ctx, &format!("Microsoft.Network/networkSecurityGroups/{}", security_group_name(&ctx.lab.lab_id)))
}

fn identity_base(ctx: &StepCtx<'_>) -> String {
    in_group(ctx, &format!("Microsoft.ManagedIdentity/userAssignedIdentities/{}", identity_name(&ctx.lab.lab_id)))
}

// ------------------------------------------------------------ the network's rules

/// Azure's name for a region's storage addresses. A few regions go by an
/// earlier name there.
fn storage_tag(region: &str) -> String {
    let region = match region {
        "germanywestcentral" => "germanywc",
        "germanynorth" => "germanyn",
        "norwayeast" => "norwaye",
        "norwaywest" => "norwayw",
        "switzerlandnorth" => "switzerlandn",
        "switzerlandwest" => "switzerlandw",
        "francecentral" => "centralfrance",
        "francesouth" => "southfrance",
        "brazilsoutheast" => "brazilse",
        other => other,
    };
    format!("Storage.{region}")
}

/// What the apps' network lets out: only what Azure needs to start them
/// (Microsoft's list for Container Apps), and the one address you asked for.
pub fn rules(region: &str, callback: &str) -> Vec<Value> {
    let rule = |name: &str, priority: u32, access: &str, protocol: &str, to: &str, port: &str| {
        json!({ "name": name, "properties": {
            "priority": priority, "direction": "Outbound", "access": access, "protocol": protocol,
            "sourceAddressPrefix": "*", "sourcePortRange": "*", "destinationAddressPrefix": to, "destinationPortRange": port
        }})
    };
    let mut rules = vec![
        rule("AllowAppImages", 100, "Allow", "Tcp", "AzureContainerRegistry", "443"),
        rule("AllowImageStorage", 110, "Allow", "Tcp", &storage_tag(region), "443"),
        rule("AllowSignIn", 120, "Allow", "Tcp", "AzureActiveDirectory", "443"),
        rule("AllowSystemImages", 130, "Allow", "Tcp", "MicrosoftContainerRegistry", "443"),
        rule("AllowSystemImageDelivery", 140, "Allow", "Tcp", "AzureFrontDoor.FirstParty", "443"),
        rule("AllowOwnSubnet", 150, "Allow", "*", SUBNET, "*"),
        rule("AllowAzureDns", 160, "Allow", "*", "168.63.129.16", "53"),
    ];
    if !callback.is_empty() {
        rules.push(rule(CALLBACK_RULE, 200, "Allow", "*", callback, "*"));
    }
    rules.push(rule("DenyEverythingElse", 4000, "Deny", "*", "*", "*"));
    rules
}

const CALLBACK_RULE: &str = "AllowPenTestTool";

/// Whether the security group has every rule as wanted, and no way out for a
/// pen test tool you no longer name. Rules a policy of your organization
/// added are left out of it.
fn rules_hold(group: &Value, wanted: &[Value]) -> bool {
    let has = group.pointer("/properties/securityRules").and_then(Value::as_array).cloned().unwrap_or_default();
    let same = |a: &Value, b: &Value| {
        ["/properties/priority", "/properties/access", "/properties/direction", "/properties/protocol", "/properties/destinationAddressPrefix", "/properties/destinationPortRange"]
            .iter()
            .all(|key| match (a.pointer(key), b.pointer(key)) {
                (Some(Value::String(a)), Some(Value::String(b))) => a.eq_ignore_ascii_case(b),
                (a, b) => a == b,
            })
    };
    let find = |name: &str| has.iter().find(|rule| text(rule, "/name").eq_ignore_ascii_case(name));
    wanted.iter().all(|rule| find(&text(rule, "/name")).is_some_and(|there| same(there, rule)))
        && (find(CALLBACK_RULE).is_none() || wanted.iter().any(|rule| text(rule, "/name") == CALLBACK_RULE))
}

/// Outbound rules somebody else added that let more out: they count before
/// the app's own last rule, which denies the rest.
fn other_ways_out(group: &Value, wanted: &[Value]) -> Vec<String> {
    let last = wanted.iter().filter_map(|rule| rule.pointer("/properties/priority").and_then(Value::as_u64)).max().unwrap_or_default();
    let rules = group.pointer("/properties/securityRules").and_then(Value::as_array).cloned().unwrap_or_default();
    rules
        .iter()
        .filter(|rule| text(rule, "/properties/direction").eq_ignore_ascii_case("Outbound") && text(rule, "/properties/access").eq_ignore_ascii_case("Allow"))
        .filter(|rule| rule.pointer("/properties/priority").and_then(Value::as_u64).is_some_and(|priority| priority < last))
        .map(|rule| text(rule, "/name"))
        .filter(|name| !wanted.iter().any(|ours| text(ours, "/name").eq_ignore_ascii_case(name)))
        .collect()
}

// ------------------------------------------------------------ the DNS zone

pub fn zone_label(zone: &str) -> String {
    format!("{ZONE_LABEL}{zone}")
}

const ZONE_LABEL: &str = "DNS zone ";

/// Whether a recorded change is the zone, which shares its step id (and so
/// your choice to keep or remove it) with the Juice Shop home.
pub fn is_zone(change: &Change) -> bool {
    matches!(change, Change::Created { label, .. } if label.starts_with(ZONE_LABEL))
}

/// Dehydrate's line for the zone when it stays.
pub const ZONE_KEPT: &str = "Kept: the DNS zone of DVWA and WebGoat stays with the Juice Shop home and still costs money, about US$0.50 a month, so the NS records at your DNS provider keep working and the next Hydrate asks for none. To remove it, choose Dehydrate lab again and Remove.";

/// Dehydrate's line for the NS records while the zone stays.
pub const NS_KEPT: &str = "Left as is: keep these records at your DNS provider. The DNS zone they point at stays with the Juice Shop home.";

/// Dehydrate's line for the NS records once the zone is gone.
pub fn ns_remove_hint(label: &str) -> String {
    let zone = label.strip_prefix(NS_LABEL).unwrap_or(label);
    format!("At your DNS provider, remove the NS records for {zone} now: their DNS zone is gone, and left there they could let someone else answer for that name.")
}

const NS_LABEL: &str = "NS records for ";

/// The zone a recorded change made, by its label.
pub fn zone_of(label: &str) -> Option<&str> {
    label.strip_prefix(ZONE_LABEL)
}

/// What to remove at your DNS provider once `zone` is gone, for a lab whose
/// record no longer names the records (an earlier Dehydrate kept them).
pub fn ns_reminder(zone: &str) -> super::Residual {
    let label = format!("{NS_LABEL}{zone}");
    super::Residual { reason: ns_remove_hint(&label), label, portal_url: Some(DELEGATE_DOC.into()) }
}

/// Puts the zone and the records you add on this lab's record, once: also
/// for a lab that finds them there from an earlier lab or another computer.
fn note_zone(ctx: &StepCtx<'_>, zone: &str, url: &str) -> Result<(), String> {
    record_zone(ctx, zone, url)?;
    ctx.record(Change::Manual {
        label: format!("{NS_LABEL}{zone}"),
        undo_hint: format!("The four NS records for {zone} at your DNS provider. Keep them while you keep the Juice Shop home; Dehydrate says when to remove them."),
        portal_url: DELEGATE_DOC.into(),
    })
}

/// The zone on the lab's record, with the Juice Shop home it stays in: the
/// new entry, or None when it is there already.
fn record_zone(ctx: &StepCtx<'_>, zone: &str, url: &str) -> Result<Option<i64>, String> {
    if ctx.recorded(url)? {
        return Ok(None);
    }
    ctx.journal.record(&ctx.lab.lab_id, juice::HOME_STEP, &Change::Created { label: zone_label(zone), delete_url: url.to_owned(), purge_url: None }).map(Some)
}

/// Whether `url` is a DNS zone in this Juice Shop home, not a record of one.
pub fn is_zone_in(home: &Home, url: &str) -> bool {
    let zones = home.zone_base("");
    url.strip_prefix(zones.as_str()).is_some_and(|rest| rest.split('?').next().is_some_and(|zone| !zone.is_empty() && !zone.contains('/')))
}

/// The DNS zones the lab's options use that are in Azure now, by their
/// label: they stay with the Juice Shop home and cost a little there.
pub async fn zones_there(api: &dyn Api, lab: &super::LabContext) -> Result<Vec<String>, String> {
    let Some(zone) = zone_name(&lab.options).filter(|_| chosen(&lab.options) && !lab.subscription_id.is_empty()) else { return Ok(vec![]) };
    let mut found = vec![];
    for home in Home::open_to(&lab.lab_id, &lab.subscription_id) {
        if super::get_opt_registered(api, &format!("{}?{DNS_API}", home.zone_base(&zone))).await?.is_some() && !found.contains(&zone_label(&zone)) {
            found.push(zone_label(&zone));
        }
    }
    Ok(found)
}

/// Said of that zone when the bill is checked.
pub const ZONE_STAYS: &str = "Left as is: it stays with your Juice Shop home, so the NS records at your DNS provider keep working. It costs about US$0.50 a month. To delete it, choose Dehydrate and Remove for the Juice Shop home.";

/// The zone in the Juice Shop home, if it is there.
async fn zone_there(ctx: &StepCtx<'_>, zone: &str) -> Result<(String, Option<Value>), String> {
    let base = Home::of(ctx).await?.zone_base(zone);
    let there = super::get_opt_registered(ctx.api, &format!("{base}?{DNS_API}")).await?;
    Ok((base, there))
}

fn name_servers(zone: &Value) -> Vec<String> {
    zone.pointer("/properties/nameServers").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(|n| n.trim_end_matches('.').to_ascii_lowercase()).collect()
}

/// The NS records you add, with what public DNS shows now; none before the
/// zone is there.
pub(super) async fn delegation(ctx: &StepCtx<'_>) -> Result<Vec<DnsRecord>, String> {
    let options = &ctx.lab.options;
    let Some(zone) = zone_name(options).filter(|_| chosen(options)) else { return Ok(Vec::new()) };
    let (_, Some(there)) = zone_there(ctx, &zone).await? else { return Ok(Vec::new()) };
    let mut rows: Vec<DnsRecord> = name_servers(&there)
        .into_iter()
        .map(|server| DnsRecord { kind: "NS", name: label(options), fqdn: zone.clone(), value: server, required: true, status: RecordStatus::Waiting, seen: Vec::new(), note: String::new() })
        .collect();
    dns::look_up(&mut rows).await;
    settle_partial(&mut rows);
    Ok(rows)
}

/// With some of the NS records added, public DNS names only servers of the
/// lab's own zone: the others are still to add, and nobody else's zone is
/// in the way.
fn settle_partial(rows: &mut [DnsRecord]) {
    let ours: Vec<String> = rows.iter().map(|r| r.value.clone()).collect();
    for row in rows.iter_mut().filter(|r| r.status == RecordStatus::Wrong && r.seen.iter().all(|s| ours.contains(s))) {
        row.status = RecordStatus::Missing;
        row.seen.clear();
        row.note = dns::note(row);
    }
}

pub struct TargetsDns;

#[async_trait]
impl Step for TargetsDns {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: DNS_STEP, stage: "Security operations", title: "Add the DNS records of DVWA and WebGoat at your DNS provider",
            why: "DVWA and WebGoat get their host names under one name of your domain, such as lab.contoso.com, and that name is all Defender EASM is told: it finds the apps under it by itself. The app makes a DNS zone for the name in Azure (about US$0.50 a month), and you add its four NS records at your DNS provider once. From then on the app adds and removes every record there itself, and nothing else of your domain changes. Dehydrate keeps the zone with the Juice Shop home, so the next Hydrate asks for nothing.",
            mode: StepMode::Guided, reversibility: Reversibility::Partial,
            learn_url: DELEGATE_DOC, portal_url: None,
            depends_on: &[juice::STEP], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let Some(zone) = zone_name(&ctx.lab.options).filter(|_| chosen(&ctx.lab.options)) else {
            return Ok(Inspection::Done { evidence: "Not chosen in Lab options.".into() });
        };
        if zone_there(ctx, &zone).await?.1.is_none() {
            return Ok(Inspection::Needed { changes: vec![format!("Make the DNS zone {zone} in Azure (about US$0.50 a month) and show the four NS records to add once at your DNS provider")] });
        }
        let records = delegation(ctx).await?;
        let found = !records.is_empty() && records.iter().all(|r| r.status == RecordStatus::Found);
        // A network that blocks public DNS does not undo what was seen before.
        let seen_before = records.iter().all(|r| r.status == RecordStatus::Unchecked) && ctx.output(DELEGATED)?.as_deref() == Some(&zone);
        if found || seen_before {
            return Ok(Inspection::Done { evidence: format!("{zone} is answered by its DNS zone in Azure, where the app keeps the records of DVWA and WebGoat.") });
        }
        Ok(Inspection::Needed { changes: records.iter().filter(|r| r.status != RecordStatus::Found).map(|r| format!("{} {} → {}: {}", r.kind, r.name, r.value, r.note.trim_end_matches('.'))).collect() })
    }

    /// Makes the zone, and says which records to add.
    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let zone = zone_name(&ctx.lab.options).ok_or(super::web_addresses::WAITS)?;
        register_provider(ctx, "Microsoft.Network").await?;
        let home = Home::of(ctx).await?;
        let (base, there) = zone_there(ctx, &zone).await?;
        let url = format!("{base}?{DNS_API}");
        let there = match there {
            Some(there) => there,
            None => {
                // On record before Azure is asked: an answer that gets lost
                // leaves no zone nobody knows of.
                let entry = record_zone(ctx, &zone, &url)?;
                match ctx.api.call(Method::Put, &url, Some(json!({ "location": "global", "tags": home.zone_tags(), "properties": { "zoneType": "Public" } }))).await {
                    Ok(made) => made,
                    Err(e) => {
                        if let (Some(entry), true) = (entry, e.definitely_refused()) {
                            ctx.journal.discard(entry)?;
                        }
                        return Err(e.to_string());
                    }
                }
            }
        };
        note_zone(ctx, &zone, &url)?;
        super::web_addresses::asked(ctx)?;
        // Azure's free certificates come from DigiCert. The zone says so
        // itself, whatever the CAA records of your domain say.
        let caa = json!({ "properties": { "TTL": 300, "caaRecords": [{ "flags": 0, "tag": "issue", "value": "digicert.com" }] } });
        ctx.api.call(Method::Put, &format!("{base}/CAA/@?{DNS_API}"), Some(caa)).await.map_err(|e| e.to_string())?;
        let servers = name_servers(&there);
        if servers.is_empty() {
            return Err(format!("Azure made the DNS zone {zone} but has not named its servers yet. Choose Continue hydrating in a minute."));
        }
        let (name, values) = (label(&ctx.lab.options), servers.join(", "));
        // Two texts: what to add, and what follows.
        Ok([
            format!("At your DNS provider, add {} NS records, all with the name {name}, one for each value: {values}.", servers.len()),
            "You do this once: the app reads public DNS by itself, marks this step done and goes on, or does so with Continue hydrating when the run has ended.".to_owned(),
        ]
        .join(" "))
    }

    /// A step you finish yourself is only checked: what the check found is
    /// kept too.
    async fn verify(&self, ctx: &StepCtx<'_>) -> Result<bool, String> {
        let Inspection::Done { evidence } = self.inspect(ctx).await? else { return Ok(false) };
        self.found_done(ctx, &evidence).await?;
        Ok(true)
    }

    async fn found_done(&self, ctx: &StepCtx<'_>, _evidence: &str) -> Result<(), String> {
        let Some(zone) = zone_name(&ctx.lab.options).filter(|_| chosen(&ctx.lab.options)) else { return Ok(()) };
        note_zone(ctx, &zone, &format!("{}?{DNS_API}", Home::of(ctx).await?.zone_base(&zone)))?;
        ctx.set_output(DELEGATED, &zone)
    }

    async fn records(&self, ctx: &StepCtx<'_>) -> Result<Vec<DnsRecord>, String> {
        delegation(ctx).await
    }

    fn apply_asks(&self) -> bool {
        true
    }

    fn verify_timeout(&self) -> Duration {
        Duration::from_secs(30)
    }
}

// ------------------------------------------------------------ the network

pub struct TargetsNetwork;

fn group(ctx: &StepCtx<'_>) -> Group {
    let id = &ctx.lab.lab_id;
    Group { name: rg_name(id), url: group_url(&ctx.lab.subscription_id, id), label: group_label(id), tags: tags(id) }
}

async fn own_group(ctx: &StepCtx<'_>) -> Result<(), String> {
    let group = group(ctx);
    if group.found(ctx).await? { Ok(()) } else { group.make(ctx).await }
}

/// A network begun in a region that then had no room for the apps: once you
/// chose another region, its group goes and is made again, because Azure
/// moves none of it.
async fn start_over_elsewhere(ctx: &StepCtx<'_>) -> Result<(), String> {
    let begun = ctx.get_opt_registered(&format!("{}?{NET_API}", security_group_base(ctx))).await?.map(|group| location(&group));
    if begun.is_none_or(|region| region.is_empty() || region.eq_ignore_ascii_case(&ctx.lab.options.region)) {
        return Ok(());
    }
    let (name, url) = (rg_name(&ctx.lab.lab_id), group_url(&ctx.lab.subscription_id, &ctx.lab.lab_id));
    ctx.note(format!("Deleting resource group {name}, begun in another region, to make it in {}…", ctx.lab.options.region));
    ctx.api.delete(&url).await.map_err(|e| e.to_string())?;
    if !gone_within(ctx, &url, 15).await? {
        return Err(still_deleting(&name));
    }
    own_group(ctx).await
}

#[async_trait]
impl Step for TargetsNetwork {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: NETWORK_STEP, stage: "Security operations", title: "Build an isolated network for the vulnerable web apps",
            why: "DVWA and WebGoat are meant to be broken into, so they get a resource group and a private network of their own, apart from the lab and from Juice Shop. Visitors reach the apps over HTTPS, but the apps cannot open connections to the internet: the network's rules let out only what Azure itself needs to start them (its own name servers and a few Microsoft services), and the one address you may name on Web app attack and defense for a pen test tool that needs a call back. Their images come from a small registry the app fills. Dehydrate deletes the group with everything in it.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: NETWORK_DOC, portal_url: None,
            depends_on: &["resource-group"], est_monthly_usd: NETWORK_USD,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let id = &ctx.lab.lab_id;
        if !chosen(&ctx.lab.options) {
            return not_chosen(ctx, &group_url(&ctx.lab.subscription_id, id), "The isolated network of DVWA and WebGoat");
        }
        let group = ctx.api.get_opt(&group_url(&ctx.lab.subscription_id, id)).await?;
        if group.as_ref().is_some_and(deleting) {
            return Ok(Inspection::Needed { changes: vec![format!("Wait for Azure to finish deleting resource group {}, then build the network again", rg_name(id))] });
        }
        let region = &ctx.lab.options.region;
        let environment = if group.is_some() { ctx.get_opt_registered(&environment_url(ctx)).await? } else { None };
        let registry = if group.is_some() { ctx.get_opt_registered(&format!("{}?{REGISTRY_API}", registry_base(ctx))).await? } else { None };
        let ready = |resource: &Option<Value>| resource.as_ref().is_some_and(|r| state(r) == "Succeeded");
        if !ready(&environment) || !ready(&registry) {
            let mut changes = vec![
                    format!("Make resource group {} in {region} with a private network that blocks connections out, except to the Azure services that start the apps", rg_name(id)),
                    format!("Make the apps' environment {} and their registry, about US${NETWORK_USD} a month together", environment_name(id)),
                ];
            if environment.is_none() {
                changes.extend(super::plan::cost_again(ctx, NETWORK_USD)?);
            }
            return Ok(Inspection::Needed { changes });
        }
        let rules = rules(&location(environment.as_ref().expect("checked above")), ctx.lab.options.targets_callback.trim());
        let security = ctx.get_opt_registered(&format!("{}?{NET_API}", security_group_base(ctx))).await?;
        if !security.as_ref().is_some_and(|group| rules_hold(group, &rules)) {
            return Ok(Inspection::Needed { changes: vec![format!("Set the rules of the network {} to what you chose", network_name(id))] });
        }
        let callback = ctx.lab.options.targets_callback.trim();
        let mut evidence = if callback.is_empty() {
            format!("The apps' network in {} blocks connections out, except to the Azure services that start them.", rg_name(id))
        } else {
            format!("The apps' network in {} blocks connections out, except to the Azure services that start them and to {callback}.", rg_name(id))
        };
        let extra = security.as_ref().map(|group| other_ways_out(group, &rules)).unwrap_or_default();
        if !extra.is_empty() {
            evidence.push_str(&format!(" Rules the app did not make open more ways out: {}. Check them in the Azure portal, on {}.", extra.join(", "), security_group_name(id)));
        }
        Ok(Inspection::Done { evidence })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        for provider in ["Microsoft.App", "Microsoft.ContainerRegistry", "Microsoft.ManagedIdentity"] {
            register_provider(ctx, provider).await?;
        }
        own_group(ctx).await?;
        let id = &ctx.lab.lab_id;
        // Where the network is, whatever region Lab options name by now.
        let there = ctx.get_opt_registered(&environment_url(ctx)).await?.filter(|e| !needs_put(Some(e))).map(|e| location(&e)).filter(|l| !l.is_empty());
        let region = match there {
            Some(region) => region,
            None => {
                start_over_elsewhere(ctx).await?;
                ctx.lab.options.region.clone()
            }
        };

        // The rules first: nothing of the apps is ever there without them.
        let security = security_group_base(ctx);
        let security_url = format!("{security}?{NET_API}");
        let wanted = rules(&region, ctx.lab.options.targets_callback.trim());
        if !ctx.api.get_opt(&security_url).await?.is_some_and(|group| rules_hold(&group, &wanted)) {
            ctx.note("Setting the rules of the apps' network…");
            ctx.api.call(Method::Put, &security_url, Some(json!({ "location": region, "tags": tags(id), "properties": { "securityRules": wanted } }))).await.map_err(|e| e.to_string())?;
        }
        wait_ready(ctx, &security_url, "The rules of the apps' network", 5).await?;
        let network = in_group(ctx, &format!("Microsoft.Network/virtualNetworks/{}", network_name(id)));
        put_ready(ctx, &format!("{network}?{NET_API}"), json!({
            "location": region, "tags": tags(id),
            "properties": {
                "addressSpace": { "addressPrefixes": ["10.90.0.0/24"] },
                "subnets": [{ "name": "apps", "properties": {
                    "addressPrefix": SUBNET,
                    "networkSecurityGroup": { "id": id_of(&security) },
                    "delegations": [{ "name": "container-apps", "properties": { "serviceName": "Microsoft.App/environments" } }]
                }}]
            }
        }), "The apps' network", false, 5).await?;

        // The registry, and an identity that can only download from it.
        let registry = registry_base(ctx);
        put_ready(ctx, &format!("{registry}?{REGISTRY_API}"), json!({
            "location": region, "tags": tags(id), "sku": { "name": "Basic" }, "properties": { "adminUserEnabled": false }
        }), "The apps' registry", false, 5).await?;
        let identity_url = format!("{}?{IDENTITY_API}", identity_base(ctx));
        let identity = match ctx.api.get_opt(&identity_url).await? {
            Some(identity) => identity,
            None => ctx.api.call(Method::Put, &identity_url, Some(json!({ "location": region, "tags": tags(id) }))).await.map_err(|e| e.to_string())?,
        };
        let principal = text(&identity, "/properties/principalId");
        let assignment = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, format!("{registry}|{principal}|{ACR_PULL}").as_bytes());
        let role_url = format!("{registry}/providers/Microsoft.Authorization/roleAssignments/{assignment}?{ROLE_API}");
        if ctx.api.get_opt(&role_url).await?.is_none() {
            let body = json!({ "properties": {
                "roleDefinitionId": format!("/subscriptions/{}/providers/Microsoft.Authorization/roleDefinitions/{ACR_PULL}", ctx.lab.subscription_id),
                "principalId": principal, "principalType": "ServicePrincipal"
            }});
            let mut tries = 0;
            // Entra takes a minute or two to show Azure a new identity.
            while let Err(e) = ctx.api.call(Method::Put, &role_url, Some(body.clone())).await {
                tries += 1;
                if tries >= 8 || !e.to_string().contains("PrincipalNotFound") {
                    return Err(e.to_string());
                }
                super::stop::pause(&ctx.lab.lab_id, Duration::from_secs(15)).await?;
            }
        }

        // The environment takes about five minutes.
        put_ready(ctx, &environment_url(ctx), json!({
            "location": region, "tags": tags(id),
            "properties": {
                "infrastructureResourceGroup": infrastructure_group(id),
                "vnetConfiguration": { "internal": false, "infrastructureSubnetId": format!("{}/subnets/apps", id_of(&network)) },
                "workloadProfiles": [{ "name": "Consumption", "workloadProfileType": "Consumption" }]
            }
        }), "The apps' environment", false, 25).await?;
        Ok(format!("The isolated network is ready in {}.", rg_name(id)))
    }
}

// ------------------------------------------------------------ the apps

/// A step that runs one of the apps.
pub struct RunTarget(pub &'static Target);

/// Copies an image into the lab's registry; Azure does the copying. When a
/// public registry refuses, the next one that has the image is asked.
async fn copy_image(ctx: &StepCtx<'_>, image: &Image) -> Result<(), String> {
    let mut refused = Vec::new();
    for (registry, name) in image.sources {
        ctx.note(format!("Copying the image {} from {registry} into the lab's registry…", image.repository));
        match copy_from(ctx, image, registry, name).await? {
            Ok(()) => return Ok(()),
            Err(why) => refused.push(format!("{registry}: {}", super::closed(&why))),
        }
    }
    Err(format!("Azure could not copy the image {} into the lab's registry. Public registries limit anonymous downloads: if that is the cause, wait an hour, then choose Continue hydrating. {}", image.repository, refused.join(" ")))
}

/// One try. The inner error is why Azure could not copy it from there.
async fn copy_from(ctx: &StepCtx<'_>, image: &Image, registry: &str, name: &str) -> Result<Result<(), String>, String> {
    let url = format!("{}/importImage?{REGISTRY_API}", registry_base(ctx));
    let body = json!({ "source": { "registryUri": registry, "sourceImage": format!("{name}@{}", image.digest) }, "targetTags": [format!("{}:pinned", image.repository)], "mode": "Force" });
    let follow = match ctx.api.start(Method::Post, &url, Some(body)).await {
        Ok((_, None)) => return Ok(Ok(())),
        Ok((_, Some(follow))) => follow,
        Err(ApiError::Failed(why)) => return Ok(Err(why.to_string())),
        Err(e) => return Err(e.to_string()),
    };
    for _ in 0..60 {
        super::stop::pause(&ctx.lab.lab_id, super::POLL).await?;
        let reply = ctx.api.send(Method::Get, &follow, None).await?;
        let said = text(&reply.body, "/status");
        if !reply.ok() || ["Failed", "Canceled"].contains(&said.as_str()) {
            let why = text(&reply.body, "/error/message");
            return Ok(Err(if why.is_empty() { format!("{} {said}", reply.status) } else { why.chars().take(400).collect() }));
        }
        if reply.status != 202 && (said.is_empty() || said == "Succeeded") {
            return Ok(Ok(()));
        }
    }
    Err(format!("Azure is still copying the image {}. Choose Continue hydrating in a few minutes.", image.repository))
}

/// Whether `target` shows its page at `host`.
#[cfg(not(test))]
pub(super) async fn shows_its_page(target: &Target, host: &str, seconds: u64, dns: Dns) -> Result<(), String> {
    let (status, body) = super::probe::get(host, target.page, seconds, dns).await?;
    if target.is_page(status.is_success(), &body) { Ok(()) } else { Err(format!("answered {status} without the page the app expects")) }
}

#[cfg(test)]
pub(super) async fn shows_its_page(_target: &Target, _host: &str, _seconds: u64, _dns: Dns) -> Result<(), String> {
    Ok(())
}

/// Waits until the app shows its page at `host`, up to about 6 minutes, and
/// says whether it opens on this computer too.
async fn wait_for_page(ctx: &StepCtx<'_>, target: &'static Target, host: &str) -> Result<Reach, String> {
    let mut last = String::new();
    for attempt in 0..36 {
        match reach::of(App::Target(target), host, 30).await {
            Reach::Wrong(why) | Reach::Unknown(why) => last = why,
            opens => return Ok(opens),
        }
        if attempt % 6 == 0 {
            ctx.note(format!("Waiting for {} to answer at https://{host}…", target.name));
        }
        super::stop::pause(&ctx.lab.lab_id, super::POLL).await?;
    }
    Err(format!("https://{host} did not answer as {}: {last}. Choose Continue hydrating in a few minutes.", target.name))
}

/// The records the app keeps for a host name in the zone: (type, name, the
/// value), Perception's token only once you pasted it.
fn app_records(target: &Target, fqdn: &str, verification_id: &str, token: &str) -> Vec<(&'static str, String, String)> {
    let mut records = vec![("CNAME", target.id.to_owned(), fqdn.to_owned()), ("TXT", format!("asuid.{}", target.id), verification_id.to_owned())];
    if !token.is_empty() {
        records.push(owner_record(target, token));
    }
    records
}

/// The record that shows Perception who owns the app's host name.
fn owner_record(target: &Target, token: &str) -> (&'static str, String, String) {
    ("TXT", format!("_msft-verify.{}", target.id), token.to_owned())
}

fn record_properties(kind: &str, value: &str) -> Value {
    match kind {
        "CNAME" => json!({ "TTL": 300, "CNAMERecord": { "cname": value } }),
        // A DNS server keeps a text in pieces of 255 characters at most, and a token is no longer.
        _ => json!({ "TTL": 300, "TXTRecords": [{ "value": [value] }] }),
    }
}

/// A record's value as Azure has it.
fn record_value(record: &Value) -> String {
    let texts = || record.pointer("/properties/TXTRecords/0/value").and_then(Value::as_array).map(|parts| parts.iter().filter_map(Value::as_str).collect::<String>());
    Some(text(record, "/properties/CNAMERecord/cname")).filter(|v| !v.is_empty()).or_else(texts).unwrap_or_default()
}

async fn write_record(ctx: &StepCtx<'_>, url: String, properties: Value, label: String) -> Result<(), String> {
    ctx.api.call(Method::Put, &url, Some(json!({ "properties": properties }))).await.map_err(|e| e.to_string())?;
    if !ctx.recorded(&url)? {
        ctx.record(Change::Created { label, delete_url: url, purge_url: None })?;
    }
    Ok(())
}

/// Writes Perception's record of one app alone, once you pasted its token:
/// no Hydrate has to run for it. Ok(false) while the zone is not there: the
/// next run makes it and writes the record.
pub async fn write_owner_record(ctx: &StepCtx<'_>, target: &Target) -> Result<bool, String> {
    let zone = zone_name(&ctx.lab.options).unwrap_or_default();
    let (base, there) = zone_there(ctx, &zone).await?;
    if there.is_none() {
        return Ok(false);
    }
    let (kind, name, value) = owner_record(target, target.token(&ctx.lab.options));
    write_record(ctx, format!("{base}/{kind}/{name}?{DNS_API}"), record_properties(kind, &value), format!("DNS record {kind} {name}.{zone}")).await?;
    Ok(true)
}

impl RunTarget {
    fn urls(&self, ctx: &StepCtx<'_>) -> (String, String) {
        let (sub, id) = (&ctx.lab.subscription_id, &ctx.lab.lab_id);
        (self.0.app_base(sub, id), self.0.app_url(sub, id))
    }

    /// The records of this app that the zone does not have as they should be.
    async fn records_to_write(&self, ctx: &StepCtx<'_>, app: &Value) -> Result<Vec<(String, Value, String)>, String> {
        let zone = zone_name(&ctx.lab.options).unwrap_or_default();
        let (base, there) = zone_there(ctx, &zone).await?;
        if there.is_none() {
            return Err(format!("The DNS zone {zone} is not there. Choose Continue hydrating: the app makes it again."));
        }
        let mut to_write = Vec::new();
        let wanted = app_records(self.0, &text(app, "/properties/configuration/ingress/fqdn"), &text(app, "/properties/customDomainVerificationId"), self.0.token(&ctx.lab.options));
        for (kind, name, value) in wanted {
            let url = format!("{base}/{kind}/{name}?{DNS_API}");
            let now = ctx.api.get_opt(&url).await?.map(|record| record_value(&record)).unwrap_or_default();
            if !now.trim_end_matches('.').eq(value.trim_end_matches('.')) || !ctx.recorded(&url)? {
                to_write.push((url, record_properties(kind, &value), format!("DNS record {kind} {name}.{zone}")));
            }
        }
        Ok(to_write)
    }

    async fn put_app(&self, ctx: &StepCtx<'_>, environment: &Value, domains: &[Value]) -> Result<Value, String> {
        let (_, url) = self.urls(ctx);
        let server = format!("{}.azurecr.io", registry_name(&ctx.lab.lab_id, &ctx.lab.tenant_id));
        let body = self.0.app_body(&ctx.lab.lab_id, &text(environment, "/location"), &text(environment, "/id"), &id_of(&identity_base(ctx)), &server, domains);
        ctx.put_recorded(&url, &format!("Vulnerable web app {}", self.0.app_name(&ctx.lab.lab_id)), body).await?;
        wait_ready(ctx, &url, self.0.name, 15).await
    }
}

/// What to do when Azure does not accept a host name of the zone.
const NOT_ACCEPTED: &str = "The app keeps the records in the DNS zone itself, so check that your domain's NS records for it are still at your DNS provider. Then choose Continue hydrating.";
/// What to do when Azure cannot give it a certificate.
const NOT_ISSUED: &str = "Check that your domain's NS records for the DNS zone are still at your DNS provider. Then choose Continue hydrating: the app asks for a new certificate.";

#[async_trait]
impl Step for RunTarget {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: self.0.id, stage: "Security operations", title: self.0.step_title, why: self.0.why,
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: self.0.learn_url, portal_url: None,
            depends_on: &[DNS_STEP, NETWORK_STEP], est_monthly_usd: APP_USD,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let (_, url) = self.urls(ctx);
        let target = self.0;
        let Some(host) = target.host(&ctx.lab.options).filter(|_| target.chosen(&ctx.lab.options)) else {
            return not_chosen(ctx, &url, target.name);
        };
        let app = ctx.get_opt_registered(&url).await?;
        let gone = app.is_none();
        let Some(app) = app.filter(|app| target.current(app, &ctx.lab.lab_id)) else {
            let mut changes = vec![format!("Run {} in the isolated network at https://{host}: public, without a WAF, always on, about US${APP_USD} a month", target.name)];
            if gone {
                changes.extend(super::plan::cost_again(ctx, APP_USD)?);
            }
            return Ok(Inspection::Needed { changes });
        };
        if !container_apps::host_bound(&app, &host) {
            return Ok(Inspection::Needed { changes: vec![format!("Connect {host} to {} and get Azure's free certificate (usually 5 to 15 minutes)", target.name)] });
        }
        if !self.records_to_write(ctx, &app).await?.is_empty() {
            return Ok(Inspection::Needed { changes: vec![format!("Write the DNS records of {host} in the lab's own DNS zone")] });
        }
        // Connected in Azure is not the same as open: the page itself is looked at.
        let reach = if stopped(&app) { Reach::Here } else { reach::of(App::Target(target), &host, 10).await };
        if let Reach::Wrong(why) = &reach {
            return Ok(Inspection::Needed { changes: vec![format!("Start {} again: https://{host} {why}", target.name)] });
        }
        Ok(Inspection::Done {
            evidence: if reach == Reach::NotHere {
                reach::not_here(target.name, &host, &zone_name(&ctx.lab.options).unwrap_or_default())
            } else if stopped(&app) {
                format!("{} is stopped and costs nothing now. Start it again on the Web app attack and defense page.", target.name)
            } else if target.token(&ctx.lab.options).is_empty() {
                format!("In Azure, {host} is connected to {} with its free certificate. For a pen test by Perception, add {host} in Perception > Approved targets and paste its token on Web app attack and defense: the app writes the record.", target.name)
            } else {
                format!("In Azure, {host} is connected to {} with its free certificate, and Perception's record is in the lab's DNS zone. Before its first pen test, use the Verify button on {host} in Perception > Approved targets.", target.name)
            },
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let target = self.0;
        let host = target.host(&ctx.lab.options).ok_or(super::web_addresses::WAITS)?;
        let (base, url) = self.urls(ctx);
        let environment = ctx.api.get_opt(&environment_url(ctx)).await?.filter(|e| state(e) == "Succeeded").ok_or("The apps' isolated network is not ready. Choose Continue hydrating: the app builds it first.")?;

        let there = ctx.api.get_opt(&url).await?;
        let mut app = match there {
            Some(app) if target.current(&app, &ctx.lab.lab_id) && ctx.recorded(&url)? => app,
            there => {
                for image in target.images {
                    copy_image(ctx, image).await?;
                }
                // Writing it again keeps its host name.
                let domains: Vec<Value> = there.iter().flat_map(container_apps::custom_domains).filter(|d| text(d, "/name").eq_ignore_ascii_case(&host)).collect();
                ctx.note(format!("Starting {}…", target.name));
                self.put_app(ctx, &environment, &domains).await?
            }
        };
        let bound = container_apps::host_bound(&app, &host);
        if stopped(&app) && !bound {
            // The certificate and the check of the page need it running.
            set_running(ctx.api, &base, true).await?;
            app = wait_ready(ctx, &url, target.name, 5).await?;
        }
        let fqdn = text(&app, "/properties/configuration/ingress/fqdn");
        if fqdn.is_empty() {
            return Err(format!("{} has no public address yet. Choose Continue hydrating in a minute.", target.name));
        }
        for (record, properties, label) in self.records_to_write(ctx, &app).await? {
            write_record(ctx, record, properties, label).await?;
        }
        let zone = zone_name(&ctx.lab.options).unwrap_or_default();
        if bound {
            if stopped(&app) {
                return Ok(format!("The DNS records of {host} are up to date."));
            }
            if let Reach::Wrong(_) = reach::of(App::Target(target), &host, 30).await {
                ctx.note(format!("{} does not show its page. Starting it again…", target.name));
                set_running(ctx.api, &base, false).await?;
                set_running(ctx.api, &base, true).await?;
                wait_ready(ctx, &url, target.name, 5).await?;
            }
            return Ok(match wait_for_page(ctx, target, &host).await? {
                Reach::NotHere => reach::not_here(target.name, &host, &zone),
                _ => format!("https://{host} shows {}, and its DNS records are up to date.", target.name),
            });
        }
        wait_for_page(ctx, target, &fqdn).await?;
        ctx.note(format!("Checking that Azure sees the DNS records for {host}…"));
        container_apps::wait_accepted(ctx, &base, &host, NOT_ACCEPTED).await?;
        self.put_app(ctx, &environment, &[json!({ "name": host, "bindingType": "Disabled" })]).await?;
        let certificate = in_group(ctx, &format!("Microsoft.App/managedEnvironments/{}/managedCertificates/{}?{APP_API}", environment_name(&ctx.lab.lab_id), certificate_name(&ctx.lab.lab_id, &host)));
        ctx.note(container_apps::issuing_note(&host));
        if needs_put(ctx.api.get_opt(&certificate).await?.as_ref()) {
            let body = json!({ "location": text(&environment, "/location"), "tags": tags(&ctx.lab.lab_id), "properties": { "subjectName": host, "domainControlValidation": "CNAME" } });
            ctx.api.call(Method::Put, &certificate, Some(body)).await.map_err(|e| e.to_string())?;
        }
        let issued = container_apps::wait_certificate(ctx, &certificate, &host, NOT_ISSUED).await?;
        self.put_app(ctx, &environment, &[json!({ "name": host, "bindingType": "SniEnabled", "certificateId": text(&issued, "/id") })]).await?;
        let opens = wait_for_page(ctx, target, &host).await?;
        super::easm::find_targets(ctx, target.name).await;
        Ok(match opens {
            Reach::NotHere => reach::not_here(target.name, &host, &zone),
            _ => format!("https://{host} serves {} with Azure's free certificate.", target.name),
        })
    }

    fn verify_timeout(&self) -> Duration {
        Duration::from_secs(120)
    }
}

// ------------------------------------------------------------ stop and start

/// Starts or stops the app at `base`.
async fn set_running(api: &dyn Api, base: &str, run: bool) -> Result<(), ApiError> {
    let action = if run { "start" } else { "stop" };
    api.start(Method::Post, &format!("{base}/{action}?{TARGET_API}"), None).await.map(|_| ())
}

/// The app you stop or start by its host name, on the Web app page or with
/// the command line. A stopped app answers nobody and costs nothing; the
/// network it is in still does.
pub async fn stop_or_start(api: &dyn Api, lab: &super::LabContext, host: &str, run: bool) -> Result<String, String> {
    // Also one you turned off in Lab options: until Dehydrate or Save cost
    // removes it, it still runs.
    let Some((target, host)) = Target::all().into_iter().filter_map(|t| Some((t, t.host(&lab.options)?))).find(|(_, h)| h.eq_ignore_ascii_case(host)) else {
        return Err("Only DVWA and WebGoat can be stopped and started here: enter the host name of one the lab has.".into());
    };
    let base = target.app_base(&lab.subscription_id, &lab.lab_id);
    let there = api.get_opt(&target.app_url(&lab.subscription_id, &lab.lab_id)).await?;
    if !there.is_some_and(|app| naming::lab_of(&app) == lab.lab_id) {
        return Err(format!("{} is not built yet. Choose Continue hydrating first.", target.name));
    }
    set_running(api, &base, run).await?;
    Ok(if run {
        format!("{} is starting: https://{host} answers in a minute or two.", target.name)
    } else {
        format!("{} is stopping: https://{host} then answers nobody, and the app costs nothing until you start it.", target.name)
    })
}

/// Lets the apps open connections to the one address of your pen test tool
/// (`callback`), or to none when it is empty: the network's rules are
/// written at once when the network is there, else when Hydrate builds it.
pub async fn let_tool_in(ctx: &StepCtx<'_>) -> Result<String, String> {
    let callback = ctx.lab.options.targets_callback.trim();
    let url = format!("{}?{NET_API}", security_group_base(ctx));
    let there = super::get_opt_registered(ctx.api, &url).await?.filter(|group| naming::lab_of(group) == ctx.lab.lab_id);
    let Some(group) = there else {
        return Ok(if callback.is_empty() { "Saved: DVWA and WebGoat may connect to nobody.".into() } else { format!("Saved: Hydrate lets DVWA and WebGoat connect to {callback} when it builds their network.") });
    };
    let region = location(&group);
    let wanted = rules(&region, callback);
    if !rules_hold(&group, &wanted) {
        ctx.api.call(Method::Put, &url, Some(json!({ "location": region, "tags": tags(&ctx.lab.lab_id), "properties": { "securityRules": wanted } }))).await.map_err(|e| e.to_string())?;
    }
    Ok(if callback.is_empty() { "DVWA and WebGoat may connect to nobody now.".into() } else { format!("DVWA and WebGoat may now connect to {callback}, and to nobody else.") })
}

/// One of the apps as it is in Azure now.
pub struct Built {
    pub id: &'static str,
    pub host: String,
    pub stopped: bool,
}

/// The apps that are in Azure for this lab, also those turned off in Lab
/// options since. One that cannot be read is left out.
pub async fn built(api: &dyn Api, lab: &super::LabContext) -> Vec<Built> {
    let mut found = Vec::new();
    for target in Target::all() {
        let Some(host) = target.host(&lab.options) else { continue };
        if let Ok(Some(app)) = super::get_opt_registered(api, &target.app_url(&lab.subscription_id, &lab.lab_id)).await {
            if naming::lab_of(&app) == lab.lab_id && !deleting(&app) {
                found.push(Built { id: target.id, host, stopped: stopped(&app) });
            }
        }
    }
    found
}

/// Whether every chosen app is in Azure with its host name and certificate,
/// so that Defender EASM can find it. A stopped one was up before.
pub async fn all_up(api: &dyn Api, lab: &super::LabContext) -> bool {
    for (target, host) in hosts(&lab.options) {
        let app = super::get_opt_registered(api, &target.app_url(&lab.subscription_id, &lab.lab_id)).await;
        if !matches!(app, Ok(Some(app)) if naming::lab_of(&app) == lab.lab_id && !deleting(&app) && container_apps::host_bound(&app, &host)) {
            return false;
        }
    }
    chosen(&lab.options)
}

/// The records of the apps in the lab's own DNS zone that point at this
/// lab's apps, with their steps: for a Dehydrate on a computer that did not
/// write them.
pub async fn records_there(api: &dyn Api, lab: &super::LabContext, home: &Home) -> Result<Vec<(&'static str, String, String)>, String> {
    let Some(zone) = zone_name(&lab.options) else { return Ok(Vec::new()) };
    let base = home.zone_base(&zone);
    let mut found = Vec::new();
    for target in Target::all() {
        let url = |kind: &str, name: &str| format!("{base}/{kind}/{name}?{DNS_API}");
        let cname = super::get_opt_registered(api, &url("CNAME", target.id)).await?.map(|record| record_value(&record)).unwrap_or_default();
        if !cname.to_ascii_lowercase().starts_with(&format!("{}.", target.app_name(&lab.lab_id))) {
            continue;
        }
        for (kind, name) in [("CNAME", target.id.to_owned()), ("TXT", format!("asuid.{}", target.id)), ("TXT", format!("_msft-verify.{}", target.id))] {
            if super::get_opt_registered(api, &url(kind, &name)).await?.is_some() {
                found.push((target.id, url(kind, &name), format!("DNS record {kind} {name}.{zone}")));
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_apps_own_page_counts() {
        assert!(WEBGOAT.is_page(true, "<h1><span>Web</span>Goat</h1>"));
        assert!(!WEBGOAT.is_page(true, "<h1>Azure Container App - Unavailable</h1>"));
        assert!(!DVWA.is_page(false, "First name: admin"));
        assert!([&DVWA, &WEBGOAT].iter().all(|t| t.page.starts_with('/')));
    }

    /// With two of the four NS records added, the other two are still to
    /// add. A server that is not the lab's belongs to someone else's zone.
    #[test]
    fn some_of_the_name_servers_added_is_no_other_zone() {
        let row = |value: &str, seen: &[&str]| DnsRecord { kind: "NS", name: "lab".into(), fqdn: "lab.contoso.com".into(), value: value.into(), required: true, status: RecordStatus::Wrong, seen: seen.iter().map(|s| s.to_string()).collect(), note: String::new() };
        let mut rows = [row("ns1", &["ns2"]), row("ns2", &["ns2"])];
        rows[1].status = RecordStatus::Found;
        settle_partial(&mut rows);
        assert_eq!((rows[0].status, rows[0].seen.len()), (RecordStatus::Missing, 0));
        assert!(rows[0].note.starts_with("Not found yet"), "{}", rows[0].note);
        let mut other = [row("ns1", &["ns2", "ns.example.net"]), row("ns2", &["ns2", "ns.example.net"])];
        settle_partial(&mut other);
        assert!(other.iter().all(|r| r.status == RecordStatus::Wrong));
    }

    fn options() -> LabOptions {
        LabOptions { juice_shop: true, juice_domain: "contoso.com".into(), juice_host: "juice".into(), dvwa: true, webgoat: true, ..crate::initial_options() }
    }

    #[test]
    fn the_apps_get_host_names_under_one_name_of_the_domain() {
        let mut o = options();
        assert_eq!(zone_name(&o).as_deref(), Some("lab.contoso.com"));
        let names = |o: &LabOptions| hosts(o).into_iter().map(|(_, h)| h).collect::<Vec<_>>();
        assert_eq!(names(&o), ["dvwa.lab.contoso.com", "webgoat.lab.contoso.com"]);
        o.targets_label = "range".into();
        o.dvwa = false;
        assert_eq!(names(&o), ["webgoat.range.contoso.com"]);
        assert!(!chosen(&crate::initial_options()), "off unless asked for");
    }

    #[test]
    fn the_options_need_juice_shops_domain_and_a_free_name() {
        assert!(check_options(&options()).is_ok());
        assert!(check_options(&crate::initial_options()).is_ok());
        let refused = |change: fn(&mut LabOptions)| {
            let mut o = options();
            change(&mut o);
            check_options(&o).is_err()
        };
        assert!(refused(|o| o.juice_shop = false));
        assert!(!refused(|o| (o.juice_domain, o.juice_host) = (String::new(), String::new())), "Hydrate asks for the domain");
        assert!(refused(|o| o.targets_label = "juice".into()));
        assert!(refused(|o| (o.juice_waf, o.juice_waf_host, o.targets_label) = (true, "shield".into(), "shield".into())));
        assert!(refused(|o| o.targets_label = "a.b".into()));
        assert!(refused(|o| o.targets_label = "x".repeat(63)));
        assert!(refused(|o| o.dvwa_token = "two words".into()));
        for address in ["10.0.0.4", "192.168.1.9", "127.0.0.1", "169.254.169.254", "100.64.0.1", "168.63.129.16", "224.0.0.1", "0.0.0.0", "2001:db8::1", "tool.contoso.com", "8.8.8.0/24"] {
            let o = LabOptions { targets_callback: address.into(), ..options() };
            assert!(check_options(&o).is_err(), "{address}");
        }
        assert!(check_options(&LabOptions { targets_callback: "20.1.2.3".into(), ..options() }).is_ok());
    }

    #[test]
    fn the_network_lets_nothing_out_but_what_azure_needs() {
        let closed = rules("eastus2", "");
        let last = closed.last().unwrap();
        assert_eq!((text(last, "/properties/access").as_str(), text(last, "/properties/destinationAddressPrefix").as_str()), ("Deny", "*"));
        let top = last.pointer("/properties/priority").unwrap().as_u64().unwrap();
        for rule in &closed[..closed.len() - 1] {
            assert_eq!(text(rule, "/properties/access"), "Allow");
            assert!(rule.pointer("/properties/priority").unwrap().as_u64().unwrap() < top);
            assert!(!["*", "Internet"].contains(&text(rule, "/properties/destinationAddressPrefix").as_str()), "{rule}");
        }
        assert!(closed.iter().any(|r| text(r, "/properties/destinationAddressPrefix") == "Storage.eastus2"));
        assert_eq!(storage_tag("germanywestcentral"), "Storage.germanywc");
        let open = rules("eastus2", "20.1.2.3");
        assert_eq!(open.len(), closed.len() + 1);
        let group = |rules: &[Value]| json!({ "properties": { "securityRules": rules } });
        assert!(rules_hold(&group(&closed), &closed) && rules_hold(&group(&open), &open));
        assert!(!rules_hold(&group(&open), &closed), "an address you took away is closed again");
        assert!(!rules_hold(&group(&closed), &open));
        assert!(!rules_hold(&group(&closed[..3]), &closed), "a rule someone deleted comes back");
        let mut more = closed.clone();
        more.push(json!({ "name": "AddedByPolicy", "properties": { "priority": 4096, "direction": "Inbound", "access": "Deny" } }));
        assert!(rules_hold(&group(&more), &closed), "a rule your organization's policy adds is not fought over");
    }

    #[test]
    fn the_apps_run_pinned_images_without_an_identity_in_reach_and_without_secrets() {
        for target in Target::all() {
            let body = target.app_body("261226-0930", "eastus2", "/env", "/identity", "acr.azurecr.io", &[]);
            assert_eq!(body["properties"]["configuration"]["identitySettings"], json!([{ "identity": "/identity", "lifecycle": "None" }]));
            assert!(body["properties"]["configuration"].get("secrets").is_none());
            assert_eq!(body["properties"]["configuration"]["ingress"]["allowInsecure"], false);
            assert_eq!(body["properties"]["template"]["scale"], json!({ "minReplicas": 1, "maxReplicas": 1 }));
            let containers = body["properties"]["template"]["containers"].as_array().unwrap();
            for container in containers {
                let image = text(container, "/image");
                assert!(image.starts_with("acr.azurecr.io/") && image.contains("@sha256:"), "{image}");
            }
            let total: f64 = containers.iter().map(|c| c.pointer("/resources/cpu").unwrap().as_f64().unwrap()).sum();
            assert_eq!(total, 0.5, "the price in Lab options is for half a vCPU");
            assert_eq!(containers.len(), target.images.len());
        }
        let dvwa = DVWA.app_body("261226-0930", "eastus2", "/env", "/identity", "acr.azurecr.io", &[]);
        assert_eq!(dvwa["properties"]["template"]["containers"][1]["args"], json!(["--bind-address=127.0.0.1"]));
    }

    #[test]
    fn the_token_record_is_written_only_once_there_is_a_token() {
        let names = |token| app_records(&DVWA, "app.azure", "id", token).into_iter().map(|(kind, name, _)| format!("{kind} {name}")).collect::<Vec<_>>();
        assert_eq!(names(""), ["CNAME dvwa", "TXT asuid.dvwa"]);
        assert_eq!(names("token"), ["CNAME dvwa", "TXT asuid.dvwa", "TXT _msft-verify.dvwa"]);
        for (kind, value) in [("CNAME", "app.azure"), ("TXT", "token")] {
            assert_eq!(record_value(&json!({ "properties": record_properties(kind, value) })), value);
        }
    }

    #[test]
    fn the_zone_is_told_from_the_home_it_is_kept_with() {
        let zone = Change::Created { label: zone_label("lab.contoso.com"), delete_url: "u".into(), purge_url: None };
        assert!(is_zone(&zone));
        assert!(!is_zone(&Change::Created { label: Home::open_to("261226-0930", "s")[0].label(), delete_url: "u".into(), purge_url: None }));
        assert!(ns_remove_hint("NS records for lab.contoso.com").contains("NS records for lab.contoso.com now"));
    }
}
