//! What this lab made on another computer, put on this computer's record
//! before a cleanup, and what of it could not be read.

use super::errors::{cleanup_reason, closed};
use super::journal::{Change, Journal};
use super::report::{Residual, UNCHECKED};
use super::{juice, juice_waf, ledger, perception, steps, targets, LabContext, StepCtx};
use crate::api::Api;
use serde_json::Value;

/// The grants this lab made on another computer, recorded here too so
/// Dehydrate offers them as tenant-wide changes: the Azure roles on the lab
/// subscription (your Owner and Perception's agents' reader roles), found by
/// their lab-made names, and your directory roles and the agents' Graph
/// permissions and Entra roles, found on the lab's list in the tenant. Read
/// before the choice is offered.
/// What could not be checked is named; what could was recorded.
pub async fn adopt_lab_grants(lab: &LabContext, api: &dyn Api, journal: &Journal) -> Adoption {
    let mut found = Adoption::default();
    let mut unchecked = vec![];
    match adopt_azure_grants(lab, api, journal).await {
        Ok(n) => found.grants += n,
        Err(e) => unchecked.push(ledger::unread("Could not check the lab subscription's role assignments.", &e)),
    }
    match ledger::adopt(lab, api, journal).await {
        Ok(listed) => {
            found.grants += listed.count;
            unchecked.extend(listed.unchecked);
        }
        Err(e) => unchecked.push(e),
    }
    if !unchecked.is_empty() {
        // Each is sentences of its own, with their own full stops ("Could
        // not check the lab subscription's role assignments. Microsoft
        // answered 503: …"): the window has a text for each, and the advice
        // that follows is read as the next sentence.
        found.unchecked = Some(unchecked.iter().map(|one| closed(one)).collect::<Vec<_>>().join(" "));
    }
    // A group that could not be read is no grant: it is a place in Azure
    // that may still hold servers, said under its own name.
    match adopt_own_groups(lab, api, journal).await {
        Ok((groups, unread)) => {
            found.groups = groups;
            found.unread_groups = unread;
        }
        Err(e) => found.unread_groups.push(("the lab's resource groups outside its own".into(), e)),
    }
    found
}

/// What `adopt_lab_grants` put on this computer's record, and what it could not read.
#[derive(Debug, Default)]
pub struct Adoption {
    /// Grants (roles, permissions, settings) now on this computer's record.
    pub grants: usize,
    /// The lab's resource groups outside its own (Active Directory, the
    /// scenario's, Front Door) now on this computer's record.
    pub groups: usize,
    /// "Could not check a. Why. Could not check b. Why.": the grants that
    /// could not be checked, each with what Microsoft answered.
    pub unchecked: Option<String>,
    /// A lab resource group that could not be read: its label and what Azure answered.
    pub unread_groups: Vec<(String, String)>,
}

impl Adoption {
    /// The result lines for what could not be read. `grants` words the
    /// grants line for the running cleanup (Dehydrate's or Save cost's);
    /// `again` is the cleanup's own advice, a whole sentence.
    pub fn residuals(&self, grants: fn(&str) -> Residual, again: &str) -> Vec<Residual> {
        // Microsoft's answer can end in advice that names Continue hydrating
        // (throttling, a refused sign-in): here the cleanup's own button.
        let mut lines: Vec<Residual> = self.unchecked.as_deref().map(|unchecked| grants(&cleanup_reason(unchecked, own_button(again)))).into_iter().collect();
        lines.extend(self.unread_groups.iter().map(|(label, why)| unread_group(label, why, again)));
        lines
    }

    /// The same for the activity log and the command line: one line per
    /// thing not read. `again` is the running cleanup's retry as it reads
    /// after "choose" ("Dehydrate lab again"), for advice in Microsoft's
    /// answer, which is said as a person reads it: no request path.
    pub fn warnings(&self, again: &str) -> Vec<String> {
        let button = own_button(again);
        let mut lines: Vec<String> = self.unchecked.iter().map(|e| format!("{} {}", "Not every grant this lab made on another computer could be checked.", cleanup_reason(e, button))).collect();
        // Microsoft's answer is a sentence of its own after the app's: the window has a text for each.
        lines.extend(self.unread_groups.iter().map(|(label, why)| format!("{label} could not be read, so the app cannot tell whether this lab still has it. {}", closed(&cleanup_reason(why, button)))));
        lines
    }
}

/// A cleanup's own retry as it reads after "choose" ("Save cost again"),
/// from the cleanup's advice as a whole sentence ("Choose Save cost
/// again.") or as it is. Advice that comes with Microsoft's answer
/// (throttling, a refused request or sign-in) names Continue hydrating,
/// which would build again what the cleanup removes: `cleanup_reason` puts
/// this in its place.
pub(super) fn own_button(again: &str) -> &str {
    again.trim_start_matches(r"Choose ").trim_end_matches('.')
}

/// A lab resource group a cleanup could not read: a place that was not
/// searched (no portal link), so the result is Not confirmed clean and the
/// count of places is kept for Remove tenant setup. `again` is the
/// cleanup's own advice, a whole sentence; advice in Azure's answer names
/// the same button.
pub fn unread_group(label: &str, error: &str, again: &str) -> Residual {
    let why = cleanup_reason(error, own_button(again));
    let why = why.trim_end_matches('.');
    let unread = format!("Not read ({why}), so the app cannot tell whether this lab still has it. If it does, it still costs money.");
    Residual { label: format!("{UNCHECKED}{label}"), reason: format!("{unread} {again}"), portal_url: None }
}

/// What this lab built outside its own resource group on another computer
/// (or in a run this computer has no record of), recorded here too, so
/// Save cost, Remove Active Directory and Dehydrate remove it and price it
/// like on the computer that built it: the groups of Active Directory, of
/// the Perception scenario and of DVWA and WebGoat, the lab's by name and tag, the two Juice
/// Shops with the lab's tag in the home they share, and Front Door
/// while the second Juice Shop behind it carries this lab's tag.
async fn adopt_own_groups(lab: &LabContext, api: &dyn Api, journal: &Journal) -> Result<(usize, Vec<(String, String)>), String> {
    if lab.subscription_id.is_empty() {
        return Ok((0, vec![]));
    }
    let (id, sub) = (&lab.lab_id, &lab.subscription_id);
    let open = journal.open_entries(id)?;
    let recorded = |url: &str| open.iter().any(|e| matches!(&e.change, Change::Created { delete_url, .. } | Change::Pending { delete_url, .. } if delete_url.eq_ignore_ascii_case(url)));
    let there = |group: &Value| group.pointer("/properties/provisioningState").and_then(Value::as_str) != Some("Deleting");
    let mut adopted = 0;
    let mut unchecked = vec![];
    let mut adopt = |step: &str, label: String, url: String| -> Result<(), String> {
        crate::activitylog::note(id, step, &format!("{label} is this lab's (built from another computer or by a run this computer has no record of): on this computer's record now."));
        journal.record(id, step, &Change::Created { label, delete_url: url, purge_url: None })?;
        adopted += 1;
        Ok(())
    };
    for (step, url, label) in [
        (super::identity::SERVERS_STEP, super::identity::group_url(sub, id), super::identity::group_label(id)),
        (super::scenarios::CLOUD_STEP, super::scenarios::group_url(sub, id), super::scenarios::group_label(id)),
        (targets::NETWORK_STEP, targets::group_url(sub, id), targets::group_label(id)),
    ] {
        if recorded(&url) {
            continue;
        }
        match api.get_opt(&url).await {
            Ok(Some(group)) if there(&group) && super::naming::lab_of(&group) == id => adopt(step, label, url)?,
            Ok(_) => {}
            Err(e) => unchecked.push((label, e.to_string())),
        }
    }
    // The two Juice Shops live in a home the labs share: each is the lab's
    // that its tag names.
    let homes = juice::Home::open_to(id, sub);
    for (step, url, label) in homes.iter().flat_map(|home| [(juice::STEP, home.app_url(), home.app_label()), (juice_waf::STEP, home.waf_app_url(), home.waf_app_label())]) {
        if recorded(&url) {
            continue;
        }
        match super::get_opt_registered(api, &url).await {
            Ok(Some(app)) if there(&app) && super::naming::lab_of(&app) == id => adopt(step, label, url)?,
            Ok(_) => {}
            Err(e) => unchecked.push((label, e)),
        }
    }
    // DVWA's and WebGoat's records, in the zone that may stay with the home.
    for home in &homes {
        match targets::records_there(api, lab, home).await {
            Ok(records) => {
                for (step, url, label) in records.into_iter().filter(|(_, url, _)| !recorded(url)) {
                    adopt(step, label, url)?;
                }
            }
            Err(e) => unchecked.push(("DNS records of DVWA and WebGoat".into(), e)),
        }
    }
    // Front Door is shared by name, not marked as one lab's: it is this
    // lab's while the second Juice Shop behind it carries this lab's tag, or
    // while nothing is behind it and this is the lab whose options use it.
    let mut others_use_it = false;
    for other in &lab.other_labs {
        others_use_it |= super::plan::has_built(journal, &other.lab_id, juice_waf::STEP)?;
    }
    for door in juice_waf::FrontDoor::open_to(id, sub) {
        let (label, url) = (door.label(), door.group_url());
        if recorded(&url) {
            continue;
        }
        match api.get_opt(&url).await {
            Ok(Some(group)) if there(&group) && juice_waf::is_home_group(&group) => match behind_front_door(api, &homes).await {
                Ok(Some(app)) if super::naming::lab_of(&app) == id => {
                    adopt(juice_waf::HOME_STEP, label, url)?;
                    juice_waf::note_tier(api, journal, id, &door).await?;
                }
                Ok(None) if lab.options.juice_waf && !others_use_it => {
                    adopt(juice_waf::HOME_STEP, label, url)?;
                    juice_waf::note_tier(api, journal, id, &door).await?;
                }
                Ok(_) => {}
                Err(e) => unchecked.push((label, e)),
            },
            Ok(_) => {}
            Err(e) => unchecked.push((label, e.to_string())),
        }
    }
    Ok((adopted, unchecked))
}

/// The second Juice Shop, the one behind Front Door, in whichever home it runs.
async fn behind_front_door(api: &dyn Api, homes: &[juice::Home]) -> Result<Option<serde_json::Value>, String> {
    for home in homes {
        if let Some(app) = super::get_opt_registered(api, &home.waf_app_url()).await? {
            return Ok(Some(app));
        }
    }
    Ok(None)
}

/// What Dehydrate reports when it could not check every grant this lab made
/// on another computer: they may still be in place, so the result is not Clean.
pub fn unchecked_grants(error: &str) -> Residual {
    Residual {
        label: format!("{UNCHECKED}grants this lab may have made on another computer"),
        reason: format!(
            "{} {}",
            closed(error),
            "Look in Entra for admin roles the lab gave (Security Administrator, AI Administrator and the other lab roles, given with a note that starts with the lab's name) and for the permissions of Perception's agents, and remove those you do not want. Then choose I've checked these, so Dehydrate stops asking. Or Dehydrate again from the computer that ran the lab."
        ),
        portal_url: Some("https://entra.microsoft.com/#view/Microsoft_AAD_IAM/AllRolesBlade".into()),
    }
}

/// What Save cost reports when it could not read what this lab turned on
/// from another computer: a subscription's Defender plans may still bill.
pub fn unchecked_billing(error: &str) -> Residual {
    Residual {
        label: format!("{UNCHECKED}settings this lab may have turned on from another computer"),
        reason: format!("{} {}", closed(error), "Defender CSPM and Defender for Key Vault may still be on for the subscription: look in Defender for Cloud > Environment settings > the subscription, or choose Save cost again."),
        portal_url: Some("https://portal.azure.com/#view/Microsoft_Azure_Security/SecurityMenuBlade/~/EnvironmentSettings".into()),
    }
}

async fn adopt_azure_grants(lab: &LabContext, api: &dyn Api, journal: &Journal) -> Result<usize, String> {
    if lab.subscription_id.is_empty() {
        return Ok(0);
    }
    let scope = format!("/subscriptions/{}", lab.subscription_id);
    let listed = api.list(&format!("{}{scope}/providers/Microsoft.Authorization/roleAssignments?api-version=2022-04-01&$filter=atScope()", crate::api::ARM)).await?;
    let mut adopted = 0;
    for a in &listed {
        let text = |path: &str| a.pointer(path).and_then(Value::as_str).unwrap_or_default().to_owned();
        let (name, principal) = (text("/name"), text("/properties/principalId"));
        if !text("/properties/scope").eq_ignore_ascii_case(&scope) || name.is_empty() || principal.is_empty() {
            continue;
        }
        let role = text("/properties/roleDefinitionId").rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
        if !name.eq_ignore_ascii_case(&steps::role_assignment_name(&lab.lab_id, &principal, &role)) {
            continue;
        }
        let (step_id, label) = if role == steps::azure_role::OWNER {
            ("operator-roles", steps::OWNER_LABEL.to_owned())
        } else if let Some(role_name) = perception::azure_role_name(&role) {
            // The list names no agent. It says what holds the role: an
            // agent's identity or, as a user, its agent user. An agent can
            // hold one role both ways, as two grants with a name each.
            let label = if text("/properties/principalType").eq_ignore_ascii_case("User") {
                format!("Azure {role_name} on the lab subscription for a Perception agent's agent user")
            } else {
                format!("Azure {role_name} on the lab subscription for a Perception agent")
            };
            ("perception-agents", label)
        } else {
            continue;
        };
        let url = format!("{}{scope}/providers/Microsoft.Authorization/roleAssignments/{name}?api-version=2022-04-01", crate::api::ARM);
        let ctx = StepCtx { lab, api, journal, step_id };
        if !ctx.recorded(&url)? {
            ctx.adopt(&label, &url, None)?;
            adopted += 1;
        }
    }
    Ok(adopted)
}
