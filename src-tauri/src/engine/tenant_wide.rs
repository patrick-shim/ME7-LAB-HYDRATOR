//! Tenant-wide changes: settings that other work and other labs rely on.
//! Dehydrate asks whether to undo them, and hands one to another lab that
//! still uses it.

use super::journal::{self, Change, Journal};
use super::{juice, juice_waf, targets, LabContext, Step};
use serde::{Deserialize, Serialize};

/// The other lab in this tenant that still uses a tenant-wide object this lab
/// recorded: one whose same step is done, for a change that is not named after
/// this lab (personas, connectors, your roles; not rg-me7lab-<id>).
pub(super) fn still_used_by(lab: &LabContext, journal: &Journal, entry: &journal::Entry) -> Result<Option<String>, String> {
    // Only tenant-wide settings can be shared: patches of tenant policies,
    // portal changes, and roles held by the operator. Objects a lab created
    // (users, groups, resources) are always its own.
    // Shared by step, not by kind of change: a portal-made EDR policy or the
    // workspace connection belong to one lab even though they are Manual.
    if !is_tenant_wide(entry) {
        return Ok(None);
    }
    // A setting of one Azure subscription (a Defender plan, a role on it)
    // is shared only by a lab that builds in that subscription.
    let subscription = subscription_of(entry);
    // Juice Shop's home serves the lab whose Juice Shop runs in it.
    let step = match entry.step_id.as_str() {
        juice::HOME_STEP => "juice-shop",
        // Front Door serves the lab whose Juice Shop behind WAF uses it.
        juice_waf::HOME_STEP => juice_waf::STEP,
        other => other,
    };
    for other in &lab.other_labs {
        let same_place = match (&subscription, other.subscription_id.as_str()) {
            (Some(sub), theirs) if !theirs.is_empty() => sub.eq_ignore_ascii_case(theirs),
            _ => true,
        };
        if same_place && super::plan::has_built(journal, &other.lab_id, step)? {
            return Ok(Some(other.lab_id.clone()));
        }
    }
    Ok(None)
}

/// Why the lab cannot move to subscription `new` yet, or None: its own
/// resources are still in the old one (`old`). Settings Dehydrate kept by
/// your choice do not count: each is undone at its own address later.
pub fn subscription_switch_blocker(journal: &Journal, lab_id: &str, old: &str, new: &str) -> Result<Option<String>, String> {
    if old.is_empty() || old.eq_ignore_ascii_case(new) {
        return Ok(None);
    }
    let labels: Vec<String> = journal
        .open_entries(lab_id)?
        .iter()
        .filter(|e| !is_tenant_wide(e) && subscription_of(e).is_some_and(|s| s.eq_ignore_ascii_case(old)))
        .map(|e| e.change.label().to_owned())
        .collect();
    Ok(match labels.as_slice() {
        [] => None,
        [one] => Some(format!("This lab still has {one} in subscription {old}. Dehydrate the lab before you switch subscriptions.")),
        many => Some(format!("This lab still has {} items in subscription {old}, such as {}. Dehydrate the lab before you switch subscriptions.", many.len(), many[..2].join(" and "))),
    })
}

/// The Azure subscription a recorded change is in, if it is in one.
pub(super) fn subscription_of(entry: &journal::Entry) -> Option<String> {
    let url = match &entry.change {
        Change::Patched { url, .. } => url.as_str(),
        Change::Created { delete_url, .. } => delete_url.as_str(),
        Change::RoleAssigned { .. } | Change::Manual { .. } | Change::Pending { .. } | Change::Unknown { .. } => return None,
    };
    let rest = url.strip_prefix(crate::api::ARM)?.strip_prefix("/subscriptions/")?;
    rest.split(['/', '?']).next().filter(|s| !s.is_empty()).map(str::to_owned)
}

/// A change to a tenant setting (or your own roles) rather than an object
/// named for this lab.
pub fn is_tenant_wide(entry: &journal::Entry) -> bool {
    match &entry.change {
        // Perception's agents serve the whole tenant: their Graph permissions
        // and roles are offered as Undo or Leave like any tenant setting.
        // The Sentinel grant on the lab's own workspace is the lab's: it goes
        // with the workspace.
        Change::Created { delete_url, .. } if entry.step_id == "perception-agents" && delete_url.contains("/Microsoft.OperationalInsights/workspaces/") => false,
        Change::Created { .. } | Change::Pending { .. } if entry.step_id == "perception-agents" => true,
        // Juice Shop's home outlives the lab, so its address stays the same:
        // offered as Remove or Keep for next time, kept unless you choose.
        Change::Created { .. } if entry.step_id == juice::HOME_STEP => true,
        // Front Door and its WAF policy outlive the lab only if you choose:
        // offered as Remove or Keep, removed unless you choose Keep.
        Change::Created { .. } if entry.step_id == juice_waf::HOME_STEP => true,
        Change::Patched { .. } | Change::Manual { .. } => TENANT_WIDE_STEPS.contains(&entry.step_id.as_str()),
        Change::RoleAssigned { .. } => entry.step_id == "operator-roles",
        // The operator's subscription Owner serves every lab in that subscription.
        Change::Created { delete_url, .. } => entry.step_id == "operator-roles" && delete_url.contains("/Microsoft.Authorization/roleAssignments/"),
        // Objects named for this lab.
        Change::Pending { .. } => false,
        // Nobody can choose for a change this version does not know: Dehydrate names it.
        Change::Unknown { .. } => false,
    }
}

/// One tenant-wide change Dehydrate asks about: undo it, or leave it as is.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TenantWideItem {
    pub step_id: String,
    pub title: String,
    /// What else in the tenant it affects.
    pub affects: String,
    /// Whether it can cost money while it stays.
    pub billing: bool,
    /// What Dehydrate does if nobody chooses: undo billing, keep the rest.
    pub default_undo: bool,
    /// The recorded changes it covers.
    pub changes: Vec<String>,
}

pub(super) fn affects(step_id: &str) -> (&'static str, bool) {
    match step_id {
        "operator-roles" => ("The admin roles and subscription Owner the lab gave you, or the admin who ran it on another computer. You may need them for other work.", false),
        "tap-policy" => ("The Temporary Access Pass sign-in method for the tenant: who may sign in with a one-time pass.", false),
        "mdm-scope" => ("Intune automatic enrollment: whose Windows devices enroll in Intune when they join Entra.", false),
        "defender-intune" => ("The Defender for Endpoint connection in Intune, used by every device Intune manages.", false),
        "defender-urbac" => ("Unified RBAC for Defender for Endpoint: the Defender permissions of every admin. Turning it off is done in the Defender portal.", false),
        "perception" => ("Perception pay-as-you-go billing on your Azure subscription: charges for use anywhere in the tenant.", true),
        "perception-agents" => ("The access Perception's agents were given (the Recon Agent's read permissions and roles, Security Reader): taking it back stops those agents from working.", false),
        "gsa-tenant" => ("Global Secure Access for the whole tenant.", false),
        "gsa-profiles" => ("Microsoft and Internet traffic forwarding: the traffic of every user who runs the Global Secure Access client.", false),
        "agent365" => ("Agent 365 for the tenant: how every agent is listed and governed.", false),
        "purview-dspm" => ("Purview DSPM for AI policies, in audit mode: they watch every user's visits to AI sites and what they paste or upload there.", false),
        "juice-home" => ("The Container Apps environment Juice Shop runs in, outside the lab. Kept, Juice Shop comes back at the same address on your next Hydrate, so your DNS records keep working. It costs nothing while empty; Azure removes it by itself after 90 days empty. Remove it if you are done with Juice Shop: the next one gets a new address.", false),
        "juice-waf-home" => ("Azure Front Door and the WAF policy in front of the second Juice Shop, outside the lab, with Perception's access to the policy. Front Door bills its base fee every month while it stays (about US$35 for Standard, US$330 for Premium). Kept, the address of Juice Shop behind the WAF and its certificate keep working; removed, the next Hydrate makes Front Door again and shows which DNS records to change.", true),
        "scenario-defender" => ("Defender CSPM and Defender for Key Vault on your Azure subscription: they cover and bill every server, storage account, database and key vault in it, not only the lab's.", true),
        "mcp-agent365" => ("The Agent 365 connection to Azure AI Gateway: which gateways' MCP servers Agent 365 lists for the whole tenant. Only a Global Administrator can turn it off, in the Microsoft 365 admin center.", false),
        _ => ("A tenant setting other work may rely on.", false),
    }
}

/// Said with the Juice Shop home when it holds the DNS zone of DVWA and WebGoat.
const ZONE_TOO: &str = "The DNS zone of DVWA and WebGoat is in it too (about US$0.50 a month): removed, you also remove its NS records at your DNS provider.";

/// The tenant-wide changes of this lab that Dehydrate asks about, one per step.
pub fn tenant_wide_items(journal: &Journal, lab_id: &str, catalog: &[Box<dyn Step>]) -> Result<Vec<TenantWideItem>, String> {
    let mut items: Vec<TenantWideItem> = Vec::new();
    for entry in journal.open_entries(lab_id)?.iter().filter(|e| is_tenant_wide(e)) {
        if let Some(item) = items.iter_mut().find(|i| i.step_id == entry.step_id) {
            item.changes.push(entry.change.label().to_owned());
            if targets::is_zone(&entry.change) {
                item.affects = [item.affects.as_str(), ZONE_TOO].join(" ");
            }
            continue;
        }
        let (affects, billing) = affects(&entry.step_id);
        let title = if entry.step_id == juice::HOME_STEP {
            "Juice Shop home (keeps Juice Shop's address)".to_owned()
        } else if entry.step_id == juice_waf::HOME_STEP {
            "Front Door and WAF for Juice Shop (keeps its address working)".to_owned()
        } else {
            catalog.iter().map(|s| s.info()).find(|i| i.id == entry.step_id).map(|i| i.title.to_owned()).unwrap_or_else(|| entry.step_id.clone())
        };
        items.push(TenantWideItem { step_id: entry.step_id.clone(), title, affects: affects.into(), billing, default_undo: billing, changes: vec![entry.change.label().to_owned()] });
    }
    Ok(items)
}

/// The recorded tenant-wide changes by their record id, with their label:
/// what Dehydrate offered, so one recorded after the offer is never undone
/// unasked, even when it reads like one offered.
pub fn tenant_wide_entries(journal: &Journal, lab_id: &str) -> Result<Vec<(i64, String)>, String> {
    Ok(journal.open_entries(lab_id)?.into_iter().filter(is_tenant_wide).map(|e| (e.id, e.change.label().to_owned())).collect())
}

/// What was recorded since `offered` was read, by label.
pub fn unasked(journal: &Journal, lab_id: &str, offered: &[(i64, String)]) -> Result<Vec<String>, String> {
    Ok(tenant_wide_entries(journal, lab_id)?.into_iter().filter(|(id, _)| !offered.iter().any(|(o, _)| o == id)).map(|(_, label)| label).collect())
}

/// The tenant-wide changes on the record that the person was never shown:
/// `shown` holds the steps the page listed when they chose. A run that ended
/// while the page was open can have recorded more, and a change nobody was
/// asked about is neither undone nor kept by choice.
pub fn not_shown(items: &[TenantWideItem], shown: &[String]) -> Vec<String> {
    items.iter().filter(|i| !shown.iter().any(|s| s == &i.step_id)).map(|i| i.title.clone()).collect()
}

/// Which tenant-wide changes to leave in place. `None` takes each item's default.
pub fn kept_steps(items: &[TenantWideItem], undo: Option<&[String]>) -> Vec<String> {
    items
        .iter()
        .filter(|i| match undo {
            Some(chosen) => !chosen.iter().any(|s| s == &i.step_id),
            None => !i.default_undo,
        })
        .map(|i| i.step_id.clone())
        .collect()
}

/// Whether `id` names a tenant-wide change any lab can have (including
/// Juice Shop's home), whether or not this lab still has it.
pub fn is_tenant_wide_step(id: &str) -> bool {
    TENANT_WIDE_STEPS.contains(&id) || id == juice::HOME_STEP || id == juice_waf::HOME_STEP
}

/// Steps whose changes are tenant settings every lab relies on.
pub(super) const TENANT_WIDE_STEPS: &[&str] = &["tap-policy", "mdm-scope", "defender-intune", "defender-urbac", "perception", "perception-agents", "gsa-tenant", "gsa-profiles", "operator-roles", "agent365", "mcp-agent365", "purview-dspm", "scenario-defender"];
