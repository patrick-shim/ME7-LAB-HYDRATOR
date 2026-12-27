//! Lab option: a second OWASP Juice Shop behind Azure Front Door and a web
//! application firewall (WAF) policy, for the part of Perception's "Protect
//! web app" playbook that changes WAF rules.
//!
//! - The second Juice Shop runs in the Juice Shop home next to the first, as
//!   its own app, so a test of one leaves the other as it was. Dehydrate and
//!   Save cost remove it.
//! - Front Door and its WAF policy live in their own resource group (see
//!   [`FrontDoor`]), outside the lab. Front Door bills a base fee every
//!   month, so Dehydrate removes them unless you choose to keep them. The
//!   endpoint's address comes back the same (the name is reused within the
//!   tenant), so your CNAME keeps working; a new Front Door asks for a new
//!   `_dnsauth` value.
//! - The WAF policy starts in Detection mode with no custom rules, so the pen
//!   test finds what Juice Shop lets through, and Perception's Web App Risk
//!   Reduction Agent has something to fix. Its agent identity and its agent
//!   user get Network Contributor on that one policy: Perception signs in to
//!   Azure as the agent user. Reset WAF puts the policy back as it was.
//! - As for Juice Shop, the app never asks for a DNS login: it shows the
//!   records to add and reads them back from public DNS.

use super::arm::{finish_or_again, gone_within, needs_put, not_chosen, put_ready, register_provider, state, text, wait_ready, GROUP_API, ROLE_API};
use super::dns::{self, DnsRecord, RecordStatus};
use super::juice::{self, Home};
use super::probe::Dns;
use super::journal::{Change, Journal, StepState};
use super::naming::{self, Names};
use super::perception::{Agent, Holder};
use super::{Inspection, LabContext, LabOptions, Reversibility, Step, StepCtx, StepInfo, StepMode};
use crate::api::{Method, ARM};
use async_trait::async_trait;
use serde_json::{json, Value};

pub const STEP: &str = "juice-waf";
pub const DNS_STEP: &str = "juice-waf-dns";
pub const DOMAIN_STEP: &str = "juice-waf-domain";
/// The lab's record notes Front Door, its WAF policy and the agent's access
/// (its identity's grant and its agent user's) under this id. Dehydrate
/// offers Remove or Keep, and removes them unless you choose Keep: Front
/// Door bills every month.
pub const HOME_STEP: &str = "juice-waf-home";

const ORIGIN_GROUP: &str = "juice-shop";
const ORIGIN: &str = "juice-shop";
const ROUTE: &str = "juice-shop";
const CDN_API: &str = "api-version=2024-02-01";
const WAF_API: &str = "api-version=2024-02-01";

/// Front Door's base fee a month (US list prices, December 2026); requests
/// and traffic of a lab add cents.
pub const STANDARD_USD: u32 = 35;
pub const PREMIUM_USD: u32 = 330;
/// Front Door Standard and the second Juice Shop, as the plan shows it.
pub const MONTHLY_USD: u32 = STANDARD_USD + juice::MONTHLY_USD;

/// Network Contributor: lets the agent write the WAF policy (and nothing
/// else, as it is given on the policy alone). The agent's identity and its
/// agent user each get it.
pub const NETWORK_CONTRIBUTOR: &str = "4d97b98b-1d4f-4787-a291-c67834d212e7";
pub const RISK_AGENT: &str = "Web App Risk Reduction Agent";

/// Set by Reset WAF: the next run of the step puts the policy back.
pub const RESET_KEY: &str = "juiceWafReset";
/// The tier Front Door was built as, for the price shown once it is done.
pub const TIER_KEY: &str = "juiceWafTier";
pub const ENDPOINT_KEY: &str = "juiceWafEndpoint";

pub const FRONT_DOOR_DOC: &str = "https://learn.microsoft.com/en-us/azure/frontdoor/standard-premium/how-to-add-custom-domain";
pub const WAF_DOC: &str = "https://learn.microsoft.com/en-us/azure/web-application-firewall/afds/afds-overview";

// ------------------------------------------------------------ options

/// Whether Lab options chose Front Door Premium (else Standard).
pub fn premium(options: &LabOptions) -> bool {
    options.juice_waf_tier.trim().eq_ignore_ascii_case("premium")
}

pub fn tier_name(premium: bool) -> &'static str {
    if premium { "Premium" } else { "Standard" }
}

fn sku(premium: bool) -> &'static str {
    if premium { "Premium_AzureFrontDoor" } else { "Standard_AzureFrontDoor" }
}

/// Front Door's base fee a month for a tier name as kept in the record.
pub fn front_door_usd(tier: &str) -> u32 {
    if tier.eq_ignore_ascii_case("premium") { PREMIUM_USD } else { STANDARD_USD }
}

/// What the option costs a month: Front Door and the second Juice Shop.
pub fn monthly_usd(options: &LabOptions) -> u32 {
    front_door_usd(tier_name(premium(options))) + juice::MONTHLY_USD
}

/// The host name label, such as juice-waf: the one entered, or Juice Shop's
/// own with -waf.
pub fn label(options: &LabOptions) -> String {
    let own = options.juice_waf_host.trim().to_ascii_lowercase();
    if !own.is_empty() {
        return own;
    }
    match options.juice_host.trim().to_ascii_lowercase() {
        juice if juice.is_empty() => "juice-waf".into(),
        juice => format!("{juice}-waf"),
    }
}

/// The full host name Perception tests, such as juice-waf.contoso.com.
pub fn host_name(options: &LabOptions) -> Option<String> {
    let domain = options.juice_domain.trim().trim_end_matches('.');
    (!domain.is_empty()).then(|| format!("{}.{domain}", label(options)).to_ascii_lowercase())
}

/// The rules for the WAF fields; the window applies the same ones.
pub fn check_options(options: &LabOptions) -> Result<(), String> {
    let host = options.juice_waf_host.trim();
    if !host.is_empty() && !dns::valid_label(host) {
        return Err("Enter one host name label for Juice Shop behind WAF, such as juice-waf: lowercase letters, digits and hyphens, no dots.".into());
    }
    if !["", "standard", "premium"].contains(&options.juice_waf_tier.trim().to_ascii_lowercase().as_str()) {
        return Err("Front Door's tier must be standard or premium.".into());
    }
    let token = options.juice_waf_token.trim();
    if token.len() > 255 || !token.chars().all(|c| c.is_ascii_graphic() && c != '"') {
        return Err("Paste Perception's token as it is shown: at most 255 characters, no spaces or quotes.".into());
    }
    if options.juice_waf {
        if !options.juice_shop {
            return Err("Juice Shop behind Azure WAF needs Juice Shop: turn Juice Shop on too, or turn Juice Shop behind Azure WAF off.".into());
        }
        if options.juice_domain.trim().is_empty() {
            return Err("Juice Shop behind Azure WAF needs your domain: enter the domain and host name for Juice Shop.".into());
        }
        if label(options) == options.juice_host.trim().to_ascii_lowercase() {
            return Err("Choose a host name for Juice Shop behind WAF other than Juice Shop's own, such as juice-waf.".into());
        }
    }
    Ok(())
}

fn chosen(ctx: &StepCtx<'_>) -> bool {
    ctx.lab.options.juice_waf && ctx.lab.options.juice_shop
}

// ------------------------------------------------------------ addresses

/// Front Door in front of the second Juice Shop: its resource group, its
/// profile and its WAF policy. Its names are fixed, so your host name keeps
/// working when Dehydrate keeps it. One made before 1.0.62 keeps the names it
/// was made with, also for the labs of today (as [`Home`] does).
#[derive(Clone, Debug, PartialEq)]
pub struct FrontDoor {
    names: Names,
    subscription_id: String,
}

impl FrontDoor {
    /// The Front Doors a subscription can have, of the names of today first.
    pub fn all(subscription_id: &str) -> Vec<FrontDoor> {
        [Names::Today, Names::Earlier].map(|names| FrontDoor { names, subscription_id: subscription_id.to_owned() }).into()
    }

    /// The Front Doors lab `lab_id` may use in a subscription, the preferred
    /// one first.
    pub fn open_to(lab_id: &str, subscription_id: &str) -> Vec<FrontDoor> {
        let mut doors = FrontDoor::all(subscription_id);
        doors.retain(|door| super::is_me7(lab_id) || door.names == Names::Earlier);
        doors
    }

    /// The Front Door a lab uses: the first one there is, or else the one
    /// its Hydrate makes.
    pub async fn of(api: &dyn super::Api, lab: &LabContext) -> Result<FrontDoor, String> {
        let mut doors = FrontDoor::open_to(&lab.lab_id, &lab.subscription_id);
        let there = juice::first_group(api, doors.iter().map(FrontDoor::group_url)).await?;
        Ok(doors.swap_remove(there))
    }

    /// The Front Door on a lab's record, or else the one its Hydrate makes.
    pub fn on_record(journal: &Journal, lab_id: &str) -> Result<FrontDoor, String> {
        let entries = journal.open_entries(lab_id)?;
        let mut all = FrontDoor::open_to(lab_id, "");
        let recorded = all.iter().position(|front_door| {
            let group = format!("/resourcegroups/{}?", front_door.group());
            entries.iter().any(|e| matches!(&e.change, Change::Created { delete_url, .. } if delete_url.to_ascii_lowercase().contains(&group)))
        });
        Ok(all.swap_remove(recorded.unwrap_or(0)))
    }

    pub fn group(&self) -> String {
        self.names.name("rg-me7lab-juice-waf")
    }

    pub fn profile(&self) -> String {
        self.names.name("afd-me7lab-juice-waf")
    }

    fn endpoint(&self) -> String {
        self.names.name("me7lab-juice-waf")
    }

    /// Front Door WAF policy names allow letters and digits only.
    pub fn policy(&self) -> String {
        self.names.name("me7labjuicewaf")
    }

    fn base(&self) -> String {
        format!("{ARM}/subscriptions/{}/resourceGroups/{}", self.subscription_id, self.group())
    }

    /// Its resource group, as the lab's record names it.
    pub fn group_url(&self) -> String {
        format!("{}?{GROUP_API}", self.base())
    }

    pub fn policy_url(&self) -> String {
        format!("{}/providers/Microsoft.Network/FrontDoorWebApplicationFirewallPolicies/{}?{WAF_API}", self.base(), self.policy())
    }

    fn cdn(&self, path: &str) -> String {
        format!("{}/providers/Microsoft.Cdn/profiles/{}{path}?{CDN_API}", self.base(), self.profile())
    }

    /// Its profile: what bills.
    pub fn profile_url(&self) -> String {
        self.cdn("")
    }

    fn endpoint_url(&self) -> String {
        self.cdn(&format!("/afdEndpoints/{}", self.endpoint()))
    }

    fn origin_group_url(&self) -> String {
        self.cdn(&format!("/originGroups/{ORIGIN_GROUP}"))
    }

    fn origin_url(&self) -> String {
        self.cdn(&format!("/originGroups/{ORIGIN_GROUP}/origins/{ORIGIN}"))
    }

    fn domain_url(&self, host: &str) -> String {
        self.cdn(&format!("/customDomains/{}", domain_name(host)))
    }

    fn route_url(&self) -> String {
        self.cdn(&format!("/afdEndpoints/{}/routes/{ROUTE}", self.endpoint()))
    }

    fn security_url(&self) -> String {
        self.cdn(&format!("/securityPolicies/{}", self.names.name("me7lab-juice-waf")))
    }

    pub fn label(&self) -> String {
        format!("Azure Front Door {} and WAF policy {} (resource group {})", self.profile(), self.policy(), self.group())
    }

    fn tags(&self) -> Value {
        juice::home_tags(self.names, "juice-waf")
    }

    /// The WAF policy as it starts, and as Reset WAF puts it back: switched on,
    /// Detection mode (it logs, blocks nothing), no custom rules. Premium also
    /// has Microsoft's default rule set and bot protection, in the same mode.
    pub fn policy_body(&self, premium: bool) -> Value {
        json!({
            "location": "Global",
            "tags": self.tags(),
            "sku": { "name": sku(premium) },
            "properties": {
                "policySettings": { "enabledState": "Enabled", "mode": "Detection" },
                "customRules": { "rules": [] },
                "managedRules": { "managedRuleSets": managed_rule_sets(premium) }
            }
        })
    }

    pub fn profile_body(&self, premium: bool) -> Value {
        json!({ "location": "Global", "tags": self.tags(), "sku": { "name": sku(premium) }, "properties": { "originResponseTimeoutSeconds": 60 } })
    }

    /// The same name in the same tenant gets the same address again, so a
    /// Front Door made after Dehydrate keeps your CNAME working.
    pub fn endpoint_body(&self) -> Value {
        json!({ "location": "Global", "tags": self.tags(), "properties": { "enabledState": "Enabled", "autoGeneratedDomainNameLabelScope": "TenantReuse" } })
    }
}

/// The access of one of the agent's principals (its identity or its agent
/// user): on the WAF policy alone, under a name of its own.
fn grant_url(ctx: &StepCtx<'_>, door: &FrontDoor, principal: &str) -> String {
    format!(
        "{ARM}{}/providers/Microsoft.Authorization/roleAssignments/{}?{ROLE_API}",
        arm_id(&door.policy_url()),
        super::steps::role_assignment_name(&ctx.lab.lab_id, principal, NETWORK_CONTRIBUTOR)
    )
}

/// The ARM id of the resource at `url` (no host, no api-version).
pub fn arm_id(url: &str) -> String {
    url.strip_prefix(ARM).unwrap_or(url).split('?').next().unwrap_or_default().to_owned()
}

/// The custom domain's name in Front Door for a host name (letters, digits and hyphens).
pub fn domain_name(host: &str) -> String {
    let mut name = host.replace('.', "-");
    name.truncate(60);
    name.trim_end_matches('-').to_owned()
}

// ------------------------------------------------------------ bodies

fn managed_rule_sets(premium: bool) -> Value {
    if premium {
        json!([
            { "ruleSetType": "Microsoft_DefaultRuleSet", "ruleSetVersion": "2.1", "ruleSetAction": "Block" },
            { "ruleSetType": "Microsoft_BotManagerRuleSet", "ruleSetVersion": "1.0" }
        ])
    } else {
        json!([])
    }
}

/// One origin: no health probes (Front Door's advice for a single origin).
pub fn origin_group_body() -> Value {
    json!({ "properties": {
        "loadBalancingSettings": { "sampleSize": 4, "successfulSamplesRequired": 3, "additionalLatencyInMilliseconds": 50 },
        "sessionAffinityState": "Disabled"
    } })
}

/// The second Juice Shop at its Azure address (Container Apps tells apps
/// apart by host name, so Front Door sends that one).
pub fn origin_body(fqdn: &str) -> Value {
    json!({ "properties": {
        "hostName": fqdn, "originHostHeader": fqdn, "httpPort": 80, "httpsPort": 443,
        "priority": 1, "weight": 1000, "enabledState": "Enabled", "enforceCertificateNameCheck": true
    } })
}

/// Your host name, with Front Door's free managed certificate.
pub fn domain_body(host: &str) -> Value {
    json!({ "properties": { "hostName": host, "tlsSettings": { "certificateType": "ManagedCertificate", "minimumTlsVersion": "TLS12" } } })
}

pub fn route_body(origin_group: &str, domains: &[String]) -> Value {
    json!({ "properties": {
        "customDomains": domains.iter().map(|id| json!({ "id": id })).collect::<Vec<_>>(),
        "originGroup": { "id": origin_group },
        "supportedProtocols": ["Http", "Https"],
        "patternsToMatch": ["/*"],
        "forwardingProtocol": "HttpsOnly",
        "linkToDefaultDomain": "Enabled",
        "httpsRedirect": "Enabled",
        "enabledState": "Enabled"
    } })
}

/// The WAF policy in front of the endpoint's own address and your host name.
pub fn security_body(policy: &str, domains: &[String]) -> Value {
    json!({ "properties": { "parameters": {
        "type": "WebApplicationFirewall",
        "wafPolicy": { "id": policy },
        "associations": [{ "domains": domains.iter().map(|id| json!({ "id": id })).collect::<Vec<_>>(), "patternsToMatch": ["/*"] }]
    } } })
}

/// Whether a Front Door resource lists every id in `ids` (ARM ids differ
/// only in case).
fn lists_all(resource: &Value, pointer: &str, ids: &[String]) -> bool {
    let listed: Vec<String> = resource.pointer(pointer).and_then(Value::as_array).into_iter().flatten().map(|d| text(d, "/id").to_ascii_lowercase()).collect();
    ids.iter().all(|id| listed.contains(&id.to_ascii_lowercase()))
}

/// Whether the policy still is as the lab made it: it blocks nothing, and
/// nobody added a rule.
pub fn as_made(policy: &Value) -> bool {
    policy.pointer("/properties/customRules/rules").and_then(Value::as_array).is_none_or(Vec::is_empty) && ["", "Detection"].contains(&text(policy, "/properties/policySettings/mode").as_str())
}

/// What the WAF policy does now, in plain words.
pub fn policy_summary(policy: &Value) -> String {
    let mode = match text(policy, "/properties/policySettings/mode").as_str() {
        "" => "Detection".to_owned(),
        m => m.to_owned(),
    };
    let rules = policy.pointer("/properties/customRules/rules").and_then(Value::as_array).map_or(0, Vec::len);
    let managed = policy.pointer("/properties/managedRules/managedRuleSets").and_then(Value::as_array).map_or(0, Vec::len);
    // Whole sentences, so each one translates as it is.
    let off = text(policy, "/properties/policySettings/enabledState") == "Disabled";
    match (off, managed > 0) {
        (false, false) => format!("Mode: {mode}, custom rules: {rules}"),
        (false, true) => format!("Mode: {mode}, custom rules: {rules}, managed rule sets: {managed}"),
        (true, false) => format!("Switched off. Mode: {mode}, custom rules: {rules}"),
        (true, true) => format!("Switched off. Mode: {mode}, custom rules: {rules}, managed rule sets: {managed}"),
    }
}

/// Whether the policy is as the lab built it (or Reset WAF put it back).
pub fn at_start(policy: &Value) -> bool {
    let start = managed_rule_sets(text(policy, "/sku/name") == sku(true));
    text(policy, "/properties/policySettings/mode") == "Detection"
        && text(policy, "/properties/policySettings/enabledState") != "Disabled"
        && policy.pointer("/properties/customRules/rules").and_then(Value::as_array).is_none_or(Vec::is_empty)
        && policy.pointer("/properties/managedRules/managedRuleSets").and_then(Value::as_array).map_or(0, Vec::len)
            == start.as_array().map_or(0, Vec::len)
}

// ------------------------------------------------------------ DNS records

/// Front Door's validation state of a custom domain (Pending, Approved,
/// TimedOut, Rejected, ...).
pub fn validation(domain: &Value) -> String {
    text(domain, "/properties/domainValidationState")
}

/// A validation that will not succeed as it is: Front Door needs a new
/// `_dnsauth` value.
pub fn needs_new_token(state: &str) -> bool {
    matches!(state, "TimedOut" | "Rejected" | "InternalError")
}

/// The records, before anything is looked up. Once Front Door approved the
/// host name, the `_dnsauth` record is no longer needed.
pub fn expected_records(options: &LabOptions, endpoint_host: &str, token: &str, approved: bool) -> Vec<DnsRecord> {
    let Some(host) = host_name(options) else { return Vec::new() };
    let label = label(options);
    let perception = options.juice_waf_token.trim();
    let row = |kind, name: String, fqdn: String, value: &str, required| DnsRecord {
        kind, name, fqdn, value: value.to_owned(), required, status: RecordStatus::Waiting, seen: Vec::new(), note: String::new(),
    };
    let mut rows = vec![
        row("CNAME", label.clone(), host.clone(), endpoint_host, true),
        row("TXT", format!("_dnsauth.{label}"), format!("_dnsauth.{host}"), token, !approved),
        row("TXT", format!("_msft-verify.{label}"), format!("_msft-verify.{host}"), perception, !perception.is_empty()),
    ];
    for r in &mut rows {
        r.note = note(r);
    }
    rows
}

/// What to do about one record: Juice Shop's words, except while Front Door
/// is not there yet.
pub fn note(record: &DnsRecord) -> String {
    if record.status == RecordStatus::Waiting && record.kind == "CNAME" {
        return "Shown once Front Door is ready.".into();
    }
    if record.status == RecordStatus::Wrong && record.kind == "CNAME" {
        return format!(
            "Points at {} now, not at Front Door. At your DNS provider, edit this CNAME and replace its value with the one shown (keep it DNS only).",
            record.seen.join(", ")
        );
    }
    dns::note(record)
}

/// Front Door's endpoint address and the host name's validation value and state.
async fn front_door(ctx: &StepCtx<'_>, host: &str) -> Result<(String, String, String), String> {
    let door = FrontDoor::of(ctx.api, ctx.lab).await?;
    let endpoint = ctx.get_opt_registered(&door.endpoint_url()).await?.map(|e| text(&e, "/properties/hostName")).unwrap_or_default();
    let domain = ctx.get_opt_registered(&door.domain_url(host)).await?;
    let token = domain.as_ref().map(|d| text(d, "/properties/validationProperties/validationToken")).unwrap_or_default();
    let state = domain.as_ref().map(validation).unwrap_or_default();
    Ok((endpoint, token, state))
}

/// The records and their state now; empty when the option is off.
pub async fn current_records(ctx: &StepCtx<'_>) -> Result<Vec<DnsRecord>, String> {
    let Some(host) = host_name(&ctx.lab.options).filter(|_| chosen(ctx)) else { return Ok(Vec::new()) };
    let (endpoint, token, state) = front_door(ctx, &host).await?;
    let mut records = expected_records(&ctx.lab.options, &endpoint, &token, state == "Approved");
    if !endpoint.is_empty() {
        let domain = ctx.lab.options.juice_domain.trim().trim_end_matches('.').to_ascii_lowercase();
        let (_, caa) = futures_util::future::join(dns::look_up(&mut records), dns::caa_check(&host, &domain)).await;
        for r in &mut records {
            r.note = note(r);
        }
        records.extend(caa);
    }
    Ok(records)
}

// ------------------------------------------------------------ the agent's access

/// What the tenant has of Perception's Web App Risk Reduction Agent.
enum RiskAgent {
    /// One identity carries its name: the agent identity and, once it has
    /// one, its agent user.
    Found(Agent),
    /// More than one identity carries its name (enabled or not): the app
    /// finds the agent by name, so it cannot tell which one is Perception's.
    Unclear,
    /// Not set up, or switched off.
    Absent,
}

/// Looks for the agent as the step that gives Perception's agents their
/// other access does: an agent whose name two identities carry gets nothing
/// until one of them is renamed, so that a colleague's look-alike never gets
/// to write the WAF policy.
async fn risk_agent(ctx: &StepCtx<'_>) -> Result<RiskAgent, String> {
    let agents = super::perception::agents(ctx.api).await?;
    if super::perception::ambiguous(&agents).contains(&RISK_AGENT) {
        return Ok(RiskAgent::Unclear);
    }
    Ok(agents.into_iter().find(|a| a.agent == RISK_AGENT && a.identity.enabled).map_or(RiskAgent::Absent, RiskAgent::Found))
}

/// Whether one of the agent's principals can change the policy: the lab's
/// grant to it is there, or one like it (another lab made it, under its own
/// name).
async fn agent_can_change(ctx: &StepCtx<'_>, door: &FrontDoor, principal: &str) -> Result<bool, String> {
    if ctx.api.get_opt(&grant_url(ctx, door, principal)).await.map_err(|e| e.to_string())?.is_some() {
        return Ok(true);
    }
    let list = format!("{ARM}{}/providers/Microsoft.Authorization/roleAssignments?{ROLE_API}&$filter=principalId%20eq%20'{principal}'", arm_id(&door.policy_url()));
    let listed = ctx.api.list(&list).await.map_err(|e| e.to_string())?;
    Ok(listed.iter().any(|a| text(a, "/properties/roleDefinitionId").to_ascii_lowercase().ends_with(NETWORK_CONTRIBUTOR)))
}

/// The name of a grant on the lab's record. The identity's is the name
/// labs' records hold; the agent user's grant is a record of its own.
fn grant_label(policy: &str, holder: Holder) -> String {
    match holder {
        Holder::Identity => format!("Network Contributor on WAF policy {policy} for Perception's {RISK_AGENT}"),
        Holder::User => format!("Network Contributor on WAF policy {policy} for the agent user of Perception's {RISK_AGENT}"),
    }
}

/// Gives one of the agent's principals Network Contributor on the policy
/// unless it has it, recorded once with Front Door so it goes when the
/// policy goes. Says whether it made the grant.
async fn grant_holder(ctx: &StepCtx<'_>, door: &FrontDoor, holder: Holder, principal: &str) -> Result<bool, String> {
    if agent_can_change(ctx, door, principal).await? {
        return Ok(false);
    }
    let url = grant_url(ctx, door, principal);
    let label = grant_label(&door.policy(), holder);
    // Already on record when an earlier try lost Azure's answer: not twice.
    let entry = record_home(ctx, &label, &url)?;
    // As for the agents' other Azure roles: an identity is a service
    // principal (newer API versions also know the agent's own type); an
    // agent user is a user, and without a type Azure works it out.
    let kinds: &[&str] = match holder {
        Holder::Identity => &["ServicePrincipal", "AgentServicePrincipal"],
        Holder::User => &["User", ""],
    };
    let refused = |e: &crate::api::ApiError| -> Result<(), String> {
        match entry {
            Some(entry) if e.definitely_refused() => ctx.journal.discard(entry),
            _ => Ok(()),
        }
    };
    let mut last = None;
    for kind in kinds {
        let mut body = json!({ "properties": {
            "roleDefinitionId": format!("/subscriptions/{}/providers/Microsoft.Authorization/roleDefinitions/{NETWORK_CONTRIBUTOR}", ctx.lab.subscription_id),
            "principalId": principal
        }});
        if !kind.is_empty() {
            body["properties"]["principalType"] = json!(kind);
        }
        match ctx.api.call(Method::Put, &url, Some(body)).await {
            Ok(_) => return Ok(true),
            Err(e) if e.to_string().to_ascii_lowercase().contains("principaltype") => last = Some(e),
            Err(e) => {
                refused(&e)?;
                return Err(format!("Could not grant {label}: {e}"));
            }
        }
    }
    let e = last.expect("every principal type tried");
    refused(&e)?;
    Err(format!("Could not grant {label}: {e}"))
}

/// Lets the agent change the policy: Network Contributor on it for the
/// agent's identity (the holder Microsoft Learn names) and for its agent
/// user (what Perception signs in to Azure as). An agent with no agent user
/// yet gets the identity's grant now and the agent user's on a later run.
/// An agent whose name two identities carry gets nothing yet. Says who may
/// change the policy.
pub(super) async fn grant_agent(ctx: &StepCtx<'_>, door: &FrontDoor) -> Result<String, String> {
    let policy = door.policy();
    let agent = match risk_agent(ctx).await {
        Ok(RiskAgent::Found(agent)) => agent,
        Ok(RiskAgent::Absent) => return Ok(format!("Perception's {RISK_AGENT} is not in this tenant yet: once Perception's agents are set up, choose Continue hydrating to let it change the WAF policy.")),
        // Each sentence is a text of its own.
        Ok(RiskAgent::Unclear) => {
            return Ok([
                format!("More than one agent identity carries the name {RISK_AGENT}, so the app grants nothing on WAF policy {policy} until it is clear which one is Perception's."),
                "In Entra ID > Agent identities, rename the other one or ask its owner to, then choose Continue hydrating.".to_owned(),
            ]
            .join(" "))
        }
        Err(e) => return Ok(format!("Could not look for Perception's {RISK_AGENT} ({e}): choose Continue hydrating to try again.")),
    };
    let mut granted = grant_holder(ctx, door, Holder::Identity, &agent.identity.id).await?;
    let Some(user) = &agent.user else {
        // Each sentence is a text of its own.
        return Ok([
            format!("Perception's {RISK_AGENT} has no agent user yet, so only its identity has Network Contributor on WAF policy {policy}."),
            "Perception signs in to Azure as the agent user: once the agent has one, choose Continue hydrating to give it the same access.".to_owned(),
        ]
        .join(" "));
    };
    granted |= grant_holder(ctx, door, Holder::User, &user.id).await?;
    Ok(if granted {
        format!("Perception's {RISK_AGENT} may now change WAF policy {policy} (Network Contributor on that policy only, for its identity and its agent user).")
    } else {
        format!("Perception's {RISK_AGENT} may change WAF policy {policy}.")
    })
}

/// The plan's line for the access the agent still lacks, or None when its
/// identity and its agent user (if it has one) can both change the policy.
/// A whole text for each case.
async fn access_to_give(ctx: &StepCtx<'_>, door: &FrontDoor, agent: &Agent) -> Result<Option<String>, String> {
    let policy = door.policy();
    let identity = !agent_can_change(ctx, door, &agent.identity.id).await?;
    let user = match &agent.user {
        Some(user) => !agent_can_change(ctx, door, &user.id).await?,
        None => false,
    };
    Ok(match (identity, user) {
        (true, true) => Some(format!("Let Perception's {RISK_AGENT} change WAF policy {policy}: its identity and its agent user get Network Contributor on that policy only")),
        (true, false) => Some(format!("Let Perception's {RISK_AGENT} change WAF policy {policy}: Network Contributor on that policy only")),
        (false, true) => Some(format!("Let the agent user of Perception's {RISK_AGENT} change WAF policy {policy}, as Perception signs in to Azure as the agent user (Network Contributor on that policy only)")),
        (false, false) => None,
    })
}

// ------------------------------------------------------------ steps

/// Records an object of Front Door's group under the WAF home, once.
fn record_home(ctx: &StepCtx<'_>, label: &str, url: &str) -> Result<Option<i64>, String> {
    if ctx.recorded(url)? {
        return Ok(None);
    }
    ctx.journal.record(&ctx.lab.lab_id, HOME_STEP, &Change::Created { label: label.to_owned(), delete_url: url.to_owned(), purge_url: None }).map(Some)
}

/// Once Front Door is gone, the two steps that validated and connected its
/// host name say nothing true any more (done, waiting for a DNS record of
/// the old Front Door, or failed on it): they start over. A step that never
/// ran, or that the lab's options leave out, stays as it is.
pub fn host_steps_start_over(journal: &Journal, lab_id: &str, dns: &str, domain: &str) -> Result<(), String> {
    for (step, message) in [(DNS_STEP, dns), (DOMAIN_STEP, domain)] {
        if matches!(journal.step_state(lab_id, step)?, StepState::Done | StepState::WaitingForUser | StepState::Failed) {
            journal.set_step(lab_id, step, StepState::Pending, message)?;
        }
    }
    Ok(())
}

/// Whether a resource group read from Azure is Front Door's, made by the app.
pub fn is_home_group(group: &Value) -> bool {
    juice::home_kind(group) == "juice-waf"
}

/// Dehydrate's line when you keep Front Door.
pub const HOME_KEPT: &str = "Kept: Front Door, its WAF policy and the agent's access stay, so the address of Juice Shop behind the WAF keeps working and its certificate stays. Front Door bills its base fee while it stays (about US$35 a month for Standard, US$330 for Premium). To remove it, choose Dehydrate lab again and Remove.";

/// The same line once the billing check found Front Door still there: it
/// says first that what was kept costs money. A whole text of its own, so
/// the window shows it in the user's language.
pub const HOME_KEPT_BILLING: &str = "Kept: you chose to leave it, and it still costs money. Front Door, its WAF policy and the agent's access stay, so the address of Juice Shop behind the WAF keeps working and its certificate stays. Front Door bills its base fee while it stays (about US$35 a month for Standard, US$330 for Premium). To remove it, choose Dehydrate lab again and Remove.";

/// Dehydrate's line for the DNS records while Front Door stays.
pub const DNS_KEPT: &str = "Left as is: keep these records at your DNS provider. Front Door stays, so the next Hydrate brings Juice Shop behind WAF back at the same host name.";

/// Dehydrate's line for the DNS records once Front Door is gone.
pub fn dns_hint(label: &str) -> String {
    let host = label.strip_prefix("DNS records for ").unwrap_or(label);
    format!("Front Door is gone. If you will not use Juice Shop behind WAF again, remove the CNAME, the _dnsauth TXT and the _msft-verify TXT records for {host}. If you will, you can leave them: the next Hydrate shows the records it needs and which of these to change.")
}

/// Notes the tier of a Front Door this computer did not make, which decides
/// what it costs. One that cannot be read now is noted by the next look.
pub async fn note_tier(api: &dyn super::Api, journal: &Journal, lab_id: &str, door: &FrontDoor) -> Result<(), String> {
    if let Ok(Some(profile)) = api.get_opt(&door.profile_url()).await {
        let premium = text(&profile, "/sku/name").starts_with("Premium");
        journal.set_output(lab_id, TIER_KEY, &tier_name(premium).to_ascii_lowercase())?;
    }
    Ok(())
}

/// What Reset WAF finds in Azure: a reset writes the WAF policy again, and
/// anything else that is not as Lab options ask would be built with it.
#[derive(Debug, PartialEq, Eq)]
pub enum BeforeReset {
    Ready,
    /// Front Door or the second Juice Shop is not there any more.
    Gone,
    /// Lab options ask for the other tier: Front Door would be made again.
    OtherTier,
}

pub async fn before_reset(api: &dyn super::Api, lab: &LabContext) -> Result<BeforeReset, String> {
    let door = FrontDoor::of(api, lab).await?;
    let Some(profile) = api.get_opt(&door.profile_url()).await? else { return Ok(BeforeReset::Gone) };
    let mut shop = false;
    for home in Home::open_to(&lab.lab_id, &lab.subscription_id) {
        shop = shop || api.get_opt(&home.waf_app_url()).await?.is_some();
    }
    if !shop {
        return Ok(BeforeReset::Gone);
    }
    let policy = api.get_opt(&door.policy_url()).await?;
    let other = |r: &Value| !text(r, "/sku/name").is_empty() && text(r, "/sku/name") != sku(premium(&lab.options));
    Ok(if other(&profile) || policy.as_ref().is_some_and(other) { BeforeReset::OtherTier } else { BeforeReset::Ready })
}

/// The resource group for Front Door, made when it is not there.
async fn front_door_group(ctx: &StepCtx<'_>, door: &FrontDoor) -> Result<(), String> {
    let (group, url) = (door.group(), door.group_url());
    match ctx.api.get_opt(&url).await? {
        Some(g) if text(&g, "/properties/provisioningState") == "Deleting" => {
            Err(format!("Front Door's resource group {group} is being deleted. Choose Continue hydrating in a few minutes: the app then makes it again."))
        }
        Some(g) if juice::home_kind(&g).is_empty() => Err(format!(
            "A resource group named {group} exists, but Microsoft ME7 Lab Hydrator did not make it, so the app leaves it alone. Rename or delete it in the Azure portal, then choose Continue hydrating."
        )),
        Some(_) => {
            record_home(ctx, &door.label(), &url)?;
            Ok(())
        }
        None => {
            let entry = record_home(ctx, &door.label(), &url)?;
            let body = json!({ "location": ctx.lab.options.region, "tags": door.tags() });
            if let Err(e) = ctx.api.call(Method::Put, &url, Some(body)).await {
                if let (Some(entry), true) = (entry, e.definitely_refused()) {
                    ctx.journal.discard(entry)?;
                }
                return Err(e.to_string());
            }
            Ok(())
        }
    }
}

/// Deletes Front Door and its WAF policy to make them again as another tier.
async fn remove_for_new_tier(ctx: &StepCtx<'_>, door: &FrontDoor) -> Result<(), String> {
    for (url, what) in [(door.profile_url(), "Front Door"), (door.policy_url(), "the WAF policy")] {
        ctx.note(format!("Removing {what} to make it again as the tier chosen in Lab options…"));
        ctx.api.delete(&url).await.map_err(|e| format!("Could not remove {what}: {e}"))?;
        if !gone_within(ctx, &url, 15).await? {
            return Err(format!("Azure is still removing {what}. Choose Continue hydrating in a few minutes."));
        }
    }
    Ok(())
}

pub struct JuiceWaf;

/// Runs the second Juice Shop in the Juice Shop home, for this lab. Its
/// address in Azure.
async fn second_shop(ctx: &StepCtx<'_>) -> Result<String, String> {
    let id = &ctx.lab.lab_id;
    let home = Home::of(ctx).await?;
    let env = ctx
        .api
        .get_opt(&home.environment_url())
        .await?
        .filter(|e| state(e) == "Succeeded")
        .ok_or("Your Juice Shop home is not ready yet. Choose Continue hydrating: the Juice Shop step makes it first.")?;
    let env_id = text(&env, "/id");
    let region = Some(text(&env, "/location")).filter(|l| !l.is_empty()).unwrap_or_else(|| ctx.lab.options.region.clone());
    let url = home.waf_app_url();
    let existing = ctx.api.get_opt(&url).await?;
    if let Some(app) = &existing {
        if let Some(owner) = juice::owner_of(ctx, app, STEP).await? {
            return Err(in_use_by(&home.waf_app(), &owner));
        }
    }
    let current = existing.as_ref().is_some_and(|app| state(app) == "Succeeded" && juice::runs_this_version(app) && naming::lab_of(app) == id);
    let app = if current && ctx.recorded(&url)? {
        existing.expect("checked above")
    } else {
        juice::run_shop(ctx, &url, &home.waf_app_label(), "The second Juice Shop", |image| juice::app_body(id, &region, &env_id, image, &[])).await?
    };
    let fqdn = text(&app, "/properties/configuration/ingress/fqdn");
    if fqdn.is_empty() {
        return Err("The second Juice Shop has no Azure address yet. Choose Continue hydrating in a minute.".into());
    }
    Ok(fqdn)
}

#[async_trait]
impl Step for JuiceWaf {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: STEP, stage: "Security operations", title: "Run a second Juice Shop behind Azure Front Door's WAF",
            why: "Perception's Protect web app playbook tests a web app, then has its Web App Risk Reduction Agent propose WAF rule changes and, once you approve, make them. It changes only Azure Front Door WAF policies. So a second OWASP Juice Shop runs behind Azure Front Door with a WAF policy of its own, next to the first one, which stays without a WAF to compare. The policy starts in Detection mode with no custom rules, so the test finds what gets through; the agent's identity and its agent user get Network Contributor on that policy only (Perception signs in to Azure as the agent user). Reset WAF on Web app attack and defense puts the policy back as it was. Front Door bills a base fee every month (Standard about US$35, Premium about US$330), so Dehydrate removes it unless you choose to keep it.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: WAF_DOC,
            portal_url: None,
            depends_on: &["juice-shop"], est_monthly_usd: MONTHLY_USD,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(ctx) {
            return not_chosen(ctx, &juice::recorded_or_first(ctx, Home::waf_app_url)?, "Juice Shop behind Azure WAF");
        }
        let Some(host) = host_name(&ctx.lab.options) else {
            return Ok(Inspection::Blocked { reason: "Juice Shop behind Azure WAF needs your domain: enter it with Juice Shop's host name in Lab options.".into() });
        };
        let premium = premium(&ctx.lab.options);
        let tier = tier_name(premium);
        let mut changes = Vec::new();
        let mut billable = false;
        let (home, door) = (Home::of(ctx).await?, FrontDoor::of(ctx.api, ctx.lab).await?);
        let (app_name, policy_name, profile_name, group) = (home.waf_app(), door.policy(), door.profile(), door.group());
        match ctx.get_opt_registered(&home.waf_app_url()).await? {
            None => {
                billable = true;
                changes.push(format!("Run a second OWASP Juice Shop {} as {app_name} in your Juice Shop home, reached through Front Door", juice::VERSION));
            }
            Some(app) if naming::lab_of(&app) != ctx.lab.lab_id && state(&app) == "Succeeded" => {
                if let Some(owner) = juice::owner_of(ctx, &app, STEP).await? {
                    return Ok(Inspection::Blocked { reason: in_use_by(&app_name, &owner) });
                }
                changes.push(format!("Take over Juice Shop {app_name}, left by an earlier lab, for this lab"));
            }
            Some(app) if state(&app) != "Succeeded" => changes.push(finish_or_again(&format!("Juice Shop {app_name}"), &app)),
            Some(app) if !juice::runs_this_version(&app) => changes.push(format!("Update Juice Shop {app_name} to version {}", juice::VERSION)),
            Some(_) => {}
        }
        let policy = ctx.get_opt_registered(&door.policy_url()).await?;
        let profile = ctx.get_opt_registered(&door.profile_url()).await?;
        let wrong_tier = [&policy, &profile].iter().any(|r| r.as_ref().is_some_and(|r| !text(r, "/sku/name").is_empty() && text(r, "/sku/name") != sku(premium)));
        if wrong_tier {
            billable = true;
            changes.push(format!("Make Front Door and WAF policy {policy_name} again as {tier}, the tier chosen in Lab options: the host name gets a new _dnsauth value to replace at your DNS provider"));
        } else {
            match &policy {
                None => {
                    billable = true;
                    changes.push(format!("Create WAF policy {policy_name} ({tier}): Detection mode, no custom rules yet, so the pen test finds what gets through and Perception's agent has rules to add"));
                }
                Some(p) if needs_put(Some(p)) => changes.push(finish_or_again(&format!("WAF policy {policy_name}"), p)),
                Some(_) => {}
            }
            match &profile {
                None => {
                    billable = true;
                    changes.push(format!("Create Azure Front Door {tier} {profile_name} in resource group {group}, with your host name {host} and Front Door's free certificate"));
                }
                Some(_) => {
                    let parts = [
                        (door.endpoint_url(), "its endpoint"),
                        (door.origin_group_url(), "its origin group"),
                        (door.origin_url(), "its origin"),
                        (door.domain_url(&host), "your host name"),
                        (door.route_url(), "its route"),
                        (door.security_url(), "the WAF policy's link to it"),
                    ];
                    let mut missing = Vec::new();
                    for (url, what) in parts {
                        match ctx.get_opt_registered(&url).await? {
                            Some(r) if !needs_put(Some(&r)) => {
                                if what == "your host name" && needs_new_token(&validation(&r)) {
                                    changes.push(format!("Ask Front Door for a new _dnsauth value for {host}: the last check ended as {}", validation(&r)));
                                }
                            }
                            _ => missing.push(what),
                        }
                    }
                    if !missing.is_empty() {
                        changes.push(format!("Finish Front Door {profile_name}: {}", missing.join(", ")));
                    }
                }
            }
        }
        if ctx.output(RESET_KEY)?.is_some() && policy.is_some() {
            changes.push(format!("Put WAF policy {policy_name} back as it started: Detection mode, no custom rules"));
        }
        // Perception's agents may not be readable yet (consent), or two
        // identities may carry the agent's name: the run says so, and the
        // plan lists the access once the agent is found.
        if policy.is_some() {
            if let Ok(RiskAgent::Found(agent)) = risk_agent(ctx).await {
                changes.extend(access_to_give(ctx, &door, &agent).await?);
            }
        }
        if changes.is_empty() {
            let endpoint = ctx.get_opt_registered(&door.endpoint_url()).await?.map(|e| text(&e, "/properties/hostName")).unwrap_or_default();
            let summary = policy.as_ref().map(policy_summary).unwrap_or_default();
            return Ok(Inspection::Done {
                evidence: format!("Juice Shop runs behind Azure Front Door {tier} at https://{endpoint}, with WAF policy {policy_name} ({summary})."),
            });
        }
        if billable {
            changes.push(format!(
                "Cost: about US${} a month (Front Door {tier} US${} and the second Juice Shop US${}) while it runs",
                monthly_usd(&ctx.lab.options),
                front_door_usd(tier),
                juice::MONTHLY_USD
            ));
        }
        Ok(Inspection::Needed { changes })
    }

    /// In place means in place as the tier Lab options ask for: noted here
    /// too, for a Front Door made on another computer.
    async fn found_done(&self, ctx: &StepCtx<'_>, _evidence: &str) -> Result<(), String> {
        if chosen(ctx) {
            ctx.set_output(TIER_KEY, &tier_name(premium(&ctx.lab.options)).to_ascii_lowercase())?;
        }
        Ok(())
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let options = &ctx.lab.options;
        let host = host_name(options).ok_or("Juice Shop behind Azure WAF needs your domain: enter it with Juice Shop's host name in Lab options.")?;
        let premium = premium(options);
        let tier = tier_name(premium);
        let id = ctx.lab.lab_id.clone();
        for provider in ["Microsoft.App", "Microsoft.Network", "Microsoft.Cdn"] {
            register_provider(ctx, provider).await?;
        }

        let door = FrontDoor::of(ctx.api, ctx.lab).await?;
        let (policy_name, profile_name, endpoint_name) = (door.policy(), door.profile(), door.endpoint());

        // 1. The second Juice Shop, in the Juice Shop home.
        let fqdn = second_shop(ctx).await?;

        // 2. Front Door's resource group, and Front Door made again when the tier changed.
        front_door_group(ctx, &door).await?;
        let policy = ctx.get_opt_registered(&door.policy_url()).await?;
        let profile = ctx.get_opt_registered(&door.profile_url()).await?;
        if [&policy, &profile].iter().any(|r| r.as_ref().is_some_and(|r| !text(r, "/sku/name").is_empty() && text(r, "/sku/name") != sku(premium))) {
            remove_for_new_tier(ctx, &door).await?;
        }

        // 3. The WAF policy: written only when it is missing, failed or to be
        // reset, so the agent's changes stay.
        let reset = ctx.output(RESET_KEY)?.is_some();
        let policy = put_ready(ctx, &door.policy_url(), door.policy_body(premium), &format!("WAF policy {policy_name}"), reset, 15).await?;
        if reset {
            ctx.note(format!("WAF policy {policy_name} is back as it started: {}.", policy_summary(&policy)));
        }

        // 4. Front Door, from the profile down to the WAF policy's link. Its
        // tier decides the price, so it is noted before Azure is asked.
        ctx.set_output(TIER_KEY, &tier.to_ascii_lowercase())?;
        put_ready(ctx, &door.profile_url(), door.profile_body(premium), &format!("Azure Front Door {tier} {profile_name}"), false, 15).await?;
        let endpoint = put_ready(ctx, &door.endpoint_url(), door.endpoint_body(), &format!("Front Door endpoint {endpoint_name}"), false, 15).await?;
        let group = put_ready(ctx, &door.origin_group_url(), origin_group_body(), "Front Door's origin group", false, 15).await?;
        let origin = ctx.get_opt_registered(&door.origin_url()).await?;
        let moved = origin.as_ref().is_some_and(|o| !text(o, "/properties/hostName").eq_ignore_ascii_case(&fqdn));
        put_ready(ctx, &door.origin_url(), origin_body(&fqdn), "Front Door's origin (the second Juice Shop)", moved, 15).await?;
        let domain = put_ready(ctx, &door.domain_url(&host), domain_body(&host), &format!("Your host name {host} in Front Door"), false, 15).await?;
        if needs_new_token(&validation(&domain)) {
            ctx.note(format!("Front Door's check of {host} ended as {}: asking for a new _dnsauth value…", validation(&domain)));
            let refresh = format!("{}/refreshValidationToken?{CDN_API}", door.domain_url(&host).split('?').next().unwrap_or_default());
            ctx.api.call(Method::Post, &refresh, None).await.map_err(|e| format!("Could not ask Front Door for a new _dnsauth value: {e}"))?;
            wait_ready(ctx, &door.domain_url(&host), &format!("Your host name {host} in Front Door"), 10).await?;
        }
        let domain_id = arm_id(&door.domain_url(&host));
        let endpoint_id = arm_id(&door.endpoint_url());
        let route = ctx.get_opt_registered(&door.route_url()).await?;
        let route_again = route.as_ref().is_some_and(|r| !lists_all(r, "/properties/customDomains", std::slice::from_ref(&domain_id)));
        put_ready(ctx, &door.route_url(), route_body(&text(&group, "/id"), std::slice::from_ref(&domain_id)), "Front Door's route", route_again, 15).await?;
        let linked = [endpoint_id, domain_id];
        let link = ctx.get_opt_registered(&door.security_url()).await?;
        let link_again = link.as_ref().is_some_and(|l| !lists_all(l, "/properties/parameters/associations/0/domains", &linked));
        put_ready(ctx, &door.security_url(), security_body(&text(&policy, "/id"), &linked), &format!("WAF policy {policy_name}'s link to Front Door"), link_again, 15).await?;

        // 5. The agent may change the policy: its identity and its agent user.
        let agent = grant_agent(ctx, &door).await?;
        // The reset is finished only now: until here a failure leaves it to
        // be done again, with the panel and Reset WAF still there.
        ctx.journal.delete_output(&id, RESET_KEY)?;

        let address = text(&endpoint, "/properties/hostName");
        ctx.set_output(ENDPOINT_KEY, &format!("https://{address}"))?;
        let origin = format!("https://{address}");
        // A short look only: a new Front Door takes up to 20 minutes to reach
        // all its sites, and the host name's step checks the whole path.
        let mut answered = false;
        for attempt in 0..4 {
            if matches!(juice::version_at(&address, 15, Dns::ThisComputer).await, Ok(v) if v == juice::VERSION) {
                answered = true;
                break;
            }
            if attempt < 3 {
                super::stop::pause(&id, super::POLL).await?;
            }
        }
        let summary = policy_summary(&policy);
        Ok(if answered {
            format!("Juice Shop {} answers through Azure Front Door {tier} at {origin}, behind WAF policy {policy_name} ({summary}). {agent}", juice::VERSION)
        } else {
            format!("Azure Front Door {tier} is set up with WAF policy {policy_name} ({summary}); {origin} does not answer yet, as a new Front Door can take up to 20 minutes to reach all its sites. The next steps check your host name. {agent}")
        })
    }
}

fn in_use_by(app: &str, owner: &str) -> String {
    format!("Juice Shop {app} is still used by lab {owner}, and one Juice Shop behind WAF serves one lab. Dehydrate lab {owner} first, or turn Juice Shop behind WAF off in this lab's options.")
}

/// What the DNS step says while it waits for you, each sentence a text of
/// its own. Like Juice Shop's own DNS step it gives no interval, and it
/// names Continue hydrating only for after a run: one that is still going
/// builds the next step itself.
pub const DNS_WAITING: &str = concat!(
    "Add the records shown here where your domain's DNS is kept, or change the ones you added earlier.",
    " ",
    "Leave a proxy or CDN off for the CNAME (in Cloudflare: DNS only).",
    " ",
    "The app reads public DNS by itself and marks this step done once the records are there.",
    " ",
    "A run that is still going then goes on with the next step; once it has ended, choose Continue hydrating.",
    " ",
    "Front Door then checks the _dnsauth record and issues its free certificate, which takes from a few minutes up to an hour.",
    " ",
    "Until then your host name does not open in a browser.",
    " ",
    "Check now checks at once.",
);

pub struct JuiceWafDns;

#[async_trait]
impl Step for JuiceWafDns {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: DNS_STEP, stage: "Security operations", title: "Add the DNS records of Juice Shop behind the WAF at your DNS provider",
            why: "Front Door gives your host name a certificate once a TXT record proves the domain is yours, and the CNAME sends visitors (and Perception's tests) through Front Door's WAF. Perception tests only host names whose owner added its own TXT record. The records go in your domain's DNS; the app never asks for a DNS login. It reads public DNS by itself and marks this step done when the records are there.",
            mode: StepMode::Guided, reversibility: Reversibility::Partial,
            learn_url: FRONT_DOOR_DOC,
            portal_url: Some("https://security.microsoft.com/"),
            depends_on: &[STEP], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(ctx) {
            return Ok(Inspection::Done { evidence: super::arm::NOT_CHOSEN.into() });
        }
        let Some(host) = host_name(&ctx.lab.options) else { return Ok(Inspection::Done { evidence: super::arm::NOT_CHOSEN.into() }) };
        let records = current_records(ctx).await?;
        if records.first().is_none_or(|r| r.value.is_empty()) {
            return Ok(Inspection::Needed { changes: vec![format!("Add a CNAME and two TXT records for {host} at your DNS provider, once Front Door is ready")] });
        }
        let missing: Vec<&DnsRecord> = records.iter().filter(|r| r.required && r.status != RecordStatus::Found).collect();
        if missing.is_empty() || missing.iter().all(|r| r.status == RecordStatus::Unchecked) && records.iter().any(|r| r.name.starts_with("_dnsauth.") && !r.required) {
            return Ok(Inspection::Done { evidence: format!("Public DNS has the records for {host}. The next step checks Front Door's free certificate for {host} and that Juice Shop answers there.") });
        }
        Ok(Inspection::Needed {
            changes: missing.iter().map(|r| format!("{} {} → {}: {}", r.kind, r.name, r.value, r.note.trim_end_matches('.'))).collect(),
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        super::web_addresses::asked(ctx)?;
        if let Some(host) = host_name(&ctx.lab.options) {
            let label = label(&ctx.lab.options);
            ctx.record(Change::Manual {
                label: format!("DNS records for {host}"),
                undo_hint: format!("The CNAME {label}, the TXT _dnsauth.{label} and the TXT _msft-verify.{label} at your DNS provider. Keep them while you keep Front Door; Dehydrate says what to do with them."),
                portal_url: FRONT_DOOR_DOC.into(),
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

/// How long the domain step waits for Front Door: the check of the TXT
/// record and the certificate take from a few minutes up to an hour.
const DOMAIN_POLLS: u32 = 6 * 70;

pub struct JuiceWafDomain;

#[async_trait]
impl Step for JuiceWafDomain {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: DOMAIN_STEP, stage: "Security operations", title: "Wait for the certificate of Juice Shop behind the WAF",
            why: "Front Door checks the _dnsauth record, then gets a free certificate for your host name from DigiCert, which takes from a few minutes up to an hour. Then your host name serves Juice Shop through the WAF, and Perception can test it and change the WAF's rules. Until then the host name does not open in a browser.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: FRONT_DOOR_DOC,
            portal_url: None,
            depends_on: &[DNS_STEP], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(ctx) {
            return Ok(Inspection::Done { evidence: super::arm::NOT_CHOSEN.into() });
        }
        let Some(host) = host_name(&ctx.lab.options) else { return Ok(Inspection::Done { evidence: super::arm::NOT_CHOSEN.into() }) };
        let Some(domain) = ctx.get_opt_registered(&FrontDoor::of(ctx.api, ctx.lab).await?.domain_url(&host)).await? else {
            return Ok(Inspection::Needed { changes: vec![format!("Wait for Front Door to check {host} and issue its free certificate (from a few minutes up to an hour)")] });
        };
        let origin = format!("https://{host}");
        if validation(&domain) == "Approved" {
            if matches!(juice::version_at(&host, 8, Dns::ThisComputer).await, Ok(v) if v == juice::VERSION) {
                return Ok(Inspection::Done { evidence: done_text(&host) });
            }
            if matches!(juice::version_at(&host, 8, Dns::Public).await, Ok(v) if v == juice::VERSION) {
                return Ok(Inspection::Done { evidence: format!("Juice Shop answers at https://{host} through Azure Front Door's WAF on the internet, but this computer's DNS does not find {host}, so it does not open here. A DNS server on your network (such as Pi-hole, or your company's) probably answers for your domain itself: have it ask public DNS for {host} (in Pi-hole, the dnsmasq line server=/{host}/1.1.1.1), or turn on secure DNS in your browser. Perception tests from the internet, so this does not stop it.") });
            }
        }
        Ok(Inspection::Needed {
            changes: vec![match validation(&domain).as_str() {
                "Approved" => format!("Wait for Front Door's free certificate for {host}, then check that {origin} serves Juice Shop through the WAF"),
                s if needs_new_token(s) => format!("Front Door's check of {host} ended as {s}: Continue hydrating asks for a new _dnsauth value, then replace it at your DNS provider"),
                _ => format!("Wait for Front Door to see the _dnsauth record of {host}, then for its free certificate (from a few minutes up to an hour in all)"),
            }],
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let host = host_name(&ctx.lab.options).ok_or("Juice Shop behind Azure WAF needs your domain in Lab options.")?;
        let url = FrontDoor::of(ctx.api, ctx.lab).await?.domain_url(&host);
        let origin = format!("https://{host}");
        let mut last = String::new();
        for attempt in 0..DOMAIN_POLLS {
            let domain = ctx.api.get_opt(&url).await?.ok_or("Front Door has no custom domain for the host name yet. Choose Continue hydrating: the step before makes it.")?;
            let check = validation(&domain);
            if needs_new_token(&check) {
                return Err(format!("Front Door's check of {host} ended as {check}. Choose Continue hydrating: the app asks Front Door for a new _dnsauth value; then replace the value at your DNS provider."));
            }
            if check == "Approved" {
                match juice::version_at(&host, 30, Dns::ThisComputer).await {
                    Ok(v) if v == juice::VERSION => {
                        ctx.set_output("juiceWafHostUrl", &origin)?;
                        return Ok(format!("Juice Shop {} answers at {origin} through Azure Front Door's WAF. Next, in Perception > Approved targets, add {host} and verify it, then run Protect web app on it.", juice::VERSION));
                    }
                    Ok(v) => last = format!("it answered version {v:?}"),
                    Err(e) => last = e,
                }
                // The host name may work on the internet while this computer's
                // DNS answers for the domain itself (a home or company DNS server
                // with its own records for it) or keeps an old answer:
                // Perception tests from the internet.
                if matches!(juice::version_at(&host, 15, Dns::Public).await, Ok(v) if v == juice::VERSION) {
                    ctx.set_output("juiceWafHostUrl", &origin)?;
                    return Ok(format!("Juice Shop {} answers at {origin} through Azure Front Door's WAF, reached through the address public DNS gives. This computer's DNS does not find {host}, so it does not open here: a DNS server on your network (such as Pi-hole, or your company's) probably answers for your domain itself. Have it ask public DNS for {host} (in Pi-hole, the dnsmasq line server=/{host}/1.1.1.1), or turn on secure DNS in your browser; Perception tests from the internet, so this does not stop it. Next, in Perception > Approved targets, add {host} and verify it, then run Protect web app on it.", juice::VERSION));
                }
            } else {
                last = format!("Front Door's check is {}", if check.is_empty() { "not started" } else { &check });
            }
            if attempt % 6 == 5 {
                let minutes = (attempt + 1) / 6;
                ctx.note(if check == "Approved" {
                    format!("Front Door accepted {host} and is getting its certificate: {minutes} min so far, up to an hour in all ({last}). https://{host} opens once this step is done.")
                } else {
                    format!("Front Door has not seen the _dnsauth record of {host} yet ({last}): {minutes} min so far. Check the records on the step before.")
                });
            }
            super::stop::pause(&ctx.lab.lab_id, super::POLL).await?;
        }
        Err(format!("Juice Shop does not answer at {origin} through Front Door after 70 minutes ({last}). Check the records on the step before, then choose Continue hydrating: the app picks up where it left off."))
    }
}

pub fn done_text(host: &str) -> String {
    format!("Juice Shop answers at https://{host} through Azure Front Door's WAF. Before Protect web app runs on it for the first time, add {host} in Perception > Approved targets and verify it.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn door() -> FrontDoor {
        FrontDoor::open_to("261226-0930", "s").remove(0)
    }

    fn options(waf: bool, host: &str, tier: &str) -> LabOptions {
        LabOptions {
            juice_shop: true, juice_domain: "contoso.com".into(), juice_host: "juice".into(),
            juice_waf: waf, juice_waf_host: host.into(), juice_waf_tier: tier.into(),
            ..crate::initial_options()
        }
    }

    #[test]
    fn the_waf_host_name_defaults_to_juice_shops_with_waf() {
        assert_eq!(host_name(&options(true, "", "")).as_deref(), Some("juice-waf.contoso.com"));
        assert_eq!(host_name(&options(true, "shop-waf", "")).as_deref(), Some("shop-waf.contoso.com"));
        let mut no_host = options(true, "", "");
        no_host.juice_host.clear();
        assert_eq!(label(&no_host), "juice-waf");
        assert!(check_options(&options(true, "", "")).is_ok());
        assert!(check_options(&options(true, "", "premium")).is_ok());
        assert!(check_options(&options(true, "juice", "")).is_err(), "not the same host name as Juice Shop's");
        assert!(check_options(&options(true, "a.b", "")).is_err());
        assert!(check_options(&options(true, "", "basic")).is_err());
        let mut alone = options(true, "", "");
        alone.juice_shop = false;
        assert!(check_options(&alone).unwrap_err().contains("turn Juice Shop on too, or turn Juice Shop behind Azure WAF off"));
        let mut no_domain = options(true, "", "");
        no_domain.juice_domain.clear();
        assert!(check_options(&no_domain).unwrap_err().contains("needs your domain"));
        assert!(check_options(&LabOptions { juice_waf_token: "a b".into(), ..options(false, "", "") }).is_err());
    }

    #[test]
    fn the_waf_policy_starts_in_detection_mode_with_no_rules() {
        let standard = door().policy_body(false);
        assert_eq!(standard["sku"]["name"], "Standard_AzureFrontDoor");
        assert_eq!(standard["location"], "Global");
        assert_eq!(standard["properties"]["policySettings"]["mode"], "Detection");
        assert_eq!(standard["properties"]["customRules"]["rules"], json!([]));
        assert_eq!(standard["properties"]["managedRules"]["managedRuleSets"], json!([]), "managed rule sets are Premium only");
        let premium = door().policy_body(true);
        assert_eq!(premium["sku"]["name"], "Premium_AzureFrontDoor");
        // Version 2.x of the default rule set needs an action (Microsoft Q&A 1414195).
        assert_eq!(premium["properties"]["managedRules"]["managedRuleSets"][0]["ruleSetAction"], "Block");
        assert!(at_start(&standard) && at_start(&premium));
        let mut changed = standard.clone();
        changed["properties"]["policySettings"]["mode"] = json!("Prevention");
        changed["properties"]["customRules"]["rules"] = json!([{ "name": "BlockSqli" }]);
        assert!(!at_start(&changed));
        assert_eq!(policy_summary(&changed), "Mode: Prevention, custom rules: 1");
        assert!(!as_made(&changed) && as_made(&premium));
        assert_eq!(policy_summary(&premium), "Mode: Detection, custom rules: 0, managed rule sets: 2");
        assert!(door().policy().chars().all(|c| c.is_ascii_alphanumeric()) && door().policy().starts_with(char::is_alphabetic));
    }

    #[test]
    fn front_door_keeps_its_address_and_reaches_the_second_juice_shop_over_https() {
        assert_eq!(door().endpoint_body()["properties"]["autoGeneratedDomainNameLabelScope"], "TenantReuse");
        let origin = origin_body("e7lab-juice-waf.happy-sky.eastus2.azurecontainerapps.io");
        assert_eq!(origin["properties"]["originHostHeader"], origin["properties"]["hostName"]);
        assert_eq!(origin["properties"]["enforceCertificateNameCheck"], true);
        let route = route_body("/og", &["/d".into()]);
        assert_eq!(route["properties"]["forwardingProtocol"], "HttpsOnly");
        assert_eq!(route["properties"]["httpsRedirect"], "Enabled");
        assert_eq!(route["properties"]["customDomains"][0]["id"], "/d");
        let link = security_body("/waf", &["/e".into(), "/d".into()]);
        assert_eq!(link["properties"]["parameters"]["type"], "WebApplicationFirewall");
        assert_eq!(link["properties"]["parameters"]["associations"][0]["domains"][1]["id"], "/d");
        assert!(lists_all(&link, "/properties/parameters/associations/0/domains", &["/D".into()]));
        assert!(!lists_all(&link, "/properties/parameters/associations/0/domains", &["/other".into()]));
        assert_eq!(domain_body("juice-waf.contoso.com")["properties"]["tlsSettings"]["certificateType"], "ManagedCertificate");
        assert_eq!(domain_name("juice-waf.contoso.com"), "juice-waf-contoso-com");
        assert_eq!(arm_id("https://management.azure.com/subscriptions/s/resourceGroups/g?api-version=1"), "/subscriptions/s/resourceGroups/g");
    }

    #[test]
    fn the_records_are_a_cname_to_front_door_and_two_txt_records() {
        let mut o = options(true, "", "");
        o.juice_waf_token = "tok".into();
        let rows = expected_records(&o, "e7lab-juice-waf-abc.z01.azurefd.net", "dnsauth-value", false);
        assert_eq!(rows.iter().map(|r| (r.kind, r.name.as_str(), r.required)).collect::<Vec<_>>(), vec![
            ("CNAME", "juice-waf", true), ("TXT", "_dnsauth.juice-waf", true), ("TXT", "_msft-verify.juice-waf", true),
        ]);
        assert_eq!(rows[1].fqdn, "_dnsauth.juice-waf.contoso.com");
        let approved = expected_records(&o, "x.azurefd.net", "v", true);
        assert!(!approved[1].required, "once Front Door approved the host name, _dnsauth is no longer needed");
        let waiting = expected_records(&options(true, "", ""), "", "", false);
        assert_eq!(waiting[0].note, "Shown once Front Door is ready.");
        assert_eq!(waiting[1].note, "Shown once Front Door is ready.");

        // Placeholders entered before Front Door was there are wrong values, not done.
        let mut cname = rows[0].clone();
        dns::judge(&mut cname, Some(&dns::Answer { cnames: vec!["juice-waf.azure-contoso.com".into()], ..Default::default() }));
        assert_eq!(cname.status, RecordStatus::Wrong);
        assert!(note(&cname).contains("not at Front Door"), "{}", note(&cname));
        let mut txt = rows[1].clone();
        dns::judge(&mut txt, Some(&dns::Answer { texts: vec!["x".into()], ..Default::default() }));
        assert_eq!(txt.status, RecordStatus::Wrong);
        let mut verify = rows[2].clone();
        dns::judge(&mut verify, Some(&dns::Answer { texts: vec!["xxx".into()], ..Default::default() }));
        assert_eq!(verify.status, RecordStatus::Wrong);
    }

    #[test]
    fn the_price_follows_the_tier() {
        assert_eq!(monthly_usd(&options(true, "", "")), 47);
        assert_eq!(monthly_usd(&options(true, "", "premium")), 342);
        assert_eq!(MONTHLY_USD, 47);
        assert_eq!(front_door_usd("premium"), PREMIUM_USD);
        assert!(dns_hint("DNS records for juice-waf.contoso.com").contains("remove the CNAME, the _dnsauth TXT and the _msft-verify TXT records for juice-waf.contoso.com"));
    }
}
