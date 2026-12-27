//! Active Directory and Defender for Identity (lab option, 1.0.40): a small
//! on-premises style domain in Azure, watched by Defender for Identity, so
//! Perception's playbooks get identity alerts, identity posture findings and
//! identity attack paths to work on.
//!
//! Four steps, all behind the Lab options choice "Active Directory and
//! Defender for Identity", last in the catalog so their long waits hold up
//! nothing else:
//! - `identity-servers`: resource group rg-me7lab-<id>-identity with a private
//!   network (10.80.0.0/24, nothing reaches it from the internet), a domain
//!   controller and a member server, both Windows Server 2025. Defender for
//!   Servers Plan 1 on the two servers when the subscription has no plan.
//!   Dehydrate and Save cost delete the group; Remove Active Directory
//!   (Dehydrate page, `identity-remove`) deletes it alone.
//! - `identity-domain`: the forest me7lab-<id>.internal, the lab's users, the
//!   auditing Defender for Identity reads, the member server joined, and a
//!   few weak spots set up wrong on purpose (Reset the scenario sets them up
//!   again).
//! - `identity-sensor`: both servers onboarded to Defender for Endpoint, and
//!   Defender for Identity's sensor v3 running on the domain controller.
//! - `identity-signals`: identity reconnaissance and sign-in attempts from the
//!   member server as the lab employee. Send the signals again sends a new set.
//!
//! Everything on the servers runs through managed Run Command. Every password
//! is random and used once: the servers' admin password, the join account's
//! and the employee's are made by the app, sent as protected values and
//! forgotten; the others are made on the domain controller and kept nowhere.

use super::OrNoted;
use super::answers::text;
use super::arm::{Group, GROUP_API};
use super::deployment::{self, no_room, said_by_azure};
use super::journal::{Change, Journal, StepState};
use super::steps::{random_password, usable_size, VmSize};
use super::vm_agents::{RunInput, VmAgents};
use super::{Inspection, LabOptions, Reversibility, Step, StepCtx, StepInfo, StepMode, NEEDS_PORTAL};
use crate::api::{ApiError, Method, ARM, GRAPH};
use async_trait::async_trait;
use serde::Serialize;
use serde_json::{json, Value};
use std::time::Duration;

pub const TEMPLATE: &str = include_str!("../../templates/identity-lab.json");

/// The PowerShell the app runs on the servers.
pub mod scripts {
    pub const PROMOTE: &str = include_str!("../../templates/identity/promote.ps1");
    pub const READY: &str = include_str!("../../templates/identity/ready.ps1");
    pub const DIRECTORY: &str = include_str!("../../templates/identity/directory.ps1");
    pub const WEAKNESSES: &str = include_str!("../../templates/identity/weaknesses.ps1");
    pub const JOIN: &str = include_str!("../../templates/identity/join.ps1");
    pub const PASSWORD: &str = include_str!("../../templates/identity/password.ps1");
    pub const MDE_STATE: &str = include_str!("../../templates/identity/mde-state.ps1");
    pub const MDE_ONBOARD: &str = include_str!("../../templates/identity/mde-onboard.ps1");
    pub const SIGNALS: &str = include_str!("../../templates/identity/signals.ps1");
}

pub const SERVERS_STEP: &str = "identity-servers";
pub const DOMAIN_STEP: &str = "identity-domain";
pub const SENSOR_STEP: &str = "identity-sensor";
pub const SIGNALS_STEP: &str = "identity-signals";
pub const STEPS: [&str; 4] = [SERVERS_STEP, DOMAIN_STEP, SENSOR_STEP, SIGNALS_STEP];
const STAGE: &str = "Defender for Identity";

/// The size each server was built as.
pub const DC_SIZE_KEY: &str = "identityDcSize";
pub const WS_SIZE_KEY: &str = "identityWsSize";
/// The two servers' VM ids when the domain was made on them: a server built
/// again needs the domain step again.
pub const DOMAIN_FOR_KEY: &str = "identityDomainFor";
/// The weak spots the last run set up, comma-separated.
pub const WEAKNESSES_KEY: &str = "identityWeaknesses";
/// Defender for Identity's sensor on the domain controller.
pub const SENSOR_ID_KEY: &str = "identitySensorId";
/// Recorded in place of the sensor's id when Microsoft Graph would not show
/// the sensor and the app saw it run from its activity: Dehydrate looks it
/// up then, or leaves its record to the portal.
pub const SENSOR_SEEN_BY_ACTIVITY: &str = "seen-by-activity";
/// In place of the sensor's id on a computer that removed the domain but
/// never set its sensor up (the lab was built elsewhere): Dehydrate looks
/// the sensor up by the domain controller's name.
pub const SENSOR_BUILT_ELSEWHERE: &str = "built-elsewhere";
/// How Defender for Endpoint reaches the servers: "subscription:<plan>",
/// "servers" (Plan 1 on each) or "onboarded" (the app onboards them).
pub const MDE_KEY: &str = "identityMde";
/// Set once the app ran the onboarding on the servers itself.
pub const MDE_OWN_KEY: &str = "identityMdeOwn";
/// The reminder kept on the lab's record once you turned Defender for
/// Servers on for the whole subscription because the sensor step asked.
pub const PLAN_REMINDER: &str = "Defender for Servers turned on for the subscription";
/// What to do about it, on Dehydrate, Save cost and Remove Active Directory.
pub const PLAN_REMINDER_HINT: &str = "You turned Defender for Servers on for the whole subscription when the lab's Active Directory servers needed it, and it bills every server in the subscription while it is on. If nothing else needs it, turn it off: Azure portal > Microsoft Defender for Cloud > Environment settings > the lab's subscription > Servers: Off.";
/// A cleanup's line for it once the lab's servers are gone, while the plan
/// is on: it costs money, so no result says that nothing billable is left.
pub const PLAN_LEFT_ON: &str = "Left on: you turned Defender for Servers on for the whole subscription when the lab's Active Directory servers needed it, and it bills every server in the subscription while it is on. If nothing else needs it, turn it off: Azure portal > Microsoft Defender for Cloud > Environment settings > the lab's subscription > Servers: Off.";
const PLAN_REMINDER_PORTAL: &str = "https://portal.azure.com/#view/Microsoft_Azure_Security/SecurityMenuBlade/~/EnvironmentSettings";
/// Set by Reset the scenario: the domain step sets the weak spots up again.
pub const RESET: &str = "identityReset";
/// When the identity signals were last sent, what went and what did not.
pub const SIGNALS_AT: &str = "identitySignalsAt";
pub const SIGNALS_SENT: &str = "identitySignals";
pub const SIGNALS_PROBLEMS: &str = "identitySignalProblems";
/// Set by Send the signals again.
pub const SEND_AGAIN: &str = "identitySendAgain";

const VM_API: &str = "api-version=2024-03-01";
const NET_API: &str = "api-version=2023-09-01";
const PRICING_API: &str = "api-version=2024-01-01";
pub const DC_IP: &str = "10.80.0.4";
pub const WS_IP: &str = "10.80.0.5";
/// The decoy account and the lab users the signals try one wrong password for.
pub fn honeytoken(lab_id: &str) -> String {
    super::naming::named(lab_id, "me7lab-honeytoken")
}

/// The employee whose account the signals use.
pub fn employee(lab_id: &str) -> String {
    super::naming::named(lab_id, "me7lab-employee")
}

const SPRAY_USERS: usize = 10;

pub const LEARN_SENSOR: &str = "https://learn.microsoft.com/en-us/defender-for-identity/deploy/activate-sensor";
pub const LEARN_TESTING: &str = "https://learn.microsoft.com/en-us/defender-for-identity/security-testing-best-practices";
/// Defender portal: Settings > Identities (sensors, alert thresholds, entity tags).
pub const SENSORS_PORTAL: &str = "https://security.microsoft.com/settings/identities?tabid=sensor";
pub const THRESHOLDS_PORTAL: &str = "https://security.microsoft.com/settings/identities?tabid=alertThresholds";
pub const TAGS_PORTAL: &str = "https://security.microsoft.com/settings/identities?tabid=entityTags";

/// Each size the servers may take: Windows Server, pay-as-you-go, eastus2,
/// 730 hours (Azure retail 2026-12-18: the Linux price plus US$67.16 for
/// Windows on 2 vCPUs), and whether it takes NVMe disks only.
pub const SIZES: &[(&str, f64, bool)] = &[
    ("Standard_D2als_v6", 125.85, true),
    ("Standard_D2als_v7", 125.85, true),
    ("Standard_D2ls_v6", 132.35, true),
    ("Standard_D2as_v6", 133.44, true),
    ("Standard_D2as_v7", 133.44, true),
    ("Standard_D2s_v3", 137.24, false),
    ("Standard_D2s_v5", 137.24, false),
    ("Standard_D2s_v6", 140.89, true),
    ("Standard_D2ads_v6", 150.38, true),
];
/// The domain controller's sizes in order: 8 GiB first (the sensor may use
/// up to 1.5 GB), then the 4 GiB ones.
const DC_SIZES: &[&str] = &["Standard_D2as_v6", "Standard_D2as_v7", "Standard_D2s_v3", "Standard_D2s_v5", "Standard_D2s_v6", "Standard_D2ads_v6", "Standard_D2als_v6", "Standard_D2als_v7", "Standard_D2ls_v6"];
/// The member server's sizes in order: 4 GiB first.
const WS_SIZES: &[&str] = &["Standard_D2als_v6", "Standard_D2als_v7", "Standard_D2ls_v6", "Standard_D2as_v6", "Standard_D2s_v3", "Standard_D2s_v5"];
/// Two Standard SSD disks of 128 GiB (E10, US$9.60 each).
const DISKS_USD: f64 = 19.20;
/// Defender for Servers on one server a month: Plan 1 (put on each server
/// when the subscription has no plan, or the subscription's Plan 1), and
/// the subscription's Plan 2.
const PLAN_1_USD: f64 = 5.0;
const PLAN_2_USD: f64 = 15.0;
/// With each server's first size and Plan 1 on both: US$288.
pub const MONTHLY_USD: u32 = 288;
/// With each server's dearest size and the subscription's Plan 2: US$337.
/// For the test of the window's prices (src/costs.json).
#[cfg(test)]
pub const MOST_USD: u32 = 337;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The domain controller.
    Dc,
    /// The member server.
    Ws,
}

impl Role {
    pub fn word(self) -> &'static str {
        match self {
            Role::Dc => "dc",
            Role::Ws => "ws",
        }
    }
    pub fn ip(self) -> &'static str {
        match self {
            Role::Dc => DC_IP,
            Role::Ws => WS_IP,
        }
    }
    fn sizes(self) -> &'static [&'static str] {
        match self {
            Role::Dc => DC_SIZES,
            Role::Ws => WS_SIZES,
        }
    }
    pub fn size_key(self) -> &'static str {
        match self {
            Role::Dc => DC_SIZE_KEY,
            Role::Ws => WS_SIZE_KEY,
        }
    }
    /// Set from the start of a server's first build until Azure has it built.
    pub fn unfinished_key(self) -> &'static str {
        match self {
            Role::Dc => "identityDcUnfinished",
            Role::Ws => "identityWsUnfinished",
        }
    }
}

pub fn chosen(options: &LabOptions) -> bool {
    options.identity
}

pub fn rg_name(lab_id: &str) -> String {
    super::naming::named(lab_id, format!("rg-me7lab-{lab_id}-identity"))
}

/// The Azure name of a server.
pub fn vm_name(lab_id: &str, role: Role) -> String {
    super::naming::named(lab_id, format!("vm-me7lab-{lab_id}-{}", role.word()))
}

/// The Windows name of a server: me7dc-MMDD-HHMM or me7ws-MMDD-HHMM, 15
/// characters, as many as Windows allows (e7dc- and e7ws- before 1.0.62).
/// Not the start of the lab desktop's name (me7-MMDD-HHMM): Defender's
/// queries for the desktop match that start.
pub fn computer_name(lab_id: &str, role: Role) -> String {
    if super::dated(lab_id) {
        let me7 = if super::is_me7(lab_id) { "me7" } else { "e7" };
        return format!("{me7}{}-{}", role.word(), super::short_id(lab_id));
    }
    let id: String = lab_id.chars().filter(char::is_ascii_alphanumeric).take(10).collect();
    format!("e7{}-{}", role.word(), id).to_ascii_lowercase()
}

/// The lab's own domain, under .internal (kept for private networks: never on the internet).
pub fn domain_name(lab_id: &str) -> String {
    super::naming::named(lab_id, format!("me7lab-{}.internal", lab_id.to_ascii_lowercase()))
}

/// The domain's NetBIOS name: ME7LAB and the id, at most 15 characters.
pub fn netbios_name(lab_id: &str) -> String {
    if super::dated(lab_id) {
        return super::naming::named(lab_id, format!(r"ME7LAB{}", super::short_id(lab_id).replace('-', "")));
    }
    format!(r"E7LAB{}", lab_id.to_ascii_uppercase()).chars().filter(char::is_ascii_alphanumeric).take(15).collect()
}

/// The OU the lab's users and the member server go in.
pub fn ou_path(lab_id: &str) -> String {
    let dcs: Vec<String> = domain_name(lab_id).split('.').map(|part| format!("DC={part}")).collect();
    format!("OU={},{}", super::naming::named(lab_id, "ME7 Lab"), dcs.join(","))
}

fn spray_users(lab_id: &str) -> String {
    (1..=SPRAY_USERS).map(|n| super::naming::named(lab_id, format!("me7lab-user{n:02}"))).collect::<Vec<_>>().join(",")
}

fn rg_path(ctx: &StepCtx<'_>) -> String {
    group_path(&ctx.lab.subscription_id, &ctx.lab.lab_id)
}

fn group_path(subscription_id: &str, lab_id: &str) -> String {
    format!("{ARM}/subscriptions/{subscription_id}/resourceGroups/{}", rg_name(lab_id))
}

fn rg_url(ctx: &StepCtx<'_>) -> String {
    format!("{}?{GROUP_API}", rg_path(ctx))
}

/// The Active Directory resource group's address, as its journal entry
/// records it.
pub fn group_url(subscription_id: &str, lab_id: &str) -> String {
    format!("{}?{GROUP_API}", group_path(subscription_id, lab_id))
}

/// The Active Directory resource group's name on the lab's record.
pub fn group_label(lab_id: &str) -> String {
    format!("Active Directory resource group {}", rg_name(lab_id))
}

/// A server's ARM address without api-version.
fn vm_url(ctx: &StepCtx<'_>, role: Role) -> String {
    format!("{}/providers/Microsoft.Compute/virtualMachines/{}", rg_path(ctx), vm_name(&ctx.lab.lab_id, role))
}

fn vnet_url(ctx: &StepCtx<'_>) -> String {
    format!("{}/providers/Microsoft.Network/virtualNetworks/{}?{NET_API}", rg_path(ctx), super::naming::named(&ctx.lab.lab_id, format!("vnet-me7lab-{}-identity", ctx.lab.lab_id)))
}

fn deployment_url(ctx: &StepCtx<'_>, role: Role) -> String {
    deployment::url(&rg_path(ctx), &ctx.lab.lab_id, format!("me7lab-identity-{}", role.word()))
}

fn deleting(group: &Value) -> bool {
    text(group, "/properties/provisioningState").eq_ignore_ascii_case("Deleting")
}

/// What a server costs a month as this size.
pub fn server_usd(size: &str) -> f64 {
    SIZES.iter().find(|(name, ..)| name.eq_ignore_ascii_case(size)).map_or(SIZES[3].1, |s| s.1)
}

/// Defender for Servers on one server a month: the subscription's plan
/// ("Plan 1", "Plan 2") when it has one, else Plan 1 on the server.
pub fn plan_usd(subscription_plan: Option<&str>) -> f64 {
    if subscription_plan == Some("Plan 2") { PLAN_2_USD } else { PLAN_1_USD }
}

/// What the option costs a month with the servers as these sizes, and
/// Defender for Servers at `plan_each` on each.
pub fn monthly_usd(dc_size: &str, ws_size: &str, plan_each: f64) -> u32 {
    (server_usd(dc_size) + server_usd(ws_size) + DISKS_USD + 2.0 * plan_each).round() as u32
}

/// What it costs with the sizes on record (each server's first size where none is).
pub fn recorded_usd(journal: &Journal, lab_id: &str) -> Result<u32, String> {
    let dc = journal.output(lab_id, DC_SIZE_KEY)?.unwrap_or_else(|| DC_SIZES[0].into());
    let ws = journal.output(lab_id, WS_SIZE_KEY)?.unwrap_or_else(|| WS_SIZES[0].into());
    // "subscription:Plan 2": the subscription's plan covers the servers.
    let plan = journal.output(lab_id, MDE_KEY)?.and_then(|how| how.strip_prefix("subscription:").map(str::to_owned));
    Ok(monthly_usd(&dc, &ws, plan_usd(plan.as_deref())))
}

/// Azure Policy refused this size (not the image or anything else): the next size may pass.
pub fn size_refused(answer: &str, size: &str) -> bool {
    let lower = answer.to_ascii_lowercase();
    lower.contains("requestdisallowedbypolicy") && (lower.contains(&size.to_ascii_lowercase()) || lower.contains("vmsize") || lower.contains("virtual machine size") || lower.contains("sku"))
}

/// The sizes to try for a server, in order: its own when built already,
/// then its list without the sizes the region does not offer, those closed
/// to the subscription and those the free cores do not hold. Every size of
/// the list when the region's sizes could not be read.
pub fn sizes_to_try(role: Role, existing: Option<VmSize>, skus: Option<&[Value]>, usages: &[Value]) -> Vec<VmSize> {
    let mut sizes: Vec<VmSize> = existing.into_iter().collect();
    for name in role.sizes() {
        if sizes.iter().any(|s| s.name.eq_ignore_ascii_case(name)) {
            continue;
        }
        let nvme = SIZES.iter().find(|(n, ..)| n == name).is_some_and(|s| s.2);
        sizes.extend(match skus {
            Some(skus) => usable_size(name, skus, usages),
            None => Some(VmSize { name: (*name).to_owned(), disk_controller: if nvme { "NVMe" } else { "SCSI" } }),
        });
    }
    sizes
}

/// The template's parameters for one server.
pub fn parameters(lab_id: &str, region: &str, role: Role, size: &VmSize, password: &str, dns: &[String]) -> Value {
    json!({
        "location": { "value": region },
        "labId": { "value": lab_id },
        "vmName": { "value": vm_name(lab_id, role) },
        "computerName": { "value": computer_name(lab_id, role) },
        "role": { "value": role.word() },
        "privateIp": { "value": role.ip() },
        "vmSize": { "value": size.name },
        "diskControllerType": { "value": size.disk_controller },
        "adminPassword": { "value": password },
        "dnsServers": { "value": dns },
    })
}

/// A server as Azure has it, or None.
async fn server(ctx: &StepCtx<'_>, role: Role) -> Result<Option<Value>, String> {
    ctx.api.get_opt(&format!("{}?{VM_API}", vm_url(ctx, role))).await.map_err(|e| e.to_string())
}

/// Whether a server that is there is switched off (by hand, or by the
/// organization's automation). Defender then hears nothing from it, which
/// says nothing about what is set up on it.
async fn switched_off(ctx: &StepCtx<'_>, role: Role) -> Result<bool, String> {
    let view = ctx.api.get_opt(&format!("{}/instanceView?{VM_API}", vm_url(ctx, role))).await?;
    Ok(view.as_ref().and_then(super::steps::power_of).is_some_and(|p| super::steps::is_off(&p)))
}

fn size_of(vm: &Value) -> Option<VmSize> {
    let name = text(vm, "/properties/hardwareProfile/vmSize");
    let nvme = text(vm, "/properties/storageProfile/diskControllerType").eq_ignore_ascii_case("NVMe");
    (!name.is_empty()).then_some(VmSize { name, disk_controller: if nvme { "NVMe" } else { "SCSI" } })
}

/// The two servers' VM ids, when both are built.
/// Which two servers the domain was made on: their VM ids, whatever Azure
/// is doing with them now. A server reads "Updating" for a while after each
/// Run Command and while Defender adds its extension: still the same server.
async fn server_ids(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
    let (dc, ws) = (server(ctx, Role::Dc).await?, server(ctx, Role::Ws).await?);
    let id = |vm: Option<Value>| vm.map(|v| text(&v, "/properties/vmId")).filter(|id| !id.is_empty());
    Ok(match (id(dc), id(ws)) {
        (Some(dc), Some(ws)) => Some(format!("{dc}|{ws}")),
        _ => None,
    })
}

/// The mark the domain step leaves on the domain controller once the domain
/// is made: the member server that joined (its VM id) and the weak spots
/// set up. It lives and dies with the server, so another computer that
/// continues the lab sees the domain as made, and does not make the weak
/// spots again that Perception or you have fixed since.
fn domain_tag(lab_id: &str) -> String {
    super::naming::named(lab_id, "me7lab-domain")
}

fn domain_mark(ws_id: &str, weak: &[String]) -> String {
    format!("{ws_id}|{}", weak.join(","))
}

/// The weak spots set up in the domain made on this domain controller with
/// this member server, when the domain controller carries the mark.
pub fn marked_domain(lab_id: &str, dc: &Value, ws_id: &str) -> Option<Vec<String>> {
    let mark = text(dc, &format!("/tags/{}", domain_tag(lab_id)));
    let (member, weak) = mark.split_once('|')?;
    (!ws_id.is_empty() && member == ws_id).then(|| weak.split(',').filter(|s| !s.is_empty()).map(str::to_owned).collect())
}

/// Leaves the mark. Nothing depends on it on this computer, so a tag Azure
/// refuses is only said.
async fn mark_domain(ctx: &StepCtx<'_>, ws_id: &str, weak: &[String]) {
    let tags = json!({ "operation": "Merge", "properties": { "tags": { (domain_tag(&ctx.lab.lab_id)): domain_mark(ws_id, weak) } } });
    let url = format!("{}/providers/Microsoft.Resources/tags/default?api-version=2021-04-01", vm_url(ctx, Role::Dc));
    if let Err(e) = ctx.api.call(Method::Patch, &url, Some(tags)).await {
        ctx.note(format!("Could not note on {} that its domain is made ({e}). Only another computer that continues this lab would use the note.", vm_name(&ctx.lab.lab_id, Role::Dc)));
    }
}

/// Built: Azure has the server, also while it updates it (a Run Command just
/// ran, or Defender adds its extension). A failed or unfinished build is not.
fn built(vm: &Value) -> bool {
    matches!(text(vm, "/properties/provisioningState").as_str(), "Succeeded" | "Updating") && !text(vm, "/properties/vmId").is_empty()
}

/// Both servers running with their Azure agent ready.
async fn both_running(ctx: &StepCtx<'_>) -> Result<(), String> {
    for role in [Role::Dc, Role::Ws] {
        let vm = vm_name(&ctx.lab.lab_id, role);
        VmAgents::ensure_running_at(ctx, &vm_url(ctx, role), &vm, format!("{vm} is stopped. Starting it.")).await?;
    }
    Ok(())
}

/// Runs a script on a server.
async fn run(ctx: &StepCtx<'_>, role: Role, what: &str, script: &str, input: &RunInput<'_>, minutes: u64) -> Result<String, String> {
    let vm = vm_name(&ctx.lab.lab_id, role);
    VmAgents::run_with(ctx, &vm_url(ctx, role), &vm, what, script, input, Duration::from_secs(minutes * 60), "Choose Continue hydrating: the app picks up what is already done.").await
}

/// The value of a NAME=value line the scripts print.
pub fn said(output: &str, name: &str) -> Option<String> {
    output.lines().filter_map(|line| line.trim().strip_prefix(name)?.strip_prefix('=')).map(|v| v.trim().to_owned()).next_back()
}

fn said_all(output: &str, name: &str) -> Vec<String> {
    output.lines().filter_map(|line| line.trim().strip_prefix(name)?.strip_prefix('=')).map(|v| v.trim().to_owned()).collect()
}

/// Waits, shorter under test.
mod timing {
    use std::time::Duration;
    #[cfg(not(test))]
    pub const POLL: Duration = Duration::from_secs(20);
    #[cfg(test)]
    pub const POLL: Duration = Duration::from_millis(1);
    /// Between two looks at Defender for Endpoint or Defender for Identity.
    #[cfg(not(test))]
    pub const WATCH: Duration = Duration::from_secs(60);
    #[cfg(test)]
    pub const WATCH: Duration = Duration::from_millis(1);
    /// A minute of the waits below, counted on the clock: a look at a
    /// server takes a Run Command of its own, so passes are not minutes.
    #[cfg(not(test))]
    pub const MINUTE: Duration = Duration::from_secs(60);
    #[cfg(test)]
    pub const MINUTE: Duration = Duration::from_millis(40);

    /// Whole minutes since `started`.
    pub fn minutes(started: tokio::time::Instant) -> u32 {
        u32::try_from(started.elapsed().as_millis() / MINUTE.as_millis()).unwrap_or(u32::MAX)
    }
}

// ---------------------------------------------------------------- servers

pub struct IdentityServers;

impl IdentityServers {
    /// Whether the lab's Active Directory is in Azure while its option is
    /// off: on this computer's record, or built from another computer.
    async fn still_there(ctx: &StepCtx<'_>) -> Result<bool, String> {
        let group = rg_url(ctx);
        Ok(ctx.recorded(&group)? || ctx.api.get_opt(&group).await?.is_some_and(|g| !deleting(&g) && super::naming::lab_of(&g) == ctx.lab.lab_id))
    }

    fn lines(ctx: &StepCtx<'_>, first: Option<(&str, &str)>, plan: Option<&str>) -> Vec<String> {
        let id = &ctx.lab.lab_id;
        let region = &ctx.lab.options.region;
        let cost = match first {
            None => format!("Azure has none of the server sizes the lab's domain uses open to this subscription in {region}, so the build would fail: choose another region in Lab options, or turn Active Directory and Defender for Identity off"),
            Some((dc, ws)) => format!("Cost: about US${} a month while the lab runs (both servers run around the clock, with Defender for Servers on each); Save cost and Dehydrate remove them", monthly_usd(dc, ws, plan_usd(plan))),
        };
        vec![
            format!("Make resource group {} in {region} with a private network (10.80.0.0/24) that nothing on the internet reaches; Dehydrate deletes it with everything in it", rg_name(id)),
            format!(
                "Build domain controller {} ({}, {DC_IP}) and member server {} ({}, {WS_IP}), both Windows Server 2025 Datacenter: Azure Edition, with no public address: the app works on them through Azure Run Command",
                vm_name(id, Role::Dc),
                computer_name(id, Role::Dc),
                vm_name(id, Role::Ws),
                computer_name(id, Role::Ws)
            ),
            if let Some(plan) = plan {
                format!("Defender for Servers {plan} is on for the subscription already: Defender for Endpoint covers both servers through it")
            } else {
                "Turn on Defender for Servers Plan 1 on the two servers only (not on the subscription), so Defender for Endpoint covers them".into()
            },
            cost,
        ]
    }

    /// The region's sizes and the free cores, for the plan and the build.
    async fn region_sizes(ctx: &StepCtx<'_>, role: Role, vm: Option<&Value>) -> Vec<VmSize> {
        let (subscription, region) = (&ctx.lab.subscription_id, &ctx.lab.options.region);
        let skus = ctx.api.list(&format!("{ARM}/subscriptions/{subscription}/providers/Microsoft.Compute/skus?api-version=2021-07-01&$filter=location%20eq%20'{region}'")).await.or_noted(&ctx.lab.lab_id, ctx.step_id, r"the region's VM sizes; the usual sizes are tried").filter(|s| !s.is_empty());
        let usages = match skus {
            Some(_) => ctx.api.list(&format!("{ARM}/subscriptions/{subscription}/providers/Microsoft.Compute/locations/{region}/usages?api-version=2023-07-01")).await.or_noted(&ctx.lab.lab_id, ctx.step_id, r"the subscription's free cores; Azure says if there are too few").unwrap_or_default(),
            None => Vec::new(),
        };
        sizes_to_try(role, vm.and_then(size_of), skus.as_deref(), &usages)
    }

    async fn plan_lines(ctx: &StepCtx<'_>) -> Vec<String> {
        let dc = Self::region_sizes(ctx, Role::Dc, None).await;
        let ws = Self::region_sizes(ctx, Role::Ws, None).await;
        let first = match (dc.first(), ws.first()) {
            (Some(dc), Some(ws)) => Some((dc.name.clone(), ws.name.clone())),
            _ => None,
        };
        let plan = subscription_plan(ctx).await.or_noted(&ctx.lab.lab_id, ctx.step_id, r"the subscription's Defender for Servers plan; the plan is shown as if it were off").flatten();
        Self::lines(ctx, first.as_ref().map(|(d, w)| (d.as_str(), w.as_str())), plan.as_deref())
    }

    /// Azure has the server built: its size goes on record.
    fn finished(ctx: &StepCtx<'_>, role: Role, size: Option<&str>) -> Result<(), String> {
        if let Some(size) = size {
            ctx.set_output(role.size_key(), size)?;
        }
        ctx.journal.delete_output(&ctx.lab.lab_id, role.unfinished_key())
    }

    /// Removes a server whose first build Azure had no room for: it would
    /// keep its size, so no other could be tried. Its disk and network card
    /// go with it. Never one that was built before: its last start may have
    /// failed the same way, and its disk holds the domain.
    async fn remove_unbuilt(ctx: &StepCtx<'_>, role: Role) -> Result<(), String> {
        if ctx.output(role.unfinished_key())?.is_none() {
            return Ok(());
        }
        // The tag: another computer finished it and made the domain on it.
        let unbuilt = |vm: Value| text(&vm, "/properties/provisioningState") == "Failed" && text(&vm, &format!("/tags/{}", domain_tag(&ctx.lab.lab_id))).is_empty();
        if !server(ctx, role).await?.is_some_and(unbuilt) {
            return Ok(());
        }
        let url = vm_url(ctx, role);
        let vm = vm_name(&ctx.lab.lab_id, role);
        ctx.note(format!("Removing {vm}, which Azure never got running, before building it again."));
        ctx.api.delete(&format!("{url}?forceDeletion=true&{VM_API}")).await?;
        let started = tokio::time::Instant::now();
        while server(ctx, role).await?.is_some() {
            if started.elapsed() > Duration::from_secs(15 * 60) {
                return Err(format!("{vm} is still being deleted after 15 minutes. Choose Continue hydrating later."));
            }
            super::stop::pause(&ctx.lab.lab_id, timing::POLL).await?;
        }
        Ok(())
    }

    /// Builds one server unless Azure has it built: each size in turn until
    /// Azure has room for one and its policy allows it.
    async fn build(ctx: &StepCtx<'_>, role: Role, dns: &[String]) -> Result<String, String> {
        let id = &ctx.lab.lab_id;
        let region = &ctx.lab.options.region;
        let vm = vm_name(id, role);
        let existing = server(ctx, role).await?;
        if let Some(found) = existing.as_ref().filter(|v| built(v)) {
            Self::finished(ctx, role, size_of(found).map(|s| s.name).as_deref())?;
            return Ok(format!("{vm} is built."));
        }
        let url = deployment_url(ctx, role);
        // A deployment an earlier run started: see how it ends first.
        if deployment::is_running(ctx, &url).await? && deployment::ended(ctx, &url, &vm).await?.is_ok() {
            if let Some(found) = server(ctx, role).await?.filter(built) {
                Self::finished(ctx, role, size_of(&found).map(|s| s.name).as_deref())?;
                return Ok(format!("{vm} is built."));
            }
        }
        let template = deployment::template(id, TEMPLATE)?;
        let sizes = Self::region_sizes(ctx, role, existing.as_ref()).await;
        if sizes.is_empty() {
            return Err(format!("Azure has none of the server sizes the lab's domain uses open to this subscription in {region}. Choose another region in Lab options, or turn Active Directory and Defender for Identity off."));
        }
        if existing.is_none() {
            ctx.set_output(role.unfinished_key(), "yes")?;
        }
        // A server that was there before this version built one keeps its size,
        // and only the person knows whether it ever ran.
        let kept = existing.is_some() && ctx.output(role.unfinished_key())?.is_none();
        let mut last = String::new();
        for (n, size) in sizes.iter().enumerate() {
            ctx.note(format!("Starting the Azure deployment of {vm} ({}).", size.name));
            // Random, for this deployment only: nothing signs in with it.
            let password = random_password();
            crate::activitylog::hide(&password);
            match deployment::run(ctx, &url, &template, parameters(id, region, role, size, &password, dns), &vm).await? {
                Ok(_) => {
                    Self::finished(ctx, role, Some(&size.name))?;
                    return Ok(format!("Built {vm} as {}.", size.name));
                }
                Err((code, message)) => {
                    let answer = format!("{code} {message}");
                    if !no_room(&answer) && !size_refused(&answer, &size.name) {
                        // Azure's answer as it is shown, between the app's own sentences.
                        let said = said_by_azure(&message);
                        if let Some(mfa) = super::mfa_refusal(&answer) {
                            return Err([mfa, &said].join(" "));
                        }
                        if answer.contains("RequestDisallowedByPolicy") {
                            return Err(["An Azure Policy on this subscription refuses a resource of the lab's domain.".to_owned(), said, "Ask whoever manages the subscription's policies which one, or turn Active Directory and Defender for Identity off in Lab options.".to_owned()].join(" "));
                        }
                        return Err([format!("The deployment of {vm} failed."), said, "Choose Continue hydrating to try again.".to_owned()].join(" "));
                    }
                    last = message;
                    Self::remove_unbuilt(ctx, role).await?;
                    if let Some(next) = sizes.get(n + 1) {
                        ctx.note(format!("Azure has no room for {} or its policy refuses it for this subscription in {region}; trying {}.", size.name, next.name));
                    }
                }
            }
        }
        let mut said = vec![
            format!("Azure had no room for, or its policy refused, each of the {} sizes {vm} tries in {region}.", sizes.len()),
            "Azure said last:".to_owned(),
            said_by_azure(&last),
            "Try again later with Continue hydrating, choose another region in Lab options, or turn Active Directory and Defender for Identity off.".to_owned(),
        ];
        if kept {
            said.push(format!("If {vm} never ran, choose Remove Active Directory on the Dehydrate page, then turn the option on again in Lab options and choose Continue hydrating: the app builds it new, in a size Azure has room for."));
        }
        Err(said.join(" "))
    }

    /// Defender for Servers for the two servers: the subscription's plan when
    /// it is on, else Plan 1 on each server (it goes with the server).
    async fn servers_plan(ctx: &StepCtx<'_>) -> Result<String, String> {
        if let Some(plan) = subscription_plan(ctx).await? {
            ctx.set_output(MDE_KEY, &format!("subscription:{plan}"))?;
            return Ok(format!("Defender for Servers {plan} is on for the subscription: Defender for Endpoint covers both servers through it."));
        }
        // Each server is asked: a refusal on one does not hide that the other has the plan, and pays for it.
        let (mut on, mut refused) = (Vec::new(), Vec::new());
        for role in [Role::Dc, Role::Ws] {
            let name = vm_name(&ctx.lab.lab_id, role);
            let url = format!("{}/providers/Microsoft.Security/pricings/virtualMachines?{PRICING_API}", vm_url(ctx, role));
            let has = ctx.api.get_opt(&url).await.or_noted(&ctx.lab.lab_id, ctx.step_id, r"the server's Defender for Servers plan; it is turned on again").flatten().is_some_and(|p| text(&p, "/properties/pricingTier") == "Standard");
            if has {
                on.push(name);
                continue;
            }
            match ctx.api.call(Method::Put, &url, Some(json!({ "properties": { "pricingTier": "Standard", "subPlan": "P1" } }))).await {
                Ok(_) => on.push(name),
                Err(e) => {
                    crate::activitylog::write(&ctx.lab.lab_id, "error", SERVERS_STEP, &format!("Defender for Servers Plan 1 on {name}: {e}"));
                    refused.push(name);
                }
            }
        }
        if refused.is_empty() {
            ctx.set_output(MDE_KEY, "servers")?;
            return Ok("Turned on Defender for Servers Plan 1 on the two servers: Defender for Endpoint covers them.".into());
        }
        ctx.set_output(MDE_KEY, "onboarded")?;
        Ok(match on.first() {
            None => "Defender for Servers Plan 1 could not be turned on for the servers, so the app onboards them to Defender for Endpoint itself (step 'Watch the domain with Defender for Identity').".into(),
            Some(has) => format!(
                "Defender for Servers Plan 1 is on for {has} (it bills until that server is removed) but could not be turned on for {}, so the app onboards the servers to Defender for Endpoint itself (step 'Watch the domain with Defender for Identity').",
                refused.join(" and ")
            ),
        })
    }
}

/// Server names as one value of a note: a plain list. The window shows a
/// note in the user's language around its values, where an "and" between
/// two names would stay in English.
pub(crate) fn listed(names: &[String]) -> String {
    names.join(", ")
}

/// Defender for Servers on the subscription: its plan (P1 or P2), or None when off.
/// Whether Defender for Cloud's answer means that there is no onboarding
/// package to use: it is not there (404), or Microsoft refused to give it
/// (a 4xx that is not a sign-in that ran out, a timeout or throttling).
fn no_package(error: &ApiError) -> bool {
    matches!(error, ApiError::NotFound(_)) || error.status().is_some_and(|status| (400..500).contains(&status) && ![401, 408, 429].contains(&status))
}

async fn subscription_plan(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
    let url = super::scenarios::plan_url(&ctx.lab.subscription_id, "VirtualMachines");
    let pricing = ctx.api.get_opt(&url).await?;
    Ok(pricing.filter(|p| text(p, "/properties/pricingTier") == "Standard").map(|p| match text(&p, "/properties/subPlan").as_str() {
        "" => "Plan 2".to_owned(),
        "P1" => "Plan 1".to_owned(),
        "P2" => "Plan 2".to_owned(),
        other => other.to_owned(),
    }))
}

#[async_trait]
impl Step for IdentityServers {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: SERVERS_STEP, stage: STAGE, title: "Build the domain controller and the member server",
            why: "Defender for Identity watches Active Directory domain controllers, which an Entra-only tenant does not have. This builds a small domain of its own for the lab, in its own resource group: a domain controller and a member server, both Windows Server 2025, on a private network nothing on the internet reaches. Defender for Servers covers both, so Defender for Endpoint sees what runs on them.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/defender-for-identity/deploy/deploy-sensor-v3",
            portal_url: None,
            depends_on: &["resource-group"], est_monthly_usd: MONTHLY_USD,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(&ctx.lab.options) {
            return Ok(Inspection::Done {
                evidence: if Self::still_there(ctx).await? {
                    "Not chosen in Lab options. The lab's Active Directory from an earlier run is still in the lab and costs money: Remove Active Directory on the Dehydrate page removes it, or choose the option again to use it.".into()
                } else {
                    super::arm::NOT_CHOSEN.into()
                },
            });
        }
        let id = &ctx.lab.lab_id;
        match ctx.api.get_opt(&rg_url(ctx)).await? {
            None => return Ok(Inspection::Needed { changes: Self::plan_lines(ctx).await }),
            Some(group) if deleting(&group) => {
                return Ok(Inspection::Needed { changes: vec![format!("Wait for Azure to finish deleting resource group {}, then build the servers again", rg_name(id))] });
            }
            Some(_) => {}
        }
        let (dc, ws) = (server(ctx, Role::Dc).await?, server(ctx, Role::Ws).await?);
        let (Some(dc), Some(ws)) = (dc.filter(built), ws.filter(built)) else {
            return Ok(Inspection::Needed { changes: Self::plan_lines(ctx).await });
        };
        let plan_on = subscription_plan(ctx).await?.is_some();
        if !plan_on && ctx.output(MDE_KEY)?.as_deref() != Some("onboarded") {
            for role in [Role::Dc, Role::Ws] {
                let url = format!("{}/providers/Microsoft.Security/pricings/virtualMachines?{PRICING_API}", vm_url(ctx, role));
                let on = ctx.get_opt_registered(&url).await?.is_some_and(|p| text(&p, "/properties/pricingTier") == "Standard");
                if !on {
                    return Ok(Inspection::Needed { changes: vec!["Turn on Defender for Servers Plan 1 on the two servers only (not on the subscription), so Defender for Endpoint covers them".into()] });
                }
            }
        }
        let size = |vm: &Value| size_of(vm).map(|s| s.name).unwrap_or_default();
        Ok(Inspection::Done {
            evidence: format!(
                "Domain controller {} ({}, {DC_IP}) and member server {} ({}, {WS_IP}) run in {}.",
                vm_name(id, Role::Dc),
                size(&dc),
                vm_name(id, Role::Ws),
                size(&ws),
                rg_name(id)
            ),
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let id = ctx.lab.lab_id.clone();
        for namespace in ["Microsoft.Compute", "Microsoft.Network", "Microsoft.Security"] {
            super::arm::register_provider(ctx, namespace).await?;
        }
        let group = Group {
            name: rg_name(&id), url: rg_url(ctx), label: group_label(&id),
            tags: json!({ (super::naming::tag(&id)): id, (super::naming::named(&id, "me7lab-identity")): "lab", "managed-by": super::naming::named(&id, "Microsoft ME7 Lab Hydrator") }),
        };
        if !group.found(ctx).await? {
            // A new group: nothing of the servers before it is kept.
            for key in [DOMAIN_FOR_KEY, DC_SIZE_KEY, WS_SIZE_KEY, WEAKNESSES_KEY, MDE_KEY, MDE_OWN_KEY] {
                ctx.journal.delete_output(&id, key)?;
            }
            group.make(ctx).await?;
        }
        // The subscription's own Defender for Servers plan decides the price:
        // on record before the servers are, so the cost shown while they are
        // built is the one shown afterwards.
        if let Ok(Some(plan)) = subscription_plan(ctx).await {
            ctx.set_output(MDE_KEY, &format!("subscription:{plan}"))?;
        }
        // The network's DNS servers as they are now, so a server built again
        // does not take the domain controller's address away from it.
        let dns: Vec<String> = match ctx.api.get_opt(&vnet_url(ctx)).await? {
            Some(vnet) => vnet.pointer("/properties/dhcpOptions/dnsServers").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default(),
            None => Vec::new(),
        };
        let mut said = vec![Self::build(ctx, Role::Dc, &dns).await?, Self::build(ctx, Role::Ws, &dns).await?];
        said.push(Self::servers_plan(ctx).await?);
        both_running(ctx).await?;
        Ok(said.join(" "))
    }

    async fn found_done(&self, ctx: &StepCtx<'_>, _evidence: &str) -> Result<(), String> {
        for role in [Role::Dc, Role::Ws] {
            if let Some(size) = server(ctx, role).await?.as_ref().and_then(size_of) {
                ctx.set_output(role.size_key(), &size.name)?;
            }
        }
        if ctx.output(MDE_KEY)?.is_none() {
            let how = subscription_plan(ctx).await?.map_or_else(|| "servers".to_owned(), |plan| format!("subscription:{plan}"));
            ctx.set_output(MDE_KEY, &how)?;
        }
        Ok(())
    }

    fn inspect_timeout(&self) -> Duration {
        Duration::from_secs(60)
    }
}

// ---------------------------------------------------------------- domain

pub struct IdentityDomain;

impl IdentityDomain {
    /// Makes the forest on the domain controller (restarting it once), and
    /// waits until Active Directory answers.
    async fn forest(ctx: &StepCtx<'_>) -> Result<(), String> {
        let id = &ctx.lab.lab_id;
        let (domain, netbios) = (domain_name(id), netbios_name(id));
        let input = RunInput { parameters: &[("DomainName", &domain), ("NetbiosName", &netbios)], ..Default::default() };
        let promoted = run(ctx, Role::Dc, "Making the domain", scripts::PROMOTE, &input, 30).await?;
        if said(&promoted, "STATE").as_deref() == Some("RESTART") {
            let dc = vm_name(id, Role::Dc);
            VmAgents::restart_at(ctx, &vm_url(ctx, Role::Dc), &dc, format!("Restarting {dc}: it starts again as the domain controller of {domain}.")).await?;
        }
        let ready = RunInput { parameters: &[("DomainName", &domain)], ..Default::default() };
        run(ctx, Role::Dc, "Waiting for Active Directory", scripts::READY, &ready, 20).await?;
        Ok(())
    }

    /// Points the network's DNS at the domain controller.
    async fn dns(ctx: &StepCtx<'_>) -> Result<(), String> {
        let url = vnet_url(ctx);
        let mut vnet = ctx.api.get(&url).await?;
        let now: Vec<String> = vnet.pointer("/properties/dhcpOptions/dnsServers").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default();
        if now == [DC_IP] {
            return Ok(());
        }
        vnet["properties"]["dhcpOptions"] = json!({ "dnsServers": [DC_IP] });
        if let Some(object) = vnet.as_object_mut() {
            object.remove("etag");
        }
        ctx.api.call(Method::Put, &url, Some(vnet)).await?;
        for _ in 0..30 {
            if text(&ctx.api.get(&url).await?, "/properties/provisioningState") == "Succeeded" {
                return Ok(());
            }
            super::stop::pause(&ctx.lab.lab_id, timing::POLL).await?;
        }
        Err("Azure did not finish pointing the lab domain's network at the domain controller. Choose Continue hydrating.".into())
    }

    /// Joins the member server with a join password made for this join.
    async fn join(ctx: &StepCtx<'_>, password: &str) -> Result<(), String> {
        let id = &ctx.lab.lab_id;
        let (domain, netbios, ou) = (domain_name(id), netbios_name(id), ou_path(id));
        let parameters = [("DomainName", domain.as_str()), ("NetbiosName", netbios.as_str()), ("OuPath", ou.as_str())];
        let input = RunInput { parameters: &parameters, secrets: &[("JoinPassword", password)], ..Default::default() };
        let joined = run(ctx, Role::Ws, "Joining the domain", scripts::JOIN, &input, 10).await?;
        if said(&joined, "JOINED").as_deref() == Some("RESTART") {
            let ws = vm_name(id, Role::Ws);
            VmAgents::restart_at(ctx, &vm_url(ctx, Role::Ws), &ws, format!("Restarting {ws}: it starts again as a member of {domain}.")).await?;
            let again = run(ctx, Role::Ws, "Checking the join", scripts::JOIN, &input, 10).await?;
            if !said(&again, "JOINED").is_some_and(|d| d.eq_ignore_ascii_case(&domain)) {
                return Err(format!("{ws} did not come back as a member of {domain}. Choose Continue hydrating to try again."));
            }
        }
        Ok(())
    }

    /// The domain as made on the two servers Azure has now: on this
    /// computer's record, or by the mark another computer left on the
    /// domain controller. None when it is still to make (or to make again:
    /// a server built again is another server).
    async fn made(ctx: &StepCtx<'_>) -> Result<Option<Made>, String> {
        let (dc, ws) = (server(ctx, Role::Dc).await?, server(ctx, Role::Ws).await?);
        let id = |vm: &Option<Value>| vm.as_ref().map(|v| text(v, "/properties/vmId")).filter(|id| !id.is_empty());
        let (Some(dc_id), Some(ws_id)) = (id(&dc), id(&ws)) else { return Ok(None) };
        let ids = format!("{dc_id}|{ws_id}");
        let marked = dc.as_ref().and_then(|dc| marked_domain(&ctx.lab.lab_id, dc, &ws_id));
        let on_record = ctx.output(DOMAIN_FOR_KEY)?.as_deref() == Some(ids.as_str());
        let weak = if on_record {
            ctx.output(WEAKNESSES_KEY)?.map(|w| w.split(',').filter(|s| !s.is_empty()).map(str::to_owned).collect()).unwrap_or_default()
        } else {
            match &marked {
                Some(weak) => weak.clone(),
                None => return Ok(None),
            }
        };
        Ok(Some(Made { ids, ws_id, weak, on_record, marked: marked.is_some() }))
    }

    /// Sets up the weak spots (again), and keeps which ones the run set up.
    async fn weaknesses(ctx: &StepCtx<'_>) -> Result<Vec<String>, String> {
        let id = &ctx.lab.lab_id;
        let (domain, member) = (domain_name(id), computer_name(id, Role::Ws));
        let input = RunInput { parameters: &[("DomainName", &domain), ("MemberComputer", &member)], ..Default::default() };
        let output = run(ctx, Role::Dc, "Setting up the weak spots", scripts::WEAKNESSES, &input, 10).await?;
        let found = said_all(&output, "WEAKNESS");
        ctx.set_output(WEAKNESSES_KEY, &found.join(","))?;
        Ok(found)
    }
}

/// The lab's domain as it stands on the two servers.
struct Made {
    /// The two servers' VM ids, as the record keeps them.
    ids: String,
    ws_id: String,
    /// The weak spots set up.
    weak: Vec<String>,
    /// On this computer's record.
    on_record: bool,
    /// The domain controller carries the mark.
    marked: bool,
}

#[async_trait]
impl Step for IdentityDomain {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: DOMAIN_STEP, stage: STAGE, title: "Make the lab's domain and join the member server",
            why: "Makes the domain controller the first of a new forest for the lab, with its own users, the Windows auditing Defender for Identity reads, and the member server joined. It also sets up a few weak spots on purpose, as a careless team might: an admin whose password never expires, an admin nobody uses, an admin service account with a service principal name, and unconstrained delegation on the member server. Defender for Identity's posture assessments find them. Every password is random and used once.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: "https://learn.microsoft.com/en-us/defender-for-identity/deploy/configure-windows-event-collection",
            portal_url: None,
            depends_on: &[SERVERS_STEP], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(&ctx.lab.options) {
            return Ok(Inspection::Done { evidence: super::arm::NOT_CHOSEN.into() });
        }
        let id = &ctx.lab.lab_id;
        let (domain, dc, ws) = (domain_name(id), computer_name(id, Role::Dc), computer_name(id, Role::Ws));
        if let Some(weak) = Self::made(ctx).await?.map(|made| made.weak) {
            if ctx.output(RESET)?.is_some() {
                return Ok(Inspection::Needed { changes: vec![format!("Set the weak spots of {domain} up wrong again, as they were at first (Reset the scenario)")] });
            }
            let weak = weak.len();
            return Ok(Inspection::Done { evidence: format!("Domain {domain} runs on {dc}, and {ws} is a member. {weak} weak spots are set up for Defender for Identity to find.") });
        }
        Ok(Inspection::Needed {
            changes: vec![
                format!("Make {dc} the domain controller of a new forest, {domain} (NetBIOS {}), and restart it once (about 15 minutes)", netbios_name(id)),
                format!("Add the lab's users and groups in OU {}, and turn on the Windows auditing Defender for Identity reads", super::naming::named(&ctx.lab.lab_id, "ME7 Lab")),
                format!("Join {ws} to the domain with a join account whose password is new for this join, and restart it once"),
                "Set up the weak spots on purpose: an admin whose password never expires, an admin nobody uses, an admin service account with a service principal name, and unconstrained delegation on the member server".into(),
            ],
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let id = ctx.lab.lab_id.clone();
        both_running(ctx).await?;
        Self::forest(ctx).await?;
        // The join account's password: made here for this join, kept nowhere.
        let password = random_password();
        crate::activitylog::hide(&password);
        let domain = domain_name(&id);
        let input = RunInput { parameters: &[("DomainName", &domain)], secrets: &[("JoinPassword", &password)], ..Default::default() };
        run(ctx, Role::Dc, "Adding the lab's users", scripts::DIRECTORY, &input, 15).await?;
        Self::dns(ctx).await?;
        Self::join(ctx, &password).await?;
        let weak = Self::weaknesses(ctx).await?;
        if let Some(ids) = server_ids(ctx).await? {
            ctx.set_output(DOMAIN_FOR_KEY, &ids)?;
            mark_domain(ctx, ids.split_once('|').map_or("", |(_, ws)| ws), &weak).await;
        }
        let reset = ctx.output(RESET)?.is_some();
        ctx.journal.delete_output(&id, RESET)?;
        Ok(if reset {
            format!("The weak spots of {domain} are set up wrong again, as at first: {}. Defender for Identity shows them again within a day.", weak.len())
        } else {
            format!(
                "Made domain {domain} on {}, added the lab's users and auditing, and joined {}. Set up {} weak spots for Defender for Identity to find.",
                computer_name(&id, Role::Dc),
                computer_name(&id, Role::Ws),
                weak.len()
            )
        })
    }

    /// Made on another computer, or before this record was cleared: keep
    /// which servers the domain is on and its weak spots, so later runs and
    /// the scenarios page go by them. Made here before the mark existed:
    /// leave the mark for the next computer.
    async fn found_done(&self, ctx: &StepCtx<'_>, _evidence: &str) -> Result<(), String> {
        if !chosen(&ctx.lab.options) {
            return Ok(());
        }
        let Some(made) = Self::made(ctx).await? else { return Ok(()) };
        if made.on_record {
            if !made.marked {
                mark_domain(ctx, &made.ws_id, &made.weak).await;
            }
        } else {
            ctx.set_output(DOMAIN_FOR_KEY, &made.ids)?;
            ctx.set_output(WEAKNESSES_KEY, &made.weak.join(","))?;
        }
        Ok(())
    }

    fn inspect_timeout(&self) -> Duration {
        Duration::from_secs(60)
    }
}

// ---------------------------------------------------------------- sensor

/// Defender for Identity's sensor on the lab's domain controller, as Graph lists it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SensorState {
    pub id: String,
    /// running, starting, onboarding, stopped...
    pub service: String,
    /// healthy, notHealthyLow, notHealthyMedium, notHealthyHigh.
    pub health: String,
    pub open_issues: i64,
}

/// Whether a sensor Graph lists is the lab domain controller's: its name,
/// and its domain when Graph gives one. Never another domain's.
fn lab_sensor(sensor: &Value, lab_id: &str) -> bool {
    let name = text(sensor, "/displayName").to_ascii_lowercase();
    let computer = computer_name(lab_id, Role::Dc);
    let domain = text(sensor, "/domainName");
    (name == computer || name.starts_with(&format!("{computer}."))) && (domain.is_empty() || domain.eq_ignore_ascii_case(&domain_name(lab_id)))
}

/// The lab domain controller's sensor among those Graph lists: the running
/// one first, else the newest (a domain controller built again may leave
/// its old sensor behind under the same name).
pub fn find_sensor(sensors: &[Value], lab_id: &str) -> Option<SensorState> {
    let mut found: Vec<&Value> = sensors.iter().filter(|s| lab_sensor(s, lab_id)).collect();
    found.sort_by_key(|s| (text(s, "/serviceStatus") == "running", text(s, "/createdDateTime")));
    found.last().map(|s| SensorState {
        id: text(s, "/id"),
        service: text(s, "/serviceStatus"),
        health: text(s, "/healthStatus"),
        open_issues: s.get("openHealthIssuesCount").and_then(Value::as_i64).unwrap_or(0),
    })
}

/// The ids of the lab domain controller's other sensors, which are not running: left by an earlier build.
pub fn stale_sensors(sensors: &[Value], lab_id: &str, current: &str) -> Vec<String> {
    sensors
        .iter()
        .filter(|s| lab_sensor(s, lab_id) && text(s, "/id") != current && text(s, "/serviceStatus") != "running")
        .map(|s| text(s, "/id"))
        .collect()
}

const SENSORS_URL: &str = "/v1.0/security/identities/sensors";
const CANDIDATES_URL: &str = "/v1.0/security/identities/sensorCandidates";
/// What Microsoft asks of a server before it offers it for sensor v3.
const SENSOR_NEEDS: &str = "It needs Windows Server's cumulative update of September 2026 or later: if the server is older, run Windows Update on it.";
const SENSOR_SCOPE: &str = "SecurityIdentitiesSensors.ReadWrite.All";

/// What the app asks you to do when it may not activate or read the sensor.
fn sensor_guide(computer: &str) -> String {
    format!(
        "{NEEDS_PORTAL} The app may not read or activate Defender for Identity's sensors in this tenant yet. Choose Set up this tenant again on Connect (it adds the permission SecurityIdentitiesSensors.ReadWrite.All), then choose Continue hydrating: the app activates the sensor on {computer} and waits until it runs. Or activate it yourself in the Defender portal (Settings > Identities > Sensors, select {computer}, Activate); the app still needs the permission to see that it runs."
    )
}

/// What the app asks you to do when Microsoft Graph refuses the sensor API
/// although the lab app has its permission. Seen live in a demo tenant: 401
/// to every Defender for Identity endpoint, a new token too, while the
/// Defender portal listed the domain controller as ready for activation.
fn api_refused_guide(computer: &str) -> String {
    format!(
        "{NEEDS_PORTAL} Microsoft Graph refuses Defender for Identity's sensor API in this tenant, although the lab app has the permission, so the app cannot activate the sensor itself. Activate it in the Defender portal: Settings > Identities > Sensors, the item \"Domain controller ready for activation\" (or the Activation tab), select {computer} and choose Activate (only {computer}: a domain controller of an earlier lab can still be listed there after its Dehydrate, and is gone). Then choose Check now or Continue hydrating: the app sees that the sensor runs from the activity Defender for Identity records on {computer} (usually within an hour of activating)."
    )
}

/// When Defender for Identity last recorded activity on the lab's domain
/// controller since the domain step made it: its sensor runs. Read with
/// advanced hunting, for tenants whose Graph refuses the sensor API. None
/// when there is none yet, or hunting is not allowed either.
async fn dc_activity(ctx: &StepCtx<'_>) -> Result<Option<String>, String> {
    let dc = computer_name(&ctx.lab.lab_id, Role::Dc);
    // A domain controller built again keeps its name: only activity since
    // this one was made (Azure's creation time of its VM) counts.
    let made = server(ctx, Role::Dc).await?.map(|vm| text(&vm, "/properties/timeCreated")).unwrap_or_default();
    let since = chrono::DateTime::parse_from_rfc3339(&made)
        .map(|t| format!("datetime({})", t.with_timezone(&chrono::Utc).format("%Y-%m-%dT%H:%M:%SZ")))
        .unwrap_or_else(|_| "ago(2d)".into());
    let query = format!(
        "union IdentityQueryEvents, IdentityLogonEvents, IdentityDirectoryEvents
| where Timestamp > {since}
| where DestinationDeviceName startswith \"{dc}\" or DeviceName startswith \"{dc}\"
| summarize Count = count(), Last = max(Timestamp)"
    );
    match ctx.api.call(Method::Post, &format!("{GRAPH}/v1.0/security/runHuntingQuery"), Some(json!({ "Query": query }))).await {
        Ok(result) => {
            let row = result.pointer("/results/0").cloned().unwrap_or_default();
            let count = row.get("Count").and_then(|c| c.as_i64().or_else(|| c.as_str().and_then(|s| s.parse().ok()))).unwrap_or(0);
            Ok((count > 0).then(|| text(&row, "/Last")))
        }
        // Not allowed, or no Defender for Identity tables yet: no activity to go by.
        Err(e) => {
            crate::activitylog::note(&ctx.lab.lab_id, SENSOR_STEP, &format!("Advanced hunting could not look for Defender for Identity activity on {dc}: {e}"));
            Ok(None)
        }
    }
}

/// The sensor as seen through its activity, when Graph will not show it.
fn seen_by_activity() -> SensorState {
    SensorState { id: String::new(), service: "running".into(), health: String::new(), open_issues: 0 }
}

pub struct IdentitySensor;

/// How long Defender for Servers has, from when the servers were built, to
/// onboard them to Defender for Endpoint before the step does it itself, and
/// how long the step waits for that in all, in minutes on the clock. Defender
/// for Servers took about 40 minutes on a new domain controller in the
/// tenant the app was tested in.
const MDE_OWN_AFTER: u32 = 30;
const MDE_WAIT: u32 = 90;
/// How long it waits before it runs the onboarding on a server again, in
/// minutes: the server's Defender service may still be starting.
const MDE_RETRY: u32 = 10;
/// How long it waits for the sensor to run: the first activation in a
/// tenant can take up to an hour.
const SENSOR_WAIT: u32 = 75;

impl IdentitySensor {
    async fn sensors(ctx: &StepCtx<'_>) -> Result<Vec<Value>, ApiError> {
        ctx.api.list(&format!("{GRAPH}{SENSORS_URL}")).await
    }

    /// Whether each server is onboarded to Defender for Endpoint, from the server itself.
    async fn onboarded(ctx: &StepCtx<'_>, role: Role) -> Result<bool, String> {
        let output = run(ctx, role, "Checking Defender for Endpoint", scripts::MDE_STATE, &RunInput::default(), 5).await?;
        Ok(said(&output, "ONBOARDED").as_deref() == Some("1"))
    }

    /// The onboarding package Defender for Cloud keeps for the subscription
    /// (Ok), or why there is none to use (the inner Err): it keeps none, or
    /// refuses to give it. A read that only failed (throttled, timed out, a
    /// server error, a sign-in that ran out) is the outer Err: nothing says
    /// that there is no package, so nothing is asked of the user for it.
    async fn package(ctx: &StepCtx<'_>) -> Result<Result<String, String>, String> {
        let url = format!("{ARM}/subscriptions/{}/providers/Microsoft.Security/mdeOnboardings/default?api-version=2021-10-01-preview", ctx.lab.subscription_id);
        match ctx.api.get(&url).await {
            Ok(found) => Ok(match text(&found, "/properties/onboardingPackageWindows") {
                package if package.is_empty() => Err("Defender for Cloud keeps no Defender for Endpoint onboarding package for this subscription".into()),
                package => Ok(package),
            }),
            // Microsoft's own answer goes to the log: inside the request below it
            // would be cut where the window shows it, and the request with it.
            Err(e) if no_package(&e) => {
                crate::activitylog::write(&ctx.lab.lab_id, "error", SENSOR_STEP, &format!("Reading the subscription's Defender for Endpoint onboarding package: {e}"));
                Ok(Err("Defender for Cloud did not give the subscription's Defender for Endpoint onboarding package".into()))
            }
            Err(e) => Err(e.to_string()),
        }
    }

    /// Onboards a server with the subscription's onboarding package. Whether
    /// it worked shows in the next look at the server.
    async fn onboard(ctx: &StepCtx<'_>, role: Role, package: &str) -> Result<(), String> {
        let vm = vm_name(&ctx.lab.lab_id, role);
        ctx.note(format!("Defender for Servers has not onboarded {vm} yet: onboarding it to Defender for Endpoint with the subscription's onboarding package."));
        let output = run(ctx, role, "Onboarding to Defender for Endpoint", scripts::MDE_ONBOARD, &RunInput { parameters: &[("Package", package)], ..Default::default() }, 10).await?;
        // Exit code 15: the service did not start, as while it is still
        // starting. Microsoft's advice is to run the script again.
        if let Some(code) = said(&output, "SCRIPT") {
            let service = said(&output, "SENSE").unwrap_or_else(|| "Unknown".into());
            ctx.note(format!("The Defender for Endpoint onboarding script on {vm} ended with exit code {code} (service Sense: {service}). The app tries again in {MDE_RETRY} minutes."));
        }
        Ok(())
    }

    /// What the app asks you to do when nothing onboards the servers: no
    /// Defender for Servers plan covers both of them and the app has no package.
    fn onboarding_guide(ctx: &StepCtx<'_>, why: &str) -> String {
        format!(
            "{NEEDS_PORTAL} Nothing onboards the lab's servers to Defender for Endpoint, and Defender for Identity's sensor runs inside it: no Defender for Servers plan covers both {dc} and {ws}, and {why}. Turn on Defender for Servers for the subscription: Azure portal > Microsoft Defender for Cloud > Environment settings > the lab's subscription > Servers: On, Plan 1 (about US${plan:.0} a server a month, for every server in the subscription). Then choose Continue hydrating: the app waits until both servers are onboarded and goes on with the sensor.",
            dc = vm_name(&ctx.lab.lab_id, Role::Dc),
            ws = vm_name(&ctx.lab.lab_id, Role::Ws),
            plan = PLAN_1_USD,
        )
    }

    /// How many minutes ago the newer of the two servers was built, by Azure's
    /// creation time; 0 when Azure does not say.
    async fn built_minutes_ago(ctx: &StepCtx<'_>) -> u32 {
        let mut youngest = u32::MAX;
        for role in [Role::Dc, Role::Ws] {
            let made = server(ctx, role).await.ok().flatten().map(|vm| text(&vm, "/properties/timeCreated")).unwrap_or_default();
            let age = chrono::DateTime::parse_from_rfc3339(&made).map_or(0, |made| chrono::Utc::now().signed_duration_since(made).num_minutes());
            youngest = youngest.min(u32::try_from(age).unwrap_or(0));
        }
        youngest
    }

    /// Waits until both servers are onboarded to Defender for Endpoint.
    async fn endpoint(ctx: &StepCtx<'_>) -> Result<(), String> {
        let started = tokio::time::Instant::now();
        // A run that continues one that onboarded the servers itself does not
        // wait for Defender for Servers all over again.
        let own_before = ctx.output(MDE_OWN_KEY)?.is_some();
        let mut own_at = (own_before || ctx.output(MDE_KEY)?.as_deref() == Some("onboarded")).then_some(0);
        loop {
            let mut left = Vec::new();
            for role in [Role::Dc, Role::Ws] {
                if !Self::onboarded(ctx, role).await? {
                    left.push(role);
                }
            }
            if left.is_empty() {
                return Ok(());
            }
            let minute = timing::minutes(started);
            if minute >= MDE_WAIT {
                break;
            }
            let names: Vec<String> = left.iter().map(|r| vm_name(&ctx.lab.lab_id, *r)).collect();
            // Servers no Defender for Servers plan covers are the app's to onboard.
            let ours = ctx.output(MDE_KEY)?.as_deref() == Some("onboarded");
            // Defender for Servers had the time since the servers were built:
            // most of it passes while the run builds other steps.
            let at = match own_at {
                Some(at) => at,
                None => MDE_OWN_AFTER.saturating_sub(Self::built_minutes_ago(ctx).await),
            };
            own_at = Some(at);
            if minute >= at {
                own_at = Some(minute + MDE_RETRY);
                let package = match Self::package(ctx).await {
                    Ok(package) => package,
                    // The servers are the app's to onboard and the package could
                    // not be read just now: an ordinary failure, tried again by
                    // Continue hydrating. Never a request to turn on a paid plan.
                    Err(failed) if ours => return Err(failed),
                    // A plan covers the servers: its own onboarding is still awaited.
                    Err(failed) => {
                        crate::activitylog::write(&ctx.lab.lab_id, "error", SENSOR_STEP, &format!("Reading the subscription's Defender for Endpoint onboarding package: {failed}"));
                        Err("The subscription's Defender for Endpoint onboarding package could not be read just now".to_owned())
                    }
                };
                match package {
                    Ok(package) => {
                        ctx.set_output(MDE_OWN_KEY, "1")?;
                        for role in &left {
                            Self::onboard(ctx, *role, &package).await?;
                        }
                        continue;
                    }
                    // Whether a plan is on by now must be known before a paid one
                    // is asked for: a failed read ends the step as a failure.
                    Err(why) if ours => match subscription_plan(ctx).await? {
                        // The plan is on for the subscription by now, as the app
                        // asked: Defender for Servers onboards them, and the app waits.
                        Some(plan) => {
                            ctx.set_output(MDE_KEY, &format!("subscription:{plan}"))?;
                            // It was off when the servers were built and bills every
                            // server in the subscription: a reminder for the day the
                            // lab goes, since nothing of the lab's turns it off.
                            // (One from before Remove Active Directory is still the reminder.)
                            if plan_reminders(ctx.journal, &ctx.lab.lab_id)?.is_empty() {
                                ctx.record(Change::Manual { label: PLAN_REMINDER.into(), undo_hint: PLAN_REMINDER_HINT.into(), portal_url: PLAN_REMINDER_PORTAL.into() })?;
                            }
                            ctx.note(format!("Defender for Servers {plan} is on for the subscription now: waiting for it to onboard the servers."));
                        }
                        // Nothing else will onboard them: waiting longer changes nothing.
                        None => {
                            crate::activitylog::write(&ctx.lab.lab_id, "error", SENSOR_STEP, &why);
                            return Err(Self::onboarding_guide(ctx, &why));
                        }
                    },
                    Err(why) => {
                        crate::activitylog::write(&ctx.lab.lab_id, "error", SENSOR_STEP, &why);
                        ctx.note(format!("{why}, so the app cannot onboard {} itself: it keeps waiting for Defender for Servers to do it.", listed(&names)));
                    }
                }
            }
            ctx.note(format!("Waiting for Defender for Endpoint on {} ({minute} min so far, up to {MDE_WAIT})…", listed(&names)));
            // Each look takes a Run Command (about half a minute): look every two minutes.
            super::stop::pause(&ctx.lab.lab_id, timing::WATCH * 2).await?;
        }
        Err(format!(
            "The lab's servers are not onboarded to Defender for Endpoint after {MDE_WAIT} minutes, so Defender for Identity cannot use its sensor on {} yet. Defender for Servers can take longer in a busy tenant: choose Continue hydrating later, and the app picks up where it left off. If it stays like this, look at Microsoft Defender for Cloud > Environment settings > the lab's subscription > Servers in the Azure portal.",
            computer_name(&ctx.lab.lab_id, Role::Dc)
        ))
    }

    /// Graph refuses the sensor API: the sensor runs when Defender for
    /// Identity records activity on the domain controller. Until then, you
    /// activate it in the portal, or first give the app the permission when
    /// it may lack it.
    async fn without_api(ctx: &StepCtx<'_>, computer: &str) -> Result<SensorState, String> {
        if dc_activity(ctx).await?.is_some() {
            Self::seen(ctx)?;
            return Ok(seen_by_activity());
        }
        Err(match ctx.api.has_scope(SENSOR_SCOPE).await {
            Some(true) => api_refused_guide(computer),
            _ => sensor_guide(computer),
        })
    }

    /// Notes that the sensor was seen from its activity, unless its id is known.
    fn seen(ctx: &StepCtx<'_>) -> Result<(), String> {
        if ctx.output(SENSOR_ID_KEY)?.is_none() {
            ctx.set_output(SENSOR_ID_KEY, SENSOR_SEEN_BY_ACTIVITY)?;
        }
        Ok(())
    }

    /// Activates the sensor, if it is not, and waits until it runs.
    async fn sensor(ctx: &StepCtx<'_>) -> Result<SensorState, String> {
        let computer = computer_name(&ctx.lab.lab_id, Role::Dc);
        if ctx.api.has_scope(SENSOR_SCOPE).await == Some(false) {
            return Err(sensor_guide(&computer));
        }
        let mut asked = false;
        // Why the server cannot be activated yet, for the waiting line.
        let mut held_up = String::new();
        let started = tokio::time::Instant::now();
        let mut said_at = 0;
        loop {
            let sensors = match Self::sensors(ctx).await {
                Ok(list) => list,
                Err(ApiError::Permission(_)) => return Self::without_api(ctx, &computer).await,
                Err(e) => return Err(e.to_string()),
            };
            let found = find_sensor(&sensors, &ctx.lab.lab_id);
            let listed = found.is_some();
            if let Some(state) = found {
                ctx.set_output(SENSOR_ID_KEY, &state.id)?;
                if state.service == "running" {
                    for stale in stale_sensors(&sensors, &ctx.lab.lab_id, &state.id) {
                        // An earlier build's sensor: tidy only.
                        let _ = ctx.api.delete(&format!("{GRAPH}{SENSORS_URL}/{stale}")).await;
                    }
                    return Ok(state);
                }
            }
            // Not there, or there and not running: activated once, as soon as
            // Defender for Identity offers the server for it.
            if !asked {
                let candidates = match ctx.api.list(&format!("{GRAPH}{CANDIDATES_URL}")).await {
                    Ok(list) => {
                        held_up = if listed { String::new() } else { format!("Defender for Identity does not offer {computer} for activation yet. {SENSOR_NEEDS}") };
                        list
                    }
                    Err(ApiError::Permission(_)) if !listed => return Self::without_api(ctx, &computer).await,
                    Err(e) => {
                        held_up = format!("Defender for Identity did not say which servers it can activate ({}).", super::errors::readable_message(&e.to_string()).trim_end_matches('.'));
                        vec![]
                    }
                };
                let candidate = candidates.iter().find(|c| {
                    let name = text(c, "/computerDnsName").to_ascii_lowercase();
                    name == computer || name.starts_with(&format!("{computer}."))
                });
                if let Some(candidate) = candidate {
                    match ctx.api.call(Method::Post, &format!("{GRAPH}{CANDIDATES_URL}/activate"), Some(json!({ "serverIds": [text(candidate, "/id")] }))).await {
                        Ok(_) => {
                            asked = true;
                            held_up.clear();
                            ctx.note(format!("Activated Defender for Identity's sensor on {computer}. The first activation in a tenant can take up to an hour to show as running."));
                        }
                        // Listed already: it may be starting by itself.
                        Err(e) if listed => {
                            asked = true;
                            ctx.note(format!("Defender for Identity did not activate the sensor on {computer} ({e}). Waiting for it to start."));
                        }
                        Err(ApiError::Permission(_)) => return Self::without_api(ctx, &computer).await,
                        Err(e) => return Err(e.to_string()),
                    }
                }
            }
            let minute = timing::minutes(started);
            if minute >= SENSOR_WAIT {
                break;
            }
            if minute >= said_at + 5 {
                said_at = minute;
                let waiting = format!("Waiting for Defender for Identity's sensor on {computer} to run ({minute} min so far, up to {SENSOR_WAIT})…");
                ctx.note(if held_up.is_empty() { waiting } else { format!("{waiting} {held_up}") });
            }
            super::stop::pause(&ctx.lab.lab_id, timing::WATCH).await?;
        }
        let late = format!(
            "Defender for Identity's sensor on {computer} is not running after {SENSOR_WAIT} minutes. Check it in the Defender portal (Settings > Identities > Sensors), then choose Continue hydrating: the app picks up where it left off."
        );
        Err(if held_up.is_empty() { late } else { format!("{late} {held_up}") })
    }
}

/// One sentence on the sensor's health.
pub fn health_sentence(computer: &str, state: &SensorState) -> String {
    if state.id.is_empty() {
        return format!("Defender for Identity records activity on {computer}, so its sensor runs. Microsoft Graph does not show the sensor in this tenant: see its health in the Defender portal (Settings > Identities > Sensors).");
    }
    match (state.health.as_str(), state.open_issues) {
        ("healthy", _) | (_, 0) => format!("Defender for Identity's sensor runs on {computer} and is healthy."),
        (_, n) => format!("Defender for Identity's sensor runs on {computer} with {n} open health issues: see Settings > Identities > Health issues in the Defender portal."),
    }
}

/// The sensor set up on a domain controller that is switched off now.
fn off_sentence(lab_id: &str) -> String {
    format!(
        "Defender for Identity's sensor is set up on {}. The server {} is switched off now, so the sensor reports nothing. It reports again a few minutes after you start the server in the Azure portal.",
        computer_name(lab_id, Role::Dc),
        vm_name(lab_id, Role::Dc)
    )
}

#[async_trait]
impl Step for IdentitySensor {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: SENSOR_STEP, stage: STAGE, title: "Watch the domain with Defender for Identity",
            why: "Defender for Identity's sensor v3 runs inside Defender for Endpoint on the domain controller: no separate install. This waits until Defender for Endpoint covers both servers (the app onboards them itself if Defender for Servers is slow), then activates the sensor on the domain controller, unless Defender for Identity has activated it by itself, and waits until it runs. The first activation in a tenant can take up to an hour.",
            mode: StepMode::Wait, reversibility: Reversibility::Reversible,
            learn_url: LEARN_SENSOR,
            portal_url: Some(SENSORS_PORTAL),
            depends_on: &[DOMAIN_STEP], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(&ctx.lab.options) {
            return Ok(Inspection::Done { evidence: super::arm::NOT_CHOSEN.into() });
        }
        let computer = computer_name(&ctx.lab.lab_id, Role::Dc);
        let waiting = vec![
            format!("Wait until Defender for Endpoint covers {computer} and {} (the app onboards them itself when Defender for Servers has not done it {MDE_OWN_AFTER} minutes after they were built)", computer_name(&ctx.lab.lab_id, Role::Ws)),
            format!("Activate Defender for Identity's sensor on {computer} and wait until it runs (the first activation in a tenant can take up to an hour)"),
        ];
        // Not on a domain controller the domain step has not finished with.
        if ctx.journal.step_state(&ctx.lab.lab_id, DOMAIN_STEP)? != StepState::Done {
            return Ok(Inspection::Needed { changes: waiting });
        }
        let built = ctx.journal.step_state(&ctx.lab.lab_id, SENSOR_STEP)? == StepState::Done;
        match Self::sensors(ctx).await {
            Ok(sensors) => match find_sensor(&sensors, &ctx.lab.lab_id) {
                Some(state) if state.service == "running" => Ok(Inspection::Done { evidence: health_sentence(&computer, &state) }),
                // The sensor is on the server and says nothing while the server
                // is off: nothing to set up again, and no reason to start it.
                Some(_) if built && switched_off(ctx, Role::Dc).await? => Ok(Inspection::Done { evidence: off_sentence(&ctx.lab.lab_id) }),
                // Microsoft gives no state for it, as in the minutes after the server starts.
                Some(state) if matches!(state.service.as_str(), "starting" | "unknown") => Ok(Inspection::Unread {
                    why: format!("Defender for Identity does not say yet that its sensor on {computer} runs. After the server starts, that can take a few minutes."),
                    otherwise: waiting,
                }),
                _ => Ok(Inspection::Needed { changes: waiting }),
            },
            // No permission yet, or Graph refuses the API in this tenant: the activity tells.
            Err(ApiError::Permission(_)) => match dc_activity(ctx).await? {
                Some(_) => Ok(Inspection::Done { evidence: health_sentence(&computer, &seen_by_activity()) }),
                None if built && switched_off(ctx, Role::Dc).await? => Ok(Inspection::Done { evidence: off_sentence(&ctx.lab.lab_id) }),
                None => Ok(Inspection::Unread {
                    why: format!("Microsoft Graph does not show the sensor in this tenant, and Defender shows no activity of {computer} now. See the sensor in the Defender portal (Settings > Identities > Sensors)."),
                    otherwise: waiting,
                }),
            },
            Err(e) => Err(e.to_string()),
        }
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        both_running(ctx).await?;
        Self::endpoint(ctx).await?;
        let state = Self::sensor(ctx).await?;
        let id = &ctx.lab.lab_id;
        Ok(format!(
            "Defender for Endpoint covers {} and {}. {}",
            computer_name(id, Role::Dc),
            computer_name(id, Role::Ws),
            health_sentence(&computer_name(id, Role::Dc), &state)
        ))
    }

    async fn found_done(&self, ctx: &StepCtx<'_>, _evidence: &str) -> Result<(), String> {
        match Self::sensors(ctx).await {
            Ok(sensors) => {
                if let Some(state) = find_sensor(&sensors, &ctx.lab.lab_id) {
                    ctx.set_output(SENSOR_ID_KEY, &state.id)?;
                }
            }
            // Found running from its activity: Dehydrate still names its record.
            Err(ApiError::Permission(_)) => Self::seen(ctx)?,
            Err(_) => {}
        }
        Ok(())
    }

    fn verify_timeout(&self) -> Duration {
        Duration::from_secs(60)
    }
}

// ---------------------------------------------------------------- signals

/// What each activity of the signals script did, as whole sentences.
pub fn activity_sentence(activity: &str) -> Option<&'static str> {
    Some(match activity {
        "account-enumeration" => "Tried Kerberos sign-ins with 20 account names that do not exist (account enumeration).",
        "samr" => "Listed the domain's users and its Domain Admins over SAMR (net user, net group).",
        "ldap" => "Searched LDAP for every user, the accounts with a service principal name, the admins and the delegation settings.",
        "smb-session-enumeration" => "Asked the domain controller for its SMB sessions (NetSessionEnum).",
        "dns-zone-transfer" => "Asked the domain controller for a DNS zone transfer of the domain.",
        "password-spray" => "Tried one wrong password for each of 10 lab users (a password spray that locks nobody out).",
        "honeytoken-sign-in" => "Tried to sign in with the lab's decoy account (a honeytoken).",
        _ => return None,
    })
}

/// What a skipped activity means, as whole sentences.
pub fn skipped_sentence(activity: &str) -> &'static str {
    match activity {
        "samr" => "The SAMR queries did not reach the domain controller: the activity log says why.",
        "ldap" => "The LDAP queries did not run: the activity log says why.",
        "smb-session-enumeration" => "The SMB session query did not run: the activity log says why.",
        "password-spray" => "The password spray was skipped: the domain's account lockout threshold could not be read as safe.",
        _ => "One identity signal did not run: the activity log says which and why.",
    }
}

/// The script's DONE= and SKIPPED= lines as sentences: what went, and what did not.
pub fn signal_sentences(output: &str) -> (Vec<&'static str>, Vec<&'static str>) {
    let went = said_all(output, "DONE").iter().filter_map(|d| activity_sentence(d.split_whitespace().next().unwrap_or_default())).collect();
    let skipped = said_all(output, "SKIPPED").iter().map(|s| skipped_sentence(s.split(':').next().unwrap_or_default().trim())).collect();
    (went, skipped)
}

pub struct IdentitySignals;

impl IdentitySignals {
    /// Gives the employee a new password on the domain controller.
    async fn new_password(ctx: &StepCtx<'_>) -> Result<String, String> {
        let password = random_password();
        crate::activitylog::hide(&password);
        let input = RunInput { parameters: &[("Account", &employee(&ctx.lab.lab_id))], secrets: &[("NewPassword", &password)], ..Default::default() };
        run(ctx, Role::Dc, "Preparing the employee account", scripts::PASSWORD, &input, 5).await?;
        Ok(password)
    }

    async fn send(ctx: &StepCtx<'_>, password: &str) -> Result<String, String> {
        let id = &ctx.lab.lab_id;
        let (domain, dc) = (domain_name(id), computer_name(id, Role::Dc));
        let dc_fqdn = format!("{dc}.{domain}");
        let spray = spray_users(id);
        let account = format!("{}\\{}", netbios_name(id), employee(id));
        let honeytoken = honeytoken(id);
        // The script names the employee's account in every call that reaches
        // the domain controller: Azure's run-as process may have no network
        // sign-in of its own (seen live: LDAP refused it).
        let parameters = [("DomainName", domain.as_str()), ("DcName", dc_fqdn.as_str()), ("DcIp", DC_IP), ("Honeytoken", honeytoken.as_str()), ("Spray", spray.as_str()), ("Employee", account.as_str())];
        let secrets = [("EmployeePassword", password)];
        // As the employee, the way an attacker on that account would.
        let as_employee = RunInput { parameters: &parameters, secrets: &secrets, run_as: Some((&account, password)) };
        match run(ctx, Role::Ws, "Sending the identity signals", scripts::SIGNALS, &as_employee, 10).await {
            Ok(output) => Ok(output),
            Err(e) if super::stop::is_stopped(&e) => Err(e),
            Err(e) => {
                // Azure could not run it as the employee: as SYSTEM, still with the employee's account.
                crate::activitylog::write(id, "info", SIGNALS_STEP, &format!("Running the identity signals as the employee failed ({e}); running them as SYSTEM with the employee's account."));
                let input = RunInput { parameters: &parameters, secrets: &secrets, ..Default::default() };
                run(ctx, Role::Ws, "Sending the identity signals", scripts::SIGNALS, &input, 10).await
            }
        }
    }
}

#[async_trait]
impl Step for IdentitySignals {
    fn info(&self) -> StepInfo {
        StepInfo {
            id: SIGNALS_STEP, stage: STAGE, title: "Send identity signals for Perception",
            why: "Perception's triage and investigation playbooks start from an alert. From the member server, as the lab employee's account, this does what an attacker who took that account over would do first, only inside the lab's domain and with Windows' own commands: account enumeration, SAMR, LDAP and SMB reconnaissance, a DNS zone transfer attempt, one wrong password per lab user, and a sign-in attempt with a decoy account. Defender for Identity raises most of these alerts only after it has learned the domain for one to four weeks, or at once in its Recommended test mode.",
            mode: StepMode::Auto, reversibility: Reversibility::Reversible,
            learn_url: LEARN_TESTING,
            portal_url: Some("https://security.microsoft.com/alerts"),
            depends_on: &[SENSOR_STEP], est_monthly_usd: 0,
        }
    }

    async fn inspect(&self, ctx: &StepCtx<'_>) -> Result<Inspection, String> {
        if !chosen(&ctx.lab.options) {
            return Ok(Inspection::Done { evidence: super::arm::NOT_CHOSEN.into() });
        }
        if let Some(at) = ctx.output(SIGNALS_AT)?.filter(|_| ctx.output(SEND_AGAIN).ok().flatten().is_none()) {
            let partly = ctx.output(SIGNALS_PROBLEMS)?.is_some_and(|p| !p.is_empty());
            let mut evidence = vec![format!("Identity signals last sent on {at}.")];
            if partly {
                evidence.push("Part of that set did not go out: Active Directory says what and why.".into());
            }
            evidence.push("To send a new set for a demo, choose Send the signals again on Active Directory.".into());
            return Ok(Inspection::Done { evidence: evidence.join(" ") });
        }
        Ok(Inspection::Needed {
            changes: vec![format!(
                "From {} as {}: account enumeration, SAMR, LDAP and SMB reconnaissance, a DNS zone transfer attempt, one wrong password for each of 10 lab users, and a sign-in attempt with the decoy account {}",
                computer_name(&ctx.lab.lab_id, Role::Ws),
                employee(&ctx.lab.lab_id),
                honeytoken(&ctx.lab.lab_id)
            )],
        })
    }

    async fn apply(&self, ctx: &StepCtx<'_>) -> Result<String, String> {
        let id = ctx.lab.lab_id.clone();
        both_running(ctx).await?;
        let password = Self::new_password(ctx).await?;
        let sent = Self::send(ctx, &password).await;
        // A new password again, so the one used is good for nothing.
        if let Err(e) = Self::new_password(ctx).await {
            crate::activitylog::write(&id, "error", SIGNALS_STEP, &format!("Could not change the employee's password again after the signals: {e}"));
        }
        let output = sent?;
        crate::activitylog::write(&id, "info", SIGNALS_STEP, &format!("Identity signals: {}", output.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" | ")));
        let (went, skipped) = signal_sentences(&output);
        if went.is_empty() {
            return Err("None of the identity signals ran on the member server. The activity log says why. Choose Continue hydrating to try again.".into());
        }
        let went = went.join(" ");
        let problems = skipped.join(" ");
        ctx.set_output(SIGNALS_SENT, &went)?;
        if problems.is_empty() {
            ctx.journal.delete_output(&id, SIGNALS_PROBLEMS)?;
        } else {
            ctx.set_output(SIGNALS_PROBLEMS, &problems)?;
        }
        ctx.set_output(SIGNALS_AT, &chrono::Local::now().format("%Y-%m-%d %H:%M").to_string())?;
        ctx.journal.delete_output(&id, SEND_AGAIN)?;
        let learning = "Defender for Identity raises most identity alerts only after it has learned the domain for one to four weeks, or at once in Recommended test mode (Settings > Identities > Adjust alert thresholds).";
        Ok([went.as_str(), problems.as_str(), learning].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" "))
    }

    fn inspect_timeout(&self) -> Duration {
        Duration::from_secs(10)
    }
}

// ---------------------------------------------------------------- after a removal

/// Once Save cost or Dehydrate removed the servers, what was built on them
/// is history: the domain, the sensor and the signals are done again on the
/// next Hydrate.
pub fn forget(journal: &Journal, lab_id: &str) -> Result<(), String> {
    if journal.step_state(lab_id, SERVERS_STEP)? == StepState::Done {
        return Ok(());
    }
    for step in [DOMAIN_STEP, SENSOR_STEP, SIGNALS_STEP] {
        if journal.step_state(lab_id, step)? == StepState::Done {
            journal.set_step(lab_id, step, StepState::Pending, "Done again once the servers are built again.")?;
        }
    }
    for key in [DOMAIN_FOR_KEY, WEAKNESSES_KEY, SIGNALS_AT, SIGNALS_SENT, SIGNALS_PROBLEMS, SEND_AGAIN, RESET] {
        journal.delete_output(lab_id, key)?;
    }
    Ok(())
}

/// After Remove Active Directory: every step of it starts over, so turning
/// the option on again and hydrating builds a new domain.
pub fn start_over(journal: &Journal, lab_id: &str) -> Result<(), String> {
    for step in STEPS {
        if journal.step_state(lab_id, step)? != StepState::Pending {
            journal.set_step(lab_id, step, StepState::Pending, "Removed by Remove Active Directory.")?;
        }
    }
    forget(journal, lab_id)
}

/// What Remove Active Directory deletes, for the Dehydrate page and the
/// command line.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct IdentityRemoval {
    pub resource_group: String,
    pub domain: String,
    pub domain_controller: String,
    pub member_server: String,
    pub monthly_usd: u32,
}

/// None when this computer built nothing of the lab's Active Directory.
/// Reads only what the app recorded, so it needs no sign-in.
pub fn removal(journal: &Journal, lab_id: &str) -> Result<Option<IdentityRemoval>, String> {
    let built = super::plan::built_steps(journal, lab_id)?.iter().any(|s| STEPS.contains(&s.as_str()));
    if !built && !on_record(journal, lab_id)? {
        return Ok(None);
    }
    Ok(Some(IdentityRemoval {
        resource_group: rg_name(lab_id),
        domain: domain_name(lab_id),
        domain_controller: computer_name(lab_id, Role::Dc),
        member_server: computer_name(lab_id, Role::Ws),
        monthly_usd: recorded_usd(journal, lab_id)?,
    }))
}

/// What Remove Active Directory would do, for the command line.
pub fn removal_lines(removal: &IdentityRemoval) -> Vec<String> {
    vec![
        format!(
            "WOULD REMOVE resource group {} with domain controller {} and member server {} (domain {}, their disks and network), about US${} a month",
            removal.resource_group, removal.domain_controller, removal.member_server, removal.domain, removal.monthly_usd
        ),
        format!("WOULD REMOVE Defender for Identity's record of the sensor on {}", removal.domain_controller),
        "WOULD TURN OFF Active Directory and Defender for Identity in Lab options; the rest of the lab stays as it is".into(),
    ]
}

/// Whether `entry` is the reminder about Defender for Servers.
pub fn is_plan_reminder(entry: &super::journal::Entry) -> bool {
    entry.step_id == SENSOR_STEP && matches!(&entry.change, Change::Manual { label, .. } if label == PLAN_REMINDER)
}

/// The reminders on the lab's record, by entry.
fn plan_reminders(journal: &Journal, lab_id: &str) -> Result<Vec<i64>, String> {
    Ok(journal.open_entries(lab_id)?.into_iter().filter(is_plan_reminder).map(|e| e.id).collect())
}

/// What a cleanup says about Defender for Servers, with the reminder's
/// entries: nothing while the lab's servers are still on record (they need
/// the plan) or once the plan is off again (the reminder is then closed);
/// otherwise the line that it was left on and costs money. A plan that
/// cannot be read is taken as it was recorded: on.
pub async fn plan_left_on(api: &dyn crate::api::Api, journal: &Journal, lab_id: &str, subscription_id: &str) -> Result<Option<(super::Residual, Vec<i64>)>, String> {
    let entries = plan_reminders(journal, lab_id)?;
    if entries.is_empty() || on_record(journal, lab_id)? {
        return Ok(None);
    }
    if !subscription_id.is_empty() {
        match api.get_opt(&super::scenarios::plan_url(subscription_id, "VirtualMachines")).await {
            Ok(pricing) if super::scenarios::tier(&pricing) != "Standard" => {
                for entry in &entries {
                    journal.mark_undone(*entry)?;
                }
                crate::activitylog::note(lab_id, SENSOR_STEP, "Defender for Servers is no longer on for the subscription: its reminder is closed.");
                return Ok(None);
            }
            Ok(_) => {}
            Err(e) => crate::activitylog::write(lab_id, "error", SENSOR_STEP, &format!("Could not read whether Defender for Servers is still on for the subscription: {e}")),
        }
    }
    Ok(Some((super::Residual { label: PLAN_REMINDER.into(), reason: PLAN_LEFT_ON.into(), portal_url: Some(PLAN_REMINDER_PORTAL.into()) }, entries)))
}

/// Whether the lab's Active Directory group is still on the lab's record.
pub fn on_record(journal: &Journal, lab_id: &str) -> Result<bool, String> {
    Ok(journal.open_entries(lab_id)?.iter().any(|e| e.step_id == SERVERS_STEP))
}

/// After Dehydrate removed the servers: Defender for Identity's record of
/// the domain controller's sensor is deleted, and the device records
/// Defender for Endpoint keeps are named. Returns (removed, residuals as
/// label, reason, portal). `again` is the running cleanup's own advice.
pub async fn after_dehydrate(api: &dyn crate::api::Api, journal: &Journal, lab_id: &str, again: &str) -> Result<(Vec<String>, Vec<(String, String, Option<String>)>), String> {
    let mut removed = Vec::new();
    let mut left = Vec::new();
    let Some(sensor) = journal.output(lab_id, SENSOR_ID_KEY)? else {
        return Ok((removed, left));
    };
    if on_record(journal, lab_id)? {
        // The domain controller is still there: its sensor stays with it.
        return Ok((removed, left));
    }
    let dc = computer_name(lab_id, Role::Dc);
    let label = format!("Defender for Identity sensor record of {dc}");
    let in_portal = format!("Delete it in the Defender portal: Settings > Identities > Sensors, select {dc} and choose Delete. It costs nothing; it shows as disconnected until then.");
    // Graph did not show the sensor while it ran: perhaps it does now. A
    // domain built from another computer has its sensor looked up the same way.
    let elsewhere = sensor == SENSOR_BUILT_ELSEWHERE;
    let sensor = if sensor == SENSOR_SEEN_BY_ACTIVITY || elsewhere {
        match api.list(&format!("{GRAPH}{SENSORS_URL}")).await {
            Ok(sensors) => match find_sensor(&sensors, lab_id) {
                Some(found) => Some(found.id),
                // Read, and it has none: only the device records are left to name.
                None if elsewhere => {
                    journal.delete_output(lab_id, SENSOR_ID_KEY)?;
                    left.push(device_records(lab_id));
                    return Ok((removed, left));
                }
                None => None,
            },
            Err(_) => None,
        }
    } else {
        Some(sensor)
    };
    let Some(sensor) = sensor else {
        journal.delete_output(lab_id, SENSOR_ID_KEY)?;
        let reason = if elsewhere {
            format!("This computer did not set the sensor up, and Microsoft Graph does not show Defender for Identity's sensors in this tenant, so the app cannot tell whether {dc} has a sensor record. If the Defender portal lists {dc} under Settings > Identities > Sensors, select it and choose Delete. It costs nothing; it shows as disconnected until then.")
        } else {
            format!("Microsoft Graph does not show Defender for Identity's sensors in this tenant, so the app cannot delete it. {in_portal}")
        };
        left.push((label, reason, Some(SENSORS_PORTAL.to_owned())));
        left.push(device_records(lab_id));
        return Ok((removed, left));
    };
    match api.delete(&format!("{GRAPH}{SENSORS_URL}/{sensor}")).await {
        Ok(_) | Err(ApiError::NotFound(_)) => {
            journal.delete_output(lab_id, SENSOR_ID_KEY)?;
            removed.push(label);
        }
        Err(e) => {
            crate::activitylog::write(lab_id, "error", SENSOR_STEP, &format!("Dehydrate: could not delete {label}: {e}"));
            if !e.definitely_refused() {
                // Microsoft did not answer, or was busy: the next try can work.
                let why = super::errors::readable_message(&e.to_string());
                let said = format!("Not deleted yet ({}).", why.trim_end_matches('.'));
                left.push((label, format!("{said} {again}"), None));
                left.push(device_records(lab_id));
                return Ok((removed, left));
            }
            journal.delete_output(lab_id, SENSOR_ID_KEY)?;
            left.push((label, in_portal, Some(SENSORS_PORTAL.to_owned())));
        }
    }
    left.push(device_records(lab_id));
    Ok((removed, left))
}

/// The device records Defender for Endpoint keeps of the removed servers.
fn device_records(lab_id: &str) -> (String, String, Option<String>) {
    (
        format!("Defender for Endpoint device records of {} and {}", computer_name(lab_id, Role::Dc), computer_name(lab_id, Role::Ws)),
        format!("Left as is: Defender for Endpoint keeps a removed server's record, shows it as inactive after 7 days, and offers no way to delete it. It costs nothing. Until then the Defender portal can list {} under Settings > Identities > Sensors as ready for activation: do not activate it, the server is gone.", computer_name(lab_id, Role::Dc)),
        None,
    )
}

// ---------------------------------------------------------------- the scenarios page

/// The lab's Active Directory as the scenarios page and the command line show it.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct IdentityView {
    pub domain: String,
    pub netbios: String,
    pub resource_group: String,
    pub domain_controller: String,
    pub member_server: String,
    /// The servers are built, the domain is made, the sensor runs.
    pub built: bool,
    pub domain_ready: bool,
    /// The domain is there: made, or made and being set up again by a run
    /// that has not finished (`scenarios::still_there`).
    pub domain_there: bool,
    /// The last set-up of the weak spots did not finish
    /// (`scenarios::reset_unfinished`): the domain is there, the step is not done.
    pub reset_unfinished: bool,
    pub watched: bool,
    /// The sensor step's last word.
    pub sensor: String,
    pub weaknesses: Vec<String>,
    pub signals_at: Option<String>,
    pub signals: Option<String>,
    /// What a set sends, item by item, with what the last one did.
    pub signal_items: Vec<super::signal_items::SignalItem>,
    pub signal_problems: Option<String>,
    pub monthly_usd: u32,
    pub thresholds_url: &'static str,
    pub tags_url: &'static str,
    pub honeytoken: String,
    /// Queries to paste into Defender advanced hunting to see the signals arrive.
    pub queries: Vec<super::hunting::HuntingQuery>,
}

/// Reads only what the app recorded, so it needs no sign-in.
pub fn view(journal: &Journal, lab_id: &str) -> Result<IdentityView, String> {
    // Turned on again after a run that left them out, the steps are done but built nothing.
    let built = |step: &str| super::plan::has_built(journal, lab_id, step);
    let sensor = journal.steps(lab_id)?.into_iter().find(|r| r.step_id == SENSOR_STEP).map(|r| r.message).unwrap_or_default();
    let signals_at = journal.output(lab_id, SIGNALS_AT)?;
    let (signals, signal_problems) = if signals_at.is_some() { (journal.output(lab_id, SIGNALS_SENT)?, journal.output(lab_id, SIGNALS_PROBLEMS)?) } else { (None, None) };
    Ok(IdentityView {
        domain: domain_name(lab_id),
        netbios: netbios_name(lab_id),
        resource_group: rg_name(lab_id),
        domain_controller: computer_name(lab_id, Role::Dc),
        member_server: computer_name(lab_id, Role::Ws),
        built: built(SERVERS_STEP)?,
        domain_ready: built(DOMAIN_STEP)?,
        domain_there: built(DOMAIN_STEP)? || super::scenarios::still_there(journal, lab_id, DOMAIN_STEP)?,
        reset_unfinished: super::scenarios::reset_unfinished(journal, lab_id, DOMAIN_STEP)?,
        watched: built(SENSOR_STEP)?,
        sensor,
        weaknesses: journal.output(lab_id, WEAKNESSES_KEY)?.map(|w| w.split(',').filter(|s| !s.is_empty()).map(str::to_owned).collect()).unwrap_or_default(),
        signals_at,
        signal_items: super::signal_items::of_the_domain(&computer_name(lab_id, Role::Ws), &computer_name(lab_id, Role::Dc), &honeytoken(lab_id), signals.as_deref()),
        signals,
        signal_problems,
        monthly_usd: recorded_usd(journal, lab_id)?,
        thresholds_url: THRESHOLDS_PORTAL,
        tags_url: TAGS_PORTAL,
        honeytoken: honeytoken(lab_id),
        queries: step_queries(SIGNALS_STEP, lab_id),
    })
}

/// The advanced hunting queries that show the identity signals arrive: on
/// the signals step's card, the scenarios page and the command line's `queries`.
pub fn step_queries(step_id: &str, lab_id: &str) -> Vec<super::hunting::HuntingQuery> {
    if step_id != SIGNALS_STEP {
        return Vec::new();
    }
    super::hunting::identity_queries(&computer_name(lab_id, Role::Dc), &computer_name(lab_id, Role::Ws), &netbios_name(lab_id))
}

/// The view's lines for the command line.
pub fn view_lines(view: &IdentityView) -> Vec<String> {
    let mut lines = vec![format!(
        "IDENTITY domain {} ({}) in {} | domain controller {} {DC_IP} | member server {} {WS_IP} | about US${} a month",
        view.domain, view.netbios, view.resource_group, view.domain_controller, view.member_server, view.monthly_usd
    )];
    let state = |ok: bool| if ok { "DONE" } else { "WAITING" };
    lines.push(format!("SERVERS  {}", state(view.built)));
    lines.push(if view.reset_unfinished {
        "DOMAIN   RESET NOT FINISHED | The last identity-reset did not finish: run identity-reset again, or hydrate, to finish it.".to_owned()
    } else {
        format!("DOMAIN   {}", state(view.domain_ready))
    });
    lines.push(format!("SENSOR   {} | {}", state(view.watched), view.sensor));
    if !view.weaknesses.is_empty() {
        lines.push(format!("WEAK     {}", view.weaknesses.join(", ")));
    }
    lines.push(format!("SIGNALS  last sent {}{}", view.signals_at.as_deref().unwrap_or("never"), view.signal_problems.as_deref().map(|p| format!(" | NOT ALL SENT: {p}")).unwrap_or_default()));
    lines.extend(super::signal_items::lines(&view.signal_items, view.signals_at.as_deref()));
    lines.push(format!("HINT     Alerts at once: Recommended test mode, {}", view.thresholds_url));
    lines.push(format!("HINT     Honeytoken alert: tag {} as a honeytoken, {}", view.honeytoken, view.tags_url));
    lines
}
