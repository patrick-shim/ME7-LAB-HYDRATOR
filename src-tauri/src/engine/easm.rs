//! Lab option: Microsoft Defender External Attack Surface Management (EASM),
//! for a look at the lab from the internet (1.0.50).
//!
//! - One EASM workspace in the lab's resource group. EASM is offered in
//!   fewer regions than the lab may use, so the workspace goes to the
//!   nearest one EASM has ([`region`]). Dehydrate and Save cost remove it.
//! - One discovery group whose only starting points (seeds) are the lab's
//!   own host names: Juice Shop's, and the one behind Azure WAF when that
//!   option is on. Never the whole domain: the domain is yours, not the
//!   lab's. It runs again every week.
//! - A second group for DVWA and WebGoat, whose only seed is the name they
//!   are under. EASM runs a group at most every 12 hours, so this one is
//!   made when the apps are up: its first run can then find them.
//! - EASM may confirm more than the lab: the domain itself, or other hosts
//!   under it. Each confirmed asset is billed, so the app sets aside
//!   (dismisses) the domains, hosts and addresses that are not the lab's.
//! - Web app attack and defense lists what EASM found and starts
//!   Perception's playbooks on it (see `perception_run`).

use super::arm::{finish_or_again, not_chosen, register_provider, state, text, wait_ready};
use super::juice;
use super::juice_waf;
use super::{Inspection, LabContext, LabOptions, Reversibility, Step, StepCtx, StepInfo, StepMode};
use crate::api::{Api, ApiError, Method, ARM};
use async_trait::async_trait;
use serde::Serialize;
use serde_json::{json, Value};

pub const WORKSPACE_STEP: &str = "easm-workspace";
pub const DISCOVERY_STEP: &str = "easm-discovery";
const ARM_API: &str = "api-version=2023-04-01-preview";
const DATA_API: &str = "api-version=2024-10-01-preview";
/// The data plane's address, from the workspace (read-only in ARM).
pub const ENDPOINT_KEY: &str = "easmEndpoint";
/// About US$2 a month after the 30-day trial: a handful of hosts and
/// addresses at US$0.011 each a day.
pub const MONTHLY_USD: u32 = 2;
/// US$0.011 per confirmed asset per day.
pub const ASSET_USD_PER_DAY: f64 = 0.011;
/// Discovery runs again every week.
const WEEK_MS: u64 = 7 * 24 * 60 * 60 * 1000;
pub const LEARN_URL: &str = "https://learn.microsoft.com/en-us/azure/external-attack-surface-management/";
/// The kinds EASM bills (Reports > billable assets).
const BILLED_KINDS: [&str; 3] = ["domain", "host", "ipAddress"];

/// Regions that offer Defender EASM.
const REGIONS: [&str; 14] = [
    "southcentralus", "eastus", "australiaeast", "westus3", "swedencentral", "eastasia", "japaneast",
    "westeurope", "northeurope", "switzerlandnorth", "canadacentral", "centralus", "norwayeast", "francecentral",
];

/// The EASM region for the lab's region: the same one where EASM has it,
/// else the nearest that does.
pub fn region(lab_region: &str) -> &'static str {
    let region = lab_region.to_ascii_lowercase();
    if let Some(same) = REGIONS.iter().find(|r| **r == region) {
        return same;
    }
    match region.as_str() {
        "koreacentral" | "koreasouth" | "japanwest" => "japaneast",
        "southeastasia" | "centralindia" | "southindia" | "westindia" | "indonesiacentral" | "malaysiawest" => "eastasia",
        "australiasoutheast" | "australiacentral" | "newzealandnorth" => "australiaeast",
        "canadaeast" => "canadacentral",
        "uksouth" | "ukwest" | "germanywestcentral" | "italynorth" | "spaincentral" | "polandcentral" | "belgiumcentral" => "westeurope",
        "francesouth" => "francecentral",
        "westus" | "westus2" | "westcentralus" | "mexicocentral" => "westus3",
        "northcentralus" => "centralus",
        _ => "eastus",
    }
}

/// EASM takes letters and digits only in a workspace name (no hyphens),
/// so the lab id goes in without its hyphen: easmme7lab2612260930.
pub fn workspace_name(lab_id: &str) -> String {
    let id: String = lab_id.chars().filter(char::is_ascii_alphanumeric).collect();
    super::naming::named(lab_id, format!("easmme7lab{}", id.to_ascii_lowercase()))
}

pub fn group_name(lab_id: &str) -> String {
    super::naming::named(lab_id, format!("me7lab-{lab_id}"))
}

/// The discovery group that finds DVWA and WebGoat.
pub fn targets_group_name(lab_id: &str) -> String {
    super::naming::named(lab_id, format!("me7lab-{lab_id}-targets"))
}

/// The option is on and has what it needs to be chosen: Juice Shop.
pub fn chosen(options: &LabOptions) -> bool {
    options.easm && options.juice_shop
}

/// The rules for the option; the window applies the same ones.
pub fn check_options(options: &LabOptions) -> Result<(), String> {
    if options.easm && (!options.juice_shop || juice::host_name(options).is_none()) {
        return Err("Defender EASM starts from the lab's own host names, so it needs Juice Shop with your domain: turn Juice Shop on with your domain and host name, or turn Defender EASM off.".into());
    }
    Ok(())
}

/// Every name EASM starts from: what is under one of them is the lab's.
pub fn seeds(options: &LabOptions) -> Vec<String> {
    let mut names = juice_seeds(options);
    names.extend(targets_seed(options));
    names
}

/// Juice Shop's host names.
fn juice_seeds(options: &LabOptions) -> Vec<String> {
    let mut hosts: Vec<String> = juice::host_name(options).into_iter().collect();
    if options.juice_waf {
        hosts.extend(juice_waf::host_name(options));
    }
    hosts.dedup();
    hosts
}

/// The name DVWA and WebGoat are under. They are not named themselves:
/// finding them is EASM's part.
fn targets_seed(options: &LabOptions) -> Option<String> {
    super::targets::chosen(options).then(|| super::targets::zone_name(options)).flatten()
}

pub fn workspace_url(lab: &LabContext) -> String {
    format!("{}/providers/Microsoft.Easm/workspaces/{}?{ARM_API}", lab.rg_url(), workspace_name(&lab.lab_id))
}

/// The workspace in the Azure portal.
pub fn portal_url(lab: &LabContext) -> String {
    format!(
        "https://portal.azure.com/#@{}/resource/subscriptions/{}/resourceGroups/{}/providers/Microsoft.Easm/workspaces/{}/overview",
        lab.tenant_id, lab.subscription_id, lab.resource_group(), workspace_name(&lab.lab_id)
    )
}

/// The data plane's address of the lab's workspace, such as
/// https://eastus.easm.defender.microsoft.com/subscriptions/…/workspaces/easmme7lab….
fn data_base(lab: &LabContext, endpoint: &str) -> String {
    let endpoint = endpoint.trim().trim_end_matches('/');
    let endpoint = if endpoint.starts_with("https://") { endpoint.to_owned() } else { format!("https://{endpoint}") };
    format!("{endpoint}/subscriptions/{}/resourceGroups/{}/workspaces/{}", lab.subscription_id, lab.resource_group(), workspace_name(&lab.lab_id))
}

fn data_url(base: &str, path: &str, query: &str) -> String {
    if query.is_empty() {
        format!("{base}{path}?{DATA_API}")
    } else {
        format!("{base}{path}?{query}&{DATA_API}")
    }
}

/// The filter value, quoted as EASM's filter language wants it.
fn quoted(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn encode(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

// ---------------------------------------------------------------- workspace

pub struct EasmWorkspace;

#[async_trait]
impl Step for EasmWorkspace {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: WORKSPACE_STEP, stage: "Security operations", title: "Make a Defender EASM workspace",
            why: "Microsoft Defender External Attack Surface Management (EASM) looks at the lab from the internet, the way an attacker would: its host names, their addresses and certificates. It needs a workspace, made here in the lab's resource group. The first 30 days are free; then EASM bills about US$0.011 a day for each host, domain or address it confirms, about US$2 a month for this lab. Dehydrate and Save cost remove the workspace.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: LEARN_URL,
            portal_url: None,
            depends_on: &["resource-group", "juice-shop"], est_monthly_usd: MONTHLY_USD,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        let url = workspace_url(ctx.lab);
        if !chosen(&ctx.lab.options) {
            return not_chosen(ctx, &url, "The Defender EASM workspace");
        }
        if juice::host_name(&ctx.lab.options).is_none() {
            return Ok(Inspection::Blocked { reason: "Defender EASM starts from Juice Shop's host name: enter your domain and host name for Juice Shop in Lab options.".into() });
        }
        let name = workspace_name(&ctx.lab.lab_id);
        let at = region(&ctx.lab.options.region);
        match ctx.get_opt_registered(&url).await? {
            None => Ok(Inspection::Needed {
                changes: vec![
                    format!("Create Defender EASM workspace {name} in {} ({at})", ctx.lab.resource_group()),
                    format!("Cost: free for the first 30 days, then about US${MONTHLY_USD} a month (US$0.011 a day for each host, domain or address EASM confirms)"),
                ],
            }),
            Some(ws) if !matches!(state(&ws).as_str(), "Succeeded") => Ok(Inspection::Needed { changes: vec![finish_or_again(&format!("Defender EASM workspace {name}"), &ws)] }),
            Some(ws) => Ok(Inspection::Done { evidence: format!("Defender EASM workspace {name} is ready in {}.", text(&ws, "/location")) }),
        }
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        if juice::host_name(&ctx.lab.options).is_none() {
            return Err("Defender EASM starts from Juice Shop's host name: enter your domain and host name for Juice Shop in Lab options.".into());
        }
        register_provider(ctx, "Microsoft.Easm").await?;
        let url = workspace_url(ctx.lab);
        let name = workspace_name(&ctx.lab.lab_id);
        let existing = ctx.api.get_opt(&url).await?;
        let ready = existing.as_ref().is_some_and(|ws| state(ws) == "Succeeded");
        let ws = if ready {
            if !ctx.recorded(&url)? {
                ctx.adopt(&format!("Defender EASM workspace {name}"), &url, None)?;
            }
            existing.expect("checked above")
        } else {
            let body = json!({ "location": region(&ctx.lab.options.region), "tags": { (super::naming::tag(&ctx.lab.lab_id)): ctx.lab.lab_id }, "properties": {} });
            ctx.put_recorded(&url, &format!("Defender EASM workspace {name}"), body).await?;
            wait_ready(ctx, &url, &format!("Defender EASM workspace {name}"), 15).await?
        };
        let endpoint = text(&ws, "/properties/dataPlaneEndpoint");
        if endpoint.is_empty() {
            return Err(format!("Defender EASM workspace {name} has no data address yet. Choose Continue hydrating in a minute."));
        }
        ctx.set_output(ENDPOINT_KEY, &endpoint)?;
        Ok(format!("Defender EASM workspace {name} is ready in {}.", text(&ws, "/location")))
    }
}

// ---------------------------------------------------------------- discovery

/// What the discovery group should look like: the lab's host names only,
/// again every week.
fn group_body(lab_id: &str, seeds: &[String]) -> Value {
    json!({
        "description": super::naming::named(lab_id, format!("ME7 lab {lab_id}: the lab's own host names only")),
        "frequencyMilliseconds": WEEK_MS,
        "seeds": seeds.iter().map(|host| json!({ "kind": "host", "name": host })).collect::<Vec<_>>(),
    })
}

/// One of the lab's discovery groups: EASM runs each on its own.
struct Group {
    name: String,
    seeds: Vec<String>,
}

/// The groups the lab should have now. The one for DVWA and WebGoat waits
/// until every chosen app is up and public DNS has its name, or its run would
/// find nothing and EASM would take no other for 12 hours. Juice Shop's
/// waits by the steps the discovery step needs.
async fn groups(api: &dyn Api, lab: &LabContext) -> Vec<Group> {
    let mut groups = vec![Group { name: group_name(&lab.lab_id), seeds: juice_seeds(&lab.options) }];
    if let Some(seed) = targets_seed(&lab.options) {
        let hosts: Vec<String> = super::targets::hosts(&lab.options).into_iter().map(|(_, host)| host).collect();
        if super::targets::all_up(api, lab).await && super::dns::without_address(&hosts).await.is_empty() {
            groups.push(Group { name: targets_group_name(&lab.lab_id), seeds: vec![seed] });
        }
    }
    groups
}

/// What EASM did when asked to run a group.
#[derive(Debug, PartialEq)]
enum Asked {
    Started,
    /// It ran less than 12 hours ago: EASM takes the next run at this time.
    NotBefore(String),
}

impl Group {
    fn url(&self, base: &str) -> String {
        data_url(base, &format!("/discoGroups/{}", self.name), "")
    }

    /// Whether EASM has the group with these seeds.
    async fn is_set(&self, api: &dyn Api, base: &str) -> Result<bool, String> {
        Ok(api.get_opt(&self.url(base)).await?.is_some_and(|group| group_seeds(&group) == sorted(self.seeds.clone())))
    }

    /// The state of its latest run; none when it never ran.
    async fn state(&self, api: &dyn Api, base: &str) -> Result<Option<String>, String> {
        Ok(latest_run(&runs(api, base, &self.name).await?).map(|run| text(run, "/state")))
    }

    /// Writes the group into the workspace, which Dehydrate removes.
    async fn write(&self, api: &dyn Api, lab: &LabContext, base: &str) -> Result<(), String> {
        api.call(Method::Put, &self.url(base), Some(group_body(&lab.lab_id, &self.seeds))).await.map_err(|e| format!("Could not set up EASM's discovery group {}: {e}", self.name))?;
        Ok(())
    }

    async fn run(&self, api: &dyn Api, base: &str) -> Result<Asked, String> {
        match api.call(Method::Post, &data_url(base, &format!("/discoGroups/{}:run", self.name), ""), None).await {
            Ok(_) => Ok(Asked::Started),
            Err(e) => match crate::api::long_wait(&e.to_string()) {
                Some(minutes) => Ok(Asked::NotBefore((chrono::Local::now() + chrono::Duration::minutes(minutes as i64)).format("%H:%M").to_string())),
                None => Err(format!("EASM did not start the discovery: {e}")),
            },
        }
    }
}

/// What the discovery step says after asking for a run from `seeds`.
fn asked_text(asked: &Asked, seeds: &[String]) -> String {
    let from = seeds.join(" and ");
    match asked {
        Asked::Started => format!("Defender EASM's discovery started from {from}. A first discovery can take a few hours: Web app attack and defense shows what it found."),
        Asked::NotBefore(time) => format!("Defender EASM's discovery starts from {from} from now on. It ran less than 12 hours ago, and EASM takes the next run from {time} on: choose Run discovery again on Web app attack and defense then, or leave it to the weekly run."),
    }
}

fn group_seeds(group: &Value) -> Vec<String> {
    let mut seeds: Vec<String> = group
        .get("seeds")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|s| text(s, "/kind") == "host")
        .map(|s| text(s, "/name").to_ascii_lowercase())
        .collect();
    seeds.sort();
    seeds
}

fn sorted(mut hosts: Vec<String>) -> Vec<String> {
    hosts.sort();
    hosts
}

/// The newest run of the discovery group.
fn latest_run(runs: &[Value]) -> Option<&Value> {
    runs.iter().max_by_key(|r| text(r, "/submittedDate"))
}

/// The address of the data plane, from the step's record or the workspace.
async fn endpoint(api: &dyn Api, lab: &LabContext, recorded: Option<String>) -> Result<Option<String>, String> {
    if let Some(endpoint) = recorded.filter(|e| !e.is_empty()) {
        return Ok(Some(endpoint));
    }
    Ok(api.get_opt(&workspace_url(lab)).await?.map(|ws| text(&ws, "/properties/dataPlaneEndpoint")).filter(|e| !e.is_empty()))
}

pub struct EasmDiscovery;

#[async_trait]
impl Step for EasmDiscovery {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: DISCOVERY_STEP, stage: "Security operations", title: "Start Defender EASM's discovery from the lab's host names",
            why: "EASM discovers what belongs to the lab by starting from known names, its seeds. The only seeds are the lab's own names, never your whole domain, and the discovery runs again every week. EASM may still confirm things that are not the lab's, such as the domain itself; each confirmed asset is billed, so the app sets those aside. A first discovery can take a few hours and does not hold up the rest of Hydrate: Web app attack and defense shows what it found.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: LEARN_URL,
            portal_url: None,
            // A run before the names open finds nothing, and EASM takes no other for 12 hours.
            depends_on: &[WORKSPACE_STEP, "juice-dns", "juice-domain", super::juice_waf::DOMAIN_STEP], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(&ctx.lab.options) {
            return Ok(Inspection::Done { evidence: super::arm::NOT_CHOSEN.into() });
        }
        let seeds = seeds(&ctx.lab.options);
        if seeds.is_empty() {
            return Ok(Inspection::Blocked { reason: "Defender EASM starts from Juice Shop's host name: enter your domain and host name for Juice Shop in Lab options.".into() });
        }
        let Some(endpoint) = endpoint(ctx.api, ctx.lab, ctx.output(ENDPOINT_KEY)?).await? else {
            return Ok(Inspection::Needed { changes: vec![format!("Start a discovery from {}, once the workspace is ready", seeds.join(" and "))] });
        };
        let base = data_base(ctx.lab, &endpoint);
        let mut changes = Vec::new();
        let mut finished = true;
        for group in groups(ctx.api, ctx.lab).await {
            let from = group.seeds.join(" and ");
            let state = if group.is_set(ctx.api, &base).await? { Some(group.state(ctx.api, &base).await?) } else { None };
            match state {
                None => changes.push(format!("Start a discovery from {from}, again every week")),
                Some(None) => changes.push("Start the discovery: it has not run yet".to_owned()),
                Some(Some(s)) if s == "failed" => changes.push("Start the discovery again: the last run failed".to_owned()),
                Some(Some(s)) => finished &= s == "completed",
            }
        }
        if changes.is_empty() && finished {
            let aside = outside_lab(ctx.api, &base, &seeds).await?;
            if !aside.is_empty() {
                changes.push(format!("Set aside {} assets EASM confirmed that are not the lab's, so they are not billed: {}", aside.len(), names(&aside)));
            }
        }
        if changes.is_empty() {
            return Ok(Inspection::Done { evidence: evidence(finished) });
        }
        Ok(Inspection::Needed { changes })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let seeds = seeds(&ctx.lab.options);
        if seeds.is_empty() {
            return Err("Defender EASM starts from Juice Shop's host name: enter your domain and host name for Juice Shop in Lab options.".into());
        }
        let endpoint = endpoint(ctx.api, ctx.lab, ctx.output(ENDPOINT_KEY)?).await?.ok_or("The Defender EASM workspace is not ready yet. Choose Continue hydrating: its step makes it first.")?;
        let base = data_base(ctx.lab, &endpoint);
        let mut finished = true;
        let mut said = Vec::new();
        for group in groups(ctx.api, ctx.lab).await {
            let set = group.is_set(ctx.api, &base).await?;
            if !set {
                group.write(ctx.api, ctx.lab, &base).await?;
            }
            let state = group.state(ctx.api, &base).await?;
            if !set || matches!(state.as_deref(), None | Some("failed")) {
                said.push(asked_text(&group.run(ctx.api, &base).await?, &group.seeds));
            }
            finished &= state.as_deref() == Some("completed");
        }
        if !said.is_empty() {
            return Ok(said.join(" "));
        }
        if finished {
            let aside = outside_lab(ctx.api, &base, &seeds).await?;
            if !aside.is_empty() {
                ctx.note(if set_aside(ctx.api, &base, &aside).await? {
                    format!("Set aside {} assets EASM confirmed that are not the lab's: {}.", aside.len(), names(&aside))
                } else {
                    format!("Asked EASM to set aside {} assets it confirmed that are not the lab's: {}. It is still at it.", aside.len(), names(&aside))
                });
            }
        }
        Ok(evidence(finished))
    }
}

/// Asks EASM to run the lab's discovery now (Run discovery again).
pub async fn run(api: &dyn Api, lab: &LabContext, endpoint: &str) -> Result<(), String> {
    let missing = super::dns::without_address(&juice_seeds(&lab.options)).await;
    if !missing.is_empty() {
        return Err(format!("Public DNS does not have {} yet, so Defender EASM would find nothing and take no other run for 12 hours. Add the DNS records first: Hydrate shows them under Connect your web apps to your domain.", missing.join(" and ")));
    }
    let base = data_base(lab, endpoint);
    let mut wait = None;
    let mut started = false;
    for group in groups(api, lab).await {
        if !group.is_set(api, &base).await? {
            group.write(api, lab, &base).await?;
        }
        match group.run(api, &base).await? {
            Asked::Started => started = true,
            Asked::NotBefore(time) => wait = Some(time),
        }
    }
    match wait {
        Some(time) if !started => Err(format!("Defender EASM runs the same discovery at most every 12 hours and takes the next one from {time} on. Choose Run discovery again then, or leave it to the weekly run.")),
        _ => Ok(()),
    }
}

/// `app` is up: once every chosen app is, asks EASM to find them. Should
/// that fail, the discovery step does it with the next Continue hydrating.
pub(super) async fn find_targets(ctx: &StepCtx<'_>, app: &str) {
    if !chosen(&ctx.lab.options) {
        return;
    }
    let asked = async {
        let Some(endpoint) = endpoint(ctx.api, ctx.lab, ctx.output(ENDPOINT_KEY)?).await? else { return Ok::<_, String>(None) };
        let base = data_base(ctx.lab, &endpoint);
        // The app's page just opened, so its name is there: public DNS may
        // still remember for minutes that it was not.
        let Some(seed) = targets_seed(&ctx.lab.options) else { return Ok(None) };
        if !super::targets::all_up(ctx.api, ctx.lab).await {
            return Ok(None);
        }
        let group = Group { name: targets_group_name(&ctx.lab.lab_id), seeds: vec![seed] };
        if !group.is_set(ctx.api, &base).await? {
            group.write(ctx.api, ctx.lab, &base).await?;
        }
        group.run(ctx.api, &base).await.map(Some)
    };
    match asked.await {
        Ok(None) => {}
        Ok(Some(Asked::Started)) => ctx.note(format!("{app} is up: Defender EASM now looks for the lab's vulnerable web apps by itself. This can take a few hours.")),
        Ok(Some(Asked::NotBefore(time))) => ctx.note(format!("{app} is up. Defender EASM looked less than 12 hours ago and takes the next run from {time} on: choose Run discovery again on Web app attack and defense then, or leave it to the weekly run.")),
        Err(e) => ctx.note(format!("{app} is up, but Defender EASM was not asked to look for it: {e} Choose Continue hydrating to try again.")),
    }
}

// ---------------------------------------------------------------- assets

/// One asset EASM confirmed: its kind (domain, host, ipAddress) and name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asset {
    pub kind: String,
    pub name: String,
}

fn names(assets: &[Asset]) -> String {
    let mut shown: Vec<&str> = assets.iter().take(5).map(|a| a.name.as_str()).collect();
    if assets.len() > 5 {
        shown.push("…");
    }
    shown.join(", ")
}

/// A host name is the lab's when it is one of the seeds or under one.
fn lab_host(name: &str, seeds: &[String]) -> bool {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    seeds.iter().any(|s| name == *s || name.ends_with(&format!(".{s}")))
}

/// The confirmed assets of the billed kinds.
async fn confirmed(api: &dyn Api, base: &str) -> Result<Vec<Value>, String> {
    let filter = format!("state = {}", quoted("confirmed"));
    Ok(api.list(&data_url(base, "/assets", &format!("filter={}&maxpagesize=100", encode(&filter)))).await?.into_iter().filter(|a| BILLED_KINDS.contains(&text(a, "/kind").as_str())).collect())
}

/// Splits confirmed assets into the lab's hosts (with their addresses) and
/// what is not the lab's: the domain itself, other hosts, other addresses.
fn split(assets: &[Value], seeds: &[String]) -> (Vec<Value>, Vec<Asset>) {
    let hosts: Vec<Value> = assets.iter().filter(|a| text(a, "/kind") == "host" && lab_host(&text(a, "/name"), seeds)).cloned().collect();
    let addresses: Vec<String> = hosts
        .iter()
        .flat_map(|h| h.pointer("/asset/ipAddresses").and_then(Value::as_array).cloned().unwrap_or_default())
        .map(|ip| text(&ip, "/value"))
        .filter(|ip| !ip.is_empty())
        .collect();
    let aside = assets
        .iter()
        .filter(|a| match text(a, "/kind").as_str() {
            "host" => !lab_host(&text(a, "/name"), seeds),
            "ipAddress" => !addresses.contains(&text(a, "/name")),
            _ => true,
        })
        .map(|a| Asset { kind: text(a, "/kind"), name: text(a, "/name") })
        .collect();
    (hosts, aside)
}

async fn outside_lab(api: &dyn Api, base: &str, seeds: &[String]) -> Result<Vec<Asset>, String> {
    Ok(split(&confirmed(api, base).await?, seeds).1)
}

/// How often, and how long, the app asks for the outcome of the tasks.
const TASK_POLLS: u32 = 12;
const TASK_POLL: std::time::Duration = std::time::Duration::from_millis(if cfg!(test) { 1 } else { 5000 });

/// Dismisses each asset, so EASM no longer bills it. A discovery does not
/// confirm a dismissed asset again.
///
/// EASM answers with a task and does the work after it: a task that failed is
/// an error here, and one still running after [`TASK_POLLS`] looks at them all is left to it.
/// True when every task finished.
async fn set_aside(api: &dyn Api, base: &str, assets: &[Asset]) -> Result<bool, String> {
    let mut tasks = vec![];
    for asset in assets {
        let filter = format!("kind = {} AND name = {}", quoted(&asset.kind), quoted(&asset.name));
        let task = api
            .call(Method::Post, &data_url(base, "/assets", &format!("filter={}", encode(&filter))), Some(json!({ "state": "dismissed" })))
            .await
            .map_err(|e| format!("Could not set aside {} in EASM: {e}", asset.name))?;
        tasks.push((asset, task));
    }
    let mut finished = true;
    let mut looks = TASK_POLLS;
    for (asset, mut task) in tasks {
        let id = text(&task, "/id");
        while looks > 0 && !id.is_empty() && matches!(text(&task, "/state").as_str(), "pending" | "running" | "paused") {
            looks -= 1;
            tokio::time::sleep(TASK_POLL).await;
            // A read that fails says nothing about the work: the next look at the assets does.
            task = api.get(&data_url(base, &format!("/tasks/{}", encode(&id)), "")).await.unwrap_or_default();
        }
        match text(&task, "/state").as_str() {
            "failed" | "incomplete" => {
                let why = text(&task, "/reason");
                return Err(if why.is_empty() {
                    format!("EASM did not set aside {}. Try again in a few minutes.", asset.name)
                } else {
                    format!("EASM did not set aside {} ({why}). Try again in a few minutes.", asset.name)
                });
            }
            "complete" | "warning" => {}
            _ => finished = false,
        }
    }
    Ok(finished)
}

/// Sets aside what EASM confirmed that is not the lab's (the panel's button).
pub async fn set_aside_outside(api: &dyn Api, lab: &LabContext, endpoint: &str) -> Result<usize, String> {
    let base = data_base(lab, endpoint);
    let aside = outside_lab(api, &base, &seeds(&lab.options)).await?;
    set_aside(api, &base, &aside).await?;
    Ok(aside.len())
}

// ---------------------------------------------------------------- summary

/// What EASM knows about the lab now, for the window.
#[derive(Clone, Debug, Default, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Discovery {
    /// pending, running, completed or failed; empty when it never ran.
    pub state: String,
    pub submitted: String,
    pub completed: String,
    /// The lab's host names EASM confirmed, with the addresses it saw.
    pub hosts: Vec<FoundHost>,
    /// Confirmed but not the lab's: billed until set aside.
    pub outside: Vec<Asset>,
    /// What EASM bills today (its billable-assets report), when it says.
    pub billable: Option<u64>,
}

#[derive(Clone, Debug, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundHost {
    pub name: String,
    pub addresses: Vec<String>,
    pub first_seen: String,
}

/// What the discovery step says while nothing is left to change. What EASM
/// confirmed and bills is read when Web app attack and defense asks.
fn evidence(finished: bool) -> String {
    if finished {
        "Discovery finished: Web app attack and defense shows what EASM found.".into()
    } else {
        "Discovery is running. EASM can take a few hours: Web app attack and defense shows what it found.".into()
    }
}

/// The runs of one of the lab's discovery groups.
async fn runs(api: &dyn Api, base: &str, group: &str) -> Result<Vec<Value>, ApiError> {
    match api.list(&data_url(base, &format!("/discoGroups/{group}/runs"), "")).await {
        // Not made yet.
        Err(ApiError::NotFound(_)) => Ok(Vec::new()),
        runs => runs,
    }
}

/// The whole picture for Web app attack and defense: the latest run, the
/// lab's hosts EASM confirmed, what is not the lab's, and what EASM bills.
/// Reads only.
pub async fn discovery(api: &dyn Api, lab: &LabContext, endpoint: &str) -> Result<Discovery, String> {
    let base = data_base(lab, endpoint);
    let mut discovery = Discovery::default();
    let mut runs = runs(api, &base, &group_name(&lab.lab_id)).await?;
    if super::targets::chosen(&lab.options) {
        runs.extend(self::runs(api, &base, &targets_group_name(&lab.lab_id)).await?);
    }
    if let Some(run) = latest_run(&runs) {
        discovery.state = text(run, "/state");
        discovery.submitted = text(run, "/submittedDate");
        discovery.completed = text(run, "/completedDate");
    }
    let seeds = seeds(&lab.options);
    let (hosts, outside) = split(&confirmed(api, &base).await?, &seeds);
    discovery.hosts = hosts
        .iter()
        .map(|h| FoundHost {
            name: text(h, "/name").to_ascii_lowercase(),
            addresses: h.pointer("/asset/ipAddresses").and_then(Value::as_array).into_iter().flatten().map(|ip| text(ip, "/value")).filter(|ip| !ip.is_empty()).collect(),
            first_seen: text(h, "/createdDate"),
        })
        .collect();
    discovery.outside = outside;
    discovery.billable = api
        .call(Method::Post, &data_url(&base, "/reports/assets:getBillable", ""), None)
        .await
        .ok()
        .and_then(|report| report.get("assetSummaries").and_then(Value::as_array).and_then(|s| s.iter().max_by_key(|d| text(d, "/date")).cloned()))
        .and_then(|day| day.get("total").and_then(Value::as_u64));
    Ok(discovery)
}

/// The data plane's address, for the window's reads: none while the
/// workspace is not made.
pub async fn lab_endpoint(api: &dyn Api, lab: &LabContext, recorded: Option<String>) -> Result<Option<String>, String> {
    endpoint(api, lab, recorded).await
}

/// ARM has the workspace; Dehydrate deletes it like any lab resource.
pub fn is_easm(url: &str) -> bool {
    url.starts_with(ARM) && url.to_ascii_lowercase().contains("/microsoft.easm/")
}
