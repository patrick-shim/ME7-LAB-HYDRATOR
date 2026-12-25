//! Dehydrate: what the lab recorded is undone in passes, newest first, and
//! the report says what was removed and what stays and why.

use super::billable::BILLABLE_STEPS;
use super::errors::{access_lost, cleanup_reason, closed, readable_message};
use super::journal::{self, Change, Journal, StepState};
use super::plan::built_steps;
use super::tenant_wide::{affects, is_tenant_wide, still_used_by};
use super::removal::{Cleanup, Removal};
use super::undo::{undo, UndoOutcome, DEVICE_KEPT_ON_LIST, STILL_DELETING};
use super::{foundry, hunting, identity, juice, juice_waf, ledger, licenses, perception, secops, steps, stop, targets, LabContext, StepCtx};
use crate::api::{Api, Method};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Residual {
    pub label: String,
    pub reason: String,
    pub portal_url: Option<String>,
}

/// How one item a cleanup left is shown, and whether it makes the result
/// "not clean". The window's `residualKind` (src/cleanup.ts) gives the same
/// answer for the same item: both are checked against
/// testdata/residual-kinds.json.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ResidualKind {
    /// Still costs money and was not kept on purpose.
    Bad,
    /// Azure accepted the delete and is still at it.
    Pending,
    /// Whether it is fine could not be checked (the bill, a grant, a place).
    Unknown,
    /// Kept on purpose (Leave as is, or still used by another lab).
    Kept,
    /// Kept on purpose, and it still costs money.
    KeptBilling,
    /// Found, not the lab's to remove: said so the person knows.
    Note,
    /// A setting you turned on yourself for the lab, which only you can turn
    /// off and which costs money while it is on: a reminder, not a failure,
    /// but never "nothing billable is left".
    LeftOn,
    /// A change only a Microsoft portal can undo: a reminder, not a failure.
    Portal,
    /// Could not be removed.
    Failed,
}

/// Before the reason of a setting you turned on yourself for the lab and
/// only you can turn off, which costs money while it is on. A mark, so a
/// raw string: the whole reason is the text the window knows.
pub const LEFT_ON: &str = r"Left on:";

/// Before the reason of a kept item that still costs money.
pub const KEPT_BILLING: &str = "Kept: you chose to leave it, and it still costs money.";

/// Dehydrate's line for Perception left on by choice; with `still_billing`,
/// as the billing check words it once it found pay-as-you-go still enabled.
pub fn perception_kept(still_billing: bool) -> String {
    let affects = affects("perception").0;
    if still_billing {
        format!("Kept: you chose to leave it, and it still costs money. {affects} Remind me to turn it off: it stays on this list while pay-as-you-go is enabled.")
    } else {
        format!("Kept: you chose to leave it. {affects} Remind me to turn it off: it stays on this list while pay-as-you-go is enabled.")
    }
}

/// Whether a kept line is one the person chose (a tenant-wide change left
/// as it is, Front Door kept). One kept for another lab that still uses the
/// thing is not: nobody was asked, and it bills for that lab.
pub fn kept_by_choice(reason: &str) -> bool {
    // A raw string: how such a line starts is a mark, not a text of its own.
    reason.starts_with(r"Kept: you chose to leave it") || reason == juice_waf::HOME_KEPT
}

/// A line kept by choice whose thing the billing check found still costing
/// money: the same line, saying so first. Perception's and Front Door's are
/// whole texts of their own; the others are sentences the window knows one
/// by one.
pub fn kept_and_billing(reason: &str) -> String {
    if reason == juice_waf::HOME_KEPT {
        return juice_waf::HOME_KEPT_BILLING.to_owned();
    }
    if reason == perception_kept(false) {
        return perception_kept(true);
    }
    let why = reason.trim_start_matches("Kept:").trim_start().trim_start_matches("you chose to leave it.").trim_start();
    if why.is_empty() {
        KEPT_BILLING.to_owned()
    } else {
        format!("{KEPT_BILLING} {why}")
    }
}

impl Residual {
    pub fn kind(&self) -> ResidualKind {
        let (label, reason) = (self.label.as_str(), self.reason.as_str());
        if reason.starts_with("Still costs money") {
            ResidualKind::Bad
        } else if reason.starts_with(STILL_DELETING) {
            ResidualKind::Pending
        } else if label.starts_with("Billing check: could not check") || label.starts_with(UNCHECKED) || reason.starts_with(PERCEPTION_OUT_OF_VIEW_START) {
            // Perception may still bill where you cannot read: not known to be fine.
            ResidualKind::Unknown
        } else if reason.starts_with(LEFT_ON) {
            ResidualKind::LeftOn
        } else if reason.starts_with("Kept:") {
            if reason.contains("still cost money") || reason.contains("still costs money") { ResidualKind::KeptBilling } else { ResidualKind::Kept }
        } else if reason.starts_with("Left as is") {
            ResidualKind::Note
        } else if self.portal_url.is_some() && !reason.starts_with(DEVICE_KEPT_ON_LIST) {
            // Not a device record Microsoft refused to delete, which carries
            // a link too: that line is told by how it starts, since its
            // advice is worded for the window or for the command line.
            ResidualKind::Portal
        } else {
            ResidualKind::Failed
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DehydrateReport {
    pub removed: Vec<String>,
    pub residuals: Vec<Residual>,
}

/// Where the last Dehydrate's count of items it could not remove is kept,
/// so Remove the tenant setup waits for a clean one, in any window or the
/// command line.
pub const NOT_REMOVED_KEY: &str = "lastDehydrateNotRemoved";
/// How many of those Azure was only still deleting.
pub const STILL_DELETING_KEY: &str = "lastDehydrateStillDeleting";
/// How many of those are places the last Dehydrate could not search: nothing
/// failed to delete there, the listing itself was refused or timed out.
pub const NOT_SEARCHED_KEY: &str = "lastDehydrateNotSearched";

/// Set while a Dehydrate runs: one that was cut off found and said nothing
/// of what is left, so it does not count as clean.
pub const UNFINISHED_KEY: &str = "lastDehydrateUnfinished";

/// Keeps what the last Dehydrate could not remove, for Remove the tenant setup.
pub fn record_not_removed(journal: &Journal, lab_id: &str, report: &DehydrateReport) -> Result<(), String> {
    journal.delete_output(lab_id, UNFINISHED_KEY)?;
    let deleting = report.residuals.iter().filter(|r| r.kind() == ResidualKind::Pending).count();
    journal.set_output(lab_id, NOT_REMOVED_KEY, &not_removed(report).to_string())?;
    journal.set_output(lab_id, STILL_DELETING_KEY, &deleting.to_string())?;
    journal.set_output(lab_id, NOT_SEARCHED_KEY, &not_searched(report).to_string())
}

/// A place a cleanup could not search (a listing refused or timed out), so
/// the lab may still have objects there. Grants only you can check in Entra
/// carry its link and are not counted: the setup is not needed to remove them.
fn is_unsearched(residual: &Residual) -> bool {
    residual.kind() == ResidualKind::Unknown && residual.label.starts_with(UNCHECKED) && residual.portal_url.is_none()
}

/// How many places a cleanup could not search.
pub fn not_searched(report: &DehydrateReport) -> usize {
    report.residuals.iter().filter(|r| is_unsearched(r)).count()
}

/// How many items a cleanup could not remove (not what was kept, left as is,
/// only a portal can undo, or a billing line): what makes it "Not clean".
pub fn not_removed(report: &DehydrateReport) -> usize {
    // Still being deleted, or a place not searched, counts too: Remove the
    // tenant setup waits until it is gone or searched. Grants only you can
    // check in Entra (they carry its link) do not: the setup is not needed
    // to remove them.
    report
        .residuals
        .iter()
        .filter(|r| matches!(r.kind(), ResidualKind::Failed | ResidualKind::Pending) || is_unsearched(r))
        .count()
}

/// Preview of what dehydration would do, newest change first.
pub fn dehydrate_preview(journal: &Journal, lab_id: &str) -> Result<Vec<journal::Entry>, String> {
    let mut entries = journal.open_entries(lab_id)?;
    entries.reverse();
    Ok(entries)
}

/// Which of the DNS records you add are on the lab's record, whose own
/// entry then says what to remove.
struct DnsOnRecord {
    juice: bool,
    waf: bool,
    targets: bool,
}

/// A Juice Shop home removed while its DNS step never finished: the records
/// you may have added still point at it, so say what to remove.
fn dns_reminder(step_id: &str, label: &str, lab: &LabContext, on_record: &DnsOnRecord) -> Option<Residual> {
    if let Some(zone) = targets::zone_of(label).filter(|_| step_id == juice::HOME_STEP) {
        return (!on_record.targets).then(|| targets::ns_reminder(zone));
    }
    if step_id == juice::HOME_STEP && !on_record.juice {
        let label = format!("DNS records for {}", juice::host_name(&lab.options)?);
        return Some(Residual { reason: juice::dns_remove_hint(&label), label, portal_url: Some(juice::CUSTOM_DOMAINS_DOC.into()) });
    }
    if step_id == juice_waf::HOME_STEP && !on_record.waf {
        let label = format!("DNS records for {}", juice_waf::host_name(&lab.options)?);
        return Some(Residual { reason: juice_waf::dns_hint(&label), label, portal_url: Some(juice_waf::FRONT_DOOR_DOC.into()) });
    }
    None
}

/// Adds a DNS reminder unless the report already has it: a home made of
/// several objects (Front Door's group and the agent's grant on its policy)
/// would otherwise list the same records once for each.
fn remind_once(report: &mut DehydrateReport, reminder: Option<Residual>) {
    if let Some(reminder) = reminder.filter(|r| !report.residuals.iter().any(|x| x.label == r.label)) {
        report.residuals.push(reminder);
    }
}

/// Why a removal pass stops before its next item: another computer took the
/// lab over, or (after `error`) the network or the sign-in was lost.
pub(crate) fn halt_reason(lab_id: &str, error: Option<&str>) -> Option<String> {
    if let Some(why) = stop::taken(lab_id) {
        return Some(why);
    }
    error.filter(|e| access_lost(e)).map(|e| format!("the network or your sign-in was lost ({})", readable_message(e).trim_end_matches('.')))
}

/// The residual for what a stopped removal pass did not try.
pub(crate) fn not_tried(why: &str, again: &str) -> Residual {
    Residual {
        label: "The rest of the lab's changes".into(),
        reason: format!("Not tried: {why}. They stay on the record: {again} once that is fixed, and it picks up from there."),
        portal_url: None,
    }
}

/// True when everything the lab still records is a tenant-wide change you
/// chose to keep: the lab's own objects are gone, so its setup can be
/// removed and the lab forgotten.
pub fn only_kept_left(journal: &Journal, lab_id: &str) -> Result<bool, String> {
    // Perception's reminder is never dropped while it may still bill.
    Ok(journal.open_entries(lab_id)?.iter().all(|e| is_tenant_wide(e) && e.step_id != "perception"))
}

/// Why the tenant setup cannot be removed yet, or None when it can.
pub fn setup_removal_blocker(journal: &Journal, lab_id: &str) -> Result<Option<String>, String> {
    if only_kept_left(journal, lab_id)? {
        return not_clean(journal, lab_id);
    }
    let open = journal.open_entries(lab_id)?;
    if open.iter().all(is_tenant_wide) {
        // Only Perception's reminder stands in the way.
        return Ok(Some("Perception pay-as-you-go is still on for this lab. Turn it off in the Defender portal (Perception > Settings), choose Dehydrate lab again so the app sees it is off, then remove the tenant setup.".into()));
    }
    Ok(Some("Dehydrate the lab first: this computer still records objects of the lab that are not removed yet.".into()))
}

/// Why the tenant setup must stay: the last Dehydrate left items it could
/// not remove, and removing the setup takes away the access that needs.
pub fn not_clean(journal: &Journal, lab_id: &str) -> Result<Option<String>, String> {
    if journal.output(lab_id, UNFINISHED_KEY)?.is_some() {
        return Ok(Some("The last Dehydrate did not finish, so the lab may still have objects. Choose Dehydrate lab again; removing the tenant setup takes away the access that needs.".into()));
    }
    let count = |key: &str| -> Result<usize, String> { Ok(journal.output(lab_id, key)?.and_then(|n| n.parse::<usize>().ok()).unwrap_or(0)) };
    let (left, deleting, unsearched) = (count(NOT_REMOVED_KEY)?, count(STILL_DELETING_KEY)?, count(NOT_SEARCHED_KEY)?);
    let failed = left.saturating_sub(deleting).saturating_sub(unsearched);
    Ok(if failed > 0 && unsearched > 0 {
        Some(format!("The last Dehydrate was not clean: {failed} item(s) could not be removed, and {unsearched} place(s) could not be searched, so the lab may still have objects there. Dehydrate again until it ends clean; removing the tenant setup takes away the access that needs."))
    } else if failed > 0 {
        Some(format!("The last Dehydrate was not clean: {failed} item(s) could not be removed. Dehydrate again until it ends clean; removing the tenant setup takes away the access that needs."))
    } else if unsearched > 0 {
        Some(format!("The last Dehydrate could not search {unsearched} place(s), so the lab may still have objects there. Choose Dehydrate lab again so the app can search them; removing the tenant setup takes away the access that needs."))
    } else if left > 0 {
        Some(format!("Azure is still deleting {left} item(s) from the last Dehydrate. Wait about 15 minutes, choose Dehydrate lab again so the app sees they are gone, then remove the tenant setup."))
    } else {
        None
    })
}

/// A policy that stays on (kept, or handed to another lab) no longer targets
/// this lab's group, which Dehydrate deletes. Left as is when the lab group is
/// its only target: Microsoft needs at least one.
async fn drop_lab_group_target(lab: &LabContext, api: &dyn Api, journal: &Journal, entry: &journal::Entry) -> Result<(), String> {
    if let Change::Patched { url, applied, .. } = &entry.change {
        if let (Some(_), Some(group)) = (applied.get("includeTargets"), journal.output(&lab.lab_id, "groupId")?) {
            // The policy is gone already: nothing targets the lab group.
            let Some(current) = api.get_opt(url).await? else { return Ok(()) };
            let all = current.get("includeTargets").and_then(serde_json::Value::as_array).cloned().unwrap_or_default();
            let targets: Vec<serde_json::Value> = all.iter().filter(|t| t.get("id").and_then(serde_json::Value::as_str) != Some(group.as_str())).cloned().collect();
            if !targets.is_empty() && targets.len() < all.len() {
                api.call(Method::Patch, url, Some(serde_json::json!({ "@odata.type": applied.get("@odata.type").cloned().unwrap_or_default(), "includeTargets": targets }))).await?;
            }
        }
    }
    Ok(())
}

/// Keep the change if another lab still uses it, handing it to that lab.
async fn keep_for_other_lab(lab: &LabContext, api: &dyn Api, journal: &Journal, entry: &journal::Entry, report: &mut DehydrateReport) -> Result<bool, String> {
    let Some(other) = still_used_by(lab, journal, entry)? else { return Ok(false) };
    // The policy stays on for the other lab, but this lab's group leaves it.
    drop_lab_group_target(lab, api, journal, entry).await?;
    journal.transfer(entry.id, &other)?;
    report.residuals.push(Residual {
        label: entry.change.label().to_owned(),
        reason: format!("Kept: still used by lab {other}. It is removed when you dehydrate {other}."),
        portal_url: None,
    });
    Ok(true)
}

/// The engine's part of Dehydrate, for the engine's tests: undoes the lab,
/// newest change first, in the passes the app runs. Tenant-wide changes whose
/// step is in `keep` are left as they are (the user chose so) and closed in
/// the record. Failures don't stop the run; they come back as residuals with
/// the object and the next action. The app runs the same passes through
/// commands::dehydrate::dehydrate_everything, which also removes what
/// carries the lab's marker between them; a commands test covers that order.
#[cfg(test)]
pub async fn dehydrate<F>(lab: &LabContext, api: &dyn Api, journal: &Journal, keep: &[String], mut notify: F) -> Result<DehydrateReport, String>
where
    F: FnMut(String) + Send,
{
    let mut teardown = Teardown::start(journal, &lab.lab_id)?;
    teardown.undo(lab, api, journal, keep, &mut notify, Pass::Lab).await?;
    teardown.undo(lab, api, journal, keep, &mut notify, Pass::Operator).await?;
    teardown.finish(lab, api, journal).await
}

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
fn own_button(again: &str) -> &str {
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
                Ok(Some(app)) if super::naming::lab_of(&app) == id => adopt(juice_waf::HOME_STEP, label, url)?,
                Ok(None) if lab.options.juice_waf && !others_use_it => adopt(juice_waf::HOME_STEP, label, url)?,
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

/// Before the label of an item Dehydrate could not check: the result is
/// then Not confirmed clean.
pub const UNCHECKED: &str = "Could not check: ";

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

/// Which recorded changes a Dehydrate pass undoes. Your own admin roles
/// and subscription Owner go last: every other delete (and the removal of
/// objects made on other computers, between the passes) may need them.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pass {
    Lab,
    Operator,
}

/// A kept Perception reminder that closed: billing is not found any more.
const PERCEPTION_OFF: &str = "Perception pay-as-you-go is no longer billed in any subscription you can read (turned off, or its resource group was deleted)";

/// How [`PERCEPTION_OUT_OF_VIEW`] starts: what marks it as "could not check".
pub const PERCEPTION_OUT_OF_VIEW_START: &str = "Could not find where Perception pay-as-you-go bills";
/// Perception still answers, but its billing is not where you can read it.
const PERCEPTION_OUT_OF_VIEW: &str = "Could not find where Perception pay-as-you-go bills (it may be a subscription you cannot read), and Perception still answers, so it may still cost money. Check Perception > Settings in the Defender portal; this reminder stays until Perception is off.";

/// The line for your admin roles and Owner, held back while something above
/// is not removed yet. Only waiting for Azure to finish, or a place that
/// could not be searched, is no failure: the line is then a note. Only an
/// item that failed makes it one, and then the count names the failed items
/// alone.
fn roles_held(report: &DehydrateReport) -> Residual {
    let count = |kind| report.residuals.iter().filter(|r| r.kind() == kind).count();
    let (failed, deleting, unsearched) = (count(ResidualKind::Failed), count(ResidualKind::Pending), not_searched(report));
    let reason = match (failed, unsearched) {
        (0, 0) => {
            let left = not_removed(report);
            format!("Left as is for now: Azure is still deleting the {left} item(s) above, and a retry may need these roles. Choose Dehydrate lab again in 15 minutes: it confirms those are gone and removes these roles last.")
        }
        (0, _) if deleting == 0 => {
            format!("Left as is for now: {unsearched} place(s) above could not be searched, and removing what the lab may still have there needs these roles. Choose Dehydrate lab again once those places can be read: it searches them and removes these roles last.")
        }
        (0, _) => {
            format!("Left as is for now: Azure is still deleting {deleting} item(s) above and {unsearched} place(s) could not be searched, and a retry may need these roles. Choose Dehydrate lab again in 15 minutes: it confirms those items are gone, searches those places and removes these roles last.")
        }
        (_, 0) => {
            format!("Kept for now: removing the {failed} item(s) above may still need them. They are removed last, by the Dehydrate that removes everything else: fix those items, then choose Dehydrate lab again.")
        }
        _ => {
            format!("Kept for now: removing the {failed} item(s) above may still need them, and {unsearched} place(s) could not be searched. They are removed last, by the Dehydrate that removes everything else: fix those items, then choose Dehydrate lab again.")
        }
    };
    Residual { label: "Your admin roles and subscription Owner".into(), reason, portal_url: None }
}

/// A tenant-wide setting you chose to leave: it stays on the record, so it
/// can still be undone later from Dehydrate, and the lab group is taken out
/// of it.
async fn keep_setting(lab: &LabContext, api: &dyn Api, journal: &Journal, entry: &journal::Entry, report: &mut DehydrateReport) -> Result<(), String> {
    let label = entry.change.label().to_owned();
    if let Err(e) = drop_lab_group_target(lab, api, journal, entry).await {
        crate::activitylog::write(&lab.lab_id, "error", &entry.step_id, &format!("Dehydrate: could not take the lab group out of {label}: {e}"));
    }
    // Perception keeps billing: its reminder stays open while it is
    // enabled, and closes once you have turned it off.
    if entry.step_id == "perception" {
        match secops::perception_billing_state(api).await {
            Ok(secops::PerceptionBilling::Off) => {
                journal.mark_undone(entry.id)?;
                report.removed.push(PERCEPTION_OFF.into());
            }
            Ok(secops::PerceptionBilling::OutOfView) => {
                let portal_url = match &entry.change {
                    Change::Manual { portal_url, .. } => Some(portal_url.clone()),
                    _ => None,
                };
                report.residuals.push(Residual { label, reason: PERCEPTION_OUT_OF_VIEW.into(), portal_url });
            }
            _ => report.residuals.push(Residual { label, reason: perception_kept(false), portal_url: None }),
        }
        return Ok(());
    }
    let reason = match entry.step_id.as_str() {
        juice::HOME_STEP if targets::is_zone(&entry.change) => targets::ZONE_KEPT.to_owned(),
        juice::HOME_STEP => juice::HOME_KEPT.to_owned(),
        juice_waf::HOME_STEP => juice_waf::HOME_KEPT.to_owned(),
        step => format!("Kept: you chose to leave it. {} You can undo it later from Dehydrate.", affects(step).0),
    };
    report.residuals.push(Residual { label, reason, portal_url: None });
    Ok(())
}

/// What came of undoing one change in a Dehydrate.
enum Undone {
    As(Result<UndoOutcome, String>),
    /// Perception, which only you can turn off, still bills or may: said, and
    /// its reminder stays on the record.
    StillBilling(Residual),
}

/// Undoes one change. The changes made in a portal have their own way back;
/// everything else goes through [`undo`]. `all_gone`: everything before it
/// was removed.
async fn undo_for_dehydrate(lab: &LabContext, api: &dyn Api, journal: &Journal, entry: &journal::Entry, keep: &[String], all_gone: bool) -> Result<Undone, String> {
    // Whether a home whose DNS records you added stays: you chose to keep it, and it is there.
    let home_stays = |step: &str| Ok::<bool, String>(keep.iter().any(|s| s == step) && journal.open_entries(&lab.lab_id)?.iter().any(|e| e.step_id == step));
    Ok(Undone::As(match (&entry.change, entry.step_id.as_str()) {
        // A license borrowed from a sample user: given back once a seat is
        // free. Until everything else is removed, a seat may still be held.
        (Change::Patched { url, prior, .. }, _) if licenses::is_borrow(&entry.change) => licenses::give_back(api, url, prior, all_gone).await,
        // The policy was made in the portal (the app lacked permission then),
        // but it carries the lab's name: find it and delete it.
        (Change::Manual { undo_hint, portal_url, .. }, "mde-onboarding") => match delete_named_edr_policy(api, &lab.lab_id).await {
            Ok(true) => Ok(UndoOutcome::Removed),
            Ok(false) => Ok(UndoOutcome::Manual(undo_hint.clone(), portal_url.clone())),
            // Keep the entry open so the next dehydrate retries the delete.
            Err(e) => Err(format!("Could not delete '{}' yet ({e}). Dehydrate again to retry.", super::steps::edr_policy_name(&lab.lab_id))),
        },
        // Labs recorded before 0.3.21 carry an older wording.
        (Change::Manual { portal_url, .. }, "defender-portal") => Ok(UndoOutcome::Manual(secops::DEFENDER_PORTAL_UNDO.into(), portal_url.clone())),
        // Juice Shop's DNS records keep working while its home stays.
        (Change::Manual { label, portal_url, .. }, "juice-dns") => Ok(if home_stays(juice::HOME_STEP)? {
            UndoOutcome::Drifted(juice::DNS_KEPT.into())
        } else {
            UndoOutcome::Manual(juice::dns_remove_hint(label), portal_url.clone())
        }),
        // The NS records of DVWA and WebGoat point at the zone in the same home.
        (Change::Manual { label, portal_url, .. }, targets::DNS_STEP) => Ok(if home_stays(juice::HOME_STEP)? {
            UndoOutcome::Drifted(targets::NS_KEPT.into())
        } else {
            UndoOutcome::Manual(targets::ns_remove_hint(label), portal_url.clone())
        }),
        // The WAF host name's records keep working while Front Door stays;
        // a new Front Door keeps the CNAME's value too.
        (Change::Manual { label, portal_url, .. }, juice_waf::DNS_STEP) => Ok(if home_stays(juice_waf::HOME_STEP)? {
            UndoOutcome::Drifted(juice_waf::DNS_KEPT.into())
        } else {
            UndoOutcome::Manual(juice_waf::dns_hint(label), portal_url.clone())
        }),
        // Perception bills until it is turned off in the portal: the entry
        // stays open (a reminder) while pay-as-you-go is still enabled.
        (Change::Manual { label, undo_hint, portal_url }, "perception") => {
            let reason = match secops::perception_billing_state(api).await {
                Ok(secops::PerceptionBilling::Off) => return Ok(Undone::As(Ok(UndoOutcome::Removed))),
                Err(e) => return Ok(Undone::As(Err(format!("Could not check whether Perception still bills: {e}")))),
                Ok(secops::PerceptionBilling::OutOfView) => PERCEPTION_OUT_OF_VIEW.into(),
                Ok(secops::PerceptionBilling::On(where_)) => format!("Still costs money: Perception pay-as-you-go is still enabled ({where_}). {undo_hint}"),
            };
            return Ok(Undone::StillBilling(Residual { label: label.clone(), reason, portal_url: Some(portal_url.clone()) }));
        }
        _ => undo(api, Some(&lab.lab_id), &entry.change, true).await,
    }))
}

/// One Dehydrate, in passes: `undo` for each pass, then `finish`.
pub struct Teardown {
    touched: std::collections::BTreeSet<String>,
    pub report: DehydrateReport,
    /// Set once a pass stopped early (network or sign-in lost, or another
    /// computer took the lab over): the passes after it try nothing.
    pub halted: Option<String>,
}

impl Teardown {
    pub fn start(journal: &Journal, lab_id: &str) -> Result<Self, String> {
        journal.set_output(lab_id, UNFINISHED_KEY, "yes")?;
        Ok(Self { touched: dehydrate_preview(journal, lab_id)?.into_iter().map(|e| e.step_id).collect(), report: DehydrateReport { removed: vec![], residuals: vec![] }, halted: None })
    }

    pub async fn undo<F>(&mut self, lab: &LabContext, api: &dyn Api, journal: &Journal, keep: &[String], notify: &mut F, pass: Pass) -> Result<(), String>
    where
        F: FnMut(String) + Send,
    {
        if self.halted.is_some() {
            return Ok(());
        }
        let report = &mut self.report;
        // Borrowed licenses go back in the last pass too: only once the lab's
        // users, also those made on other computers, are gone is a seat free.
        let last = |e: &journal::Entry| e.step_id == "operator-roles" || licenses::is_borrow(&e.change);
        // The reminder about Defender for Servers is not undone here: the
        // end says it, once the servers are gone and while the plan is on,
        // and only a Dehydrate that ends clean closes it.
        let mut order: Vec<journal::Entry> = dehydrate_preview(journal, &lab.lab_id)?.into_iter().filter(|e| last(e) == (pass == Pass::Operator) && !identity::is_plan_reminder(e)).collect();
        // Perception's billing is checked last of the lab's changes: when it
        // bills to the lab's resource group, deleting that group ends it, so
        // an earlier check would report billing that is about to stop.
        order.sort_by_key(|e| e.step_id == "perception");
        // Your roles go only once everything else is gone: a retried delete
        // or purge may still need them.
        if pass == Pass::Operator && not_removed(report) > 0 {
            let before = order.len();
            order.retain(|e| keep.iter().any(|s| s == &e.step_id) || licenses::is_borrow(&e.change));
            if order.len() < before {
                report.residuals.push(roles_held(report));
            }
        }
        // Records added before this lab (found by the DNS step, so not on its
        // record) still need removing once the Juice Shop home goes.
        let on = |step: &str| order.iter().any(|e| e.step_id == step);
        let on_record = DnsOnRecord { juice: on("juice-dns"), waf: on(juice_waf::DNS_STEP), targets: on(targets::DNS_STEP) };
        let mut removal = Removal::new(Cleanup::Dehydrate, &lab.lab_id, api, journal);
        for entry in order {
            if !removal.goes_on() {
                break;
            }
            let other_labs = match keep_for_other_lab(lab, api, journal, &entry, report).await {
                Ok(kept) => kept,
                Err(e) => {
                    // Another lab may rely on it: leave it, say why, and go on with the rest.
                    crate::activitylog::write(&lab.lab_id, "error", &entry.step_id, &format!("Dehydrate: could not hand {} to the other lab: {e}", entry.change.label()));
                    report.residuals.push(Residual { label: entry.change.label().to_owned(), reason: format!("Not removed: another lab may still use it, and handing it over failed ({}). Dehydrate again to retry.", readable_message(&e)), portal_url: None });
                    true
                }
            };
            if other_labs {
                continue;
            }
            if is_tenant_wide(&entry) && keep.iter().any(|s| s == &entry.step_id) {
                keep_setting(lab, api, journal, &entry, report).await?;
                continue;
            }
            notify(format!("Removing {}…", entry.change.label()));
            let outcome = match undo_for_dehydrate(lab, api, journal, &entry, keep, not_removed(report) == 0).await? {
                Undone::As(outcome) => outcome,
                Undone::StillBilling(residual) => {
                    report.residuals.push(residual);
                    continue;
                }
            };
            if removal.apply(&entry, outcome, report, notify)? {
                // The lab group is gone, and the lab's list of grants with it:
                // its id no longer stands for a list that can be read.
                if matches!(&entry.change, Change::Created { delete_url, .. } if entry.step_id == "lab-group" && delete_url.contains("/groups/") && !delete_url.contains("/members")) {
                    journal.delete_output(&lab.lab_id, "groupId")?;
                }
                remind_once(report, dns_reminder(&entry.step_id, entry.change.label(), lab, &on_record));
            }
        }
        let finished = removal.finish(report, notify).await?;
        for item in finished.gone {
            remind_once(report, dns_reminder(&item.step_id, &item.label, lab, &on_record));
        }
        self.halted = finished.halted;
        Ok(())
    }

    pub async fn finish(mut self, lab: &LabContext, api: &dyn Api, journal: &Journal) -> Result<DehydrateReport, String> {
        let touched = std::mem::take(&mut self.touched);
        let mut report = self.report;
        if self.halted.is_none() {
            check_agent_identity_gone(lab, api, journal, &mut report, "Choose Dehydrate lab again.").await?;
        }
        identity_gone(lab, api, journal, &mut report, "Choose Dehydrate lab again.").await?;
        home_group_gone(lab, api, &mut report).await;
        // Defender for Servers, turned on for the whole subscription because
        // the lab's servers needed it: said once they are gone, while it is on.
        let reminders = match identity::plan_left_on(api, journal, &lab.lab_id, &lab.subscription_id).await? {
            Some((line, entries)) => {
                report.residuals.push(line);
                entries
            }
            None => vec![],
        };
        if report.residuals.iter().all(|r| (r.portal_url.is_some() && !r.reason.starts_with(DEVICE_KEPT_ON_LIST)) || r.reason.starts_with("Left as is") || r.reason.starts_with("Kept:")) {
            // The Dehydrate that ends the lab has said it: the reminder goes
            // with the lab's record. One that is not clean keeps it, so the
            // one that is says it again.
            for entry in reminders {
                journal.mark_undone(entry)?;
            }
            journal.reset_lab(&lab.lab_id)?;
            // The lab's VM is gone: its Defender records, kept for 30 days
            // under the same name, no longer count for the next one.
            journal.set_output(&lab.lab_id, hunting::VM_BUILT_AT, &chrono::Utc::now().to_rfc3339())?;
        } else {
            // Partly undone: each step whose changes are all undone says so,
            // so the plan does not keep showing it as built.
            let open: std::collections::BTreeSet<String> = dehydrate_preview(journal, &lab.lab_id)?.into_iter().map(|e| e.step_id).collect();
            for step in touched.difference(&open) {
                journal.set_step(&lab.lab_id, step, StepState::Pending, "Undone by Dehydrate.")?;
            }
            // Front Door is gone, so its host name is no longer validated or
            // connected: those two steps record nothing and would stay Done.
            if touched.contains(juice_waf::HOME_STEP) && !open.contains(juice_waf::HOME_STEP) {
                juice_waf::host_steps_start_over(journal, &lab.lab_id, "Undone by Dehydrate.", "Undone by Dehydrate.")?;
            }
            // What you confirmed was about what Dehydrate has now undone:
            // the next Hydrate asks again (Perception set up, agents approved).
            for (key, _) in journal.outputs(&lab.lab_id)? {
                if key.strip_prefix("attested:").is_some_and(|step| !open.contains(step)) {
                    journal.delete_output(&lab.lab_id, &key)?;
                }
            }
            // With the resource group gone, so is what was built in it (the
            // VM, its disk and network), which has no entry of its own.
            if !open.contains("resource-group") {
                let built = built_steps(journal, &lab.lab_id)?;
                for step in BILLABLE_STEPS.iter().filter(|s| built.iter().any(|b| b == *s) && !open.contains(**s)) {
                    journal.set_step(&lab.lab_id, step, StepState::Pending, "Undone by Dehydrate.")?;
                }
                for key in [secops::VERIFIED_KEY, "defenderPortalWorkspace"] {
                    journal.delete_output(&lab.lab_id, key)?;
                }
                journal.set_output(&lab.lab_id, hunting::VM_BUILT_AT, &chrono::Utc::now().to_rfc3339())?;
            }
            super::scenarios::forget_signals(journal, &lab.lab_id)?;
            super::scenarios::forget_resets(journal, &lab.lab_id)?;
            super::identity::forget(journal, &lab.lab_id)?;
        }
        Ok(report)
    }
}

/// Once Dehydrate removed the Juice Shop home, its empty resource group
/// goes too; if it cannot, it is named (it costs nothing).
async fn home_group_gone(lab: &LabContext, api: &dyn Api, report: &mut DehydrateReport) {
    if lab.subscription_id.is_empty() {
        return;
    }
    let homes = juice::Home::open_to(&lab.lab_id, &lab.subscription_id);
    let Some(home) = homes.iter().find(|home| report.removed.contains(&home.label())) else { return };
    let label = format!("Resource group {}", home.group());
    match juice::remove_empty_home_group(api, home).await {
        Ok(Some(zones)) => {
            report.removed.push(label);
            // A zone this computer had no record of goes with the group.
            for zone in zones {
                remind_once(report, Some(targets::ns_reminder(&zone)));
            }
        }
        Ok(None) => report.residuals.push(Residual { label, reason: "Left as is: it holds something other than Juice Shop's home, or the app did not make it. It costs nothing while empty.".into(), portal_url: None }),
        Err(e) => {
            crate::activitylog::write(&lab.lab_id, "error", juice::HOME_STEP, &format!("Dehydrate: could not delete {label}: {e}"));
            report.residuals.push(Residual { label, reason: "Left as is: it is empty and costs nothing. Delete it in the Azure portal when you like.".into(), portal_url: None });
        }
    }
}

/// Once the lab's Active Directory servers are gone, Defender for
/// Identity's record of the domain controller's sensor is deleted too, and
/// the records Defender for Endpoint keeps are named.
///
/// `again` is the running cleanup's own advice, a whole sentence ("Choose
/// Save cost again."). When Azure still has the group, or the group cannot
/// be read, the sensor record stays and the result says so: a place that
/// was not read never ends as Clean, and the lab's record (with the note of
/// the sensor) is kept for the next try.
pub(super) async fn identity_gone(lab: &LabContext, api: &dyn Api, journal: &Journal, report: &mut DehydrateReport, again: &str) -> Result<(), String> {
    // The record says the servers are gone; Azure has the last word. A group
    // this record does not hold (built from another computer and not read
    // just now) may still run: its sensor stays with its domain controller.
    let id = &lab.lab_id;
    // A domain built from another computer: this one never noted its sensor.
    // Once this run removed the domain's group, the sensor is looked up by
    // the domain controller's name, so its record is deleted or named too.
    if journal.output(id, super::identity::SENSOR_ID_KEY)?.is_none() && report.removed.iter().any(|label| label.contains(&super::identity::rg_name(id))) {
        journal.set_output(id, super::identity::SENSOR_ID_KEY, super::identity::SENSOR_BUILT_ELSEWHERE)?;
    }
    if journal.output(id, super::identity::SENSOR_ID_KEY)?.is_some() && !super::identity::on_record(journal, id)? && !lab.subscription_id.is_empty() {
        match api.get_opt(&super::identity::group_url(&lab.subscription_id, id)).await {
            Ok(None) => {}
            Ok(Some(group)) if group.pointer("/properties/provisioningState").and_then(Value::as_str) == Some("Deleting") => {}
            Ok(Some(_)) => {
                crate::activitylog::note(id, super::identity::SENSOR_STEP, "The lab's Active Directory servers are still in Azure, so Defender for Identity's record of the sensor stays.");
                // Said once: a delete of the group that failed has its own line already.
                if !names_identity_group(report, id) {
                    report.residuals.push(Residual { label: super::identity::group_label(id), reason: format!("{IDENTITY_STILL_THERE} {again}"), portal_url: None });
                }
                return Ok(());
            }
            Err(e) => {
                crate::activitylog::write(id, "error", super::identity::SENSOR_STEP, &format!("Could not read the lab's Active Directory resource group ({e}): Defender for Identity's record of the sensor stays until it can be read."));
                if !names_identity_group(report, id) {
                    // Advice in Azure's answer names the running cleanup's button, as its last sentence does.
                    let why = cleanup_reason(&e.to_string(), own_button(again));
                    let why = why.trim_end_matches('.');
                    let unread = format!("Not read ({why}), so the app did not delete Defender for Identity's record of the sensor: it stays while the lab's servers may still be in Azure.");
                    report.residuals.push(Residual { label: format!("{UNCHECKED}{}", super::identity::group_label(id)), reason: format!("{unread} {again}"), portal_url: None });
                }
                return Ok(());
            }
        }
    }
    let (removed, left) = super::identity::after_dehydrate(api, journal, &lab.lab_id).await?;
    report.removed.extend(removed);
    report.residuals.extend(left.into_iter().map(|(label, reason, portal_url)| Residual { label, reason, portal_url }));
    Ok(())
}

/// Said of the lab's Active Directory group when Azure still has it and this
/// computer's record does not hold it: the cleanup did not remove it.
const IDENTITY_STILL_THERE: &str = "Not removed: it is still in Azure, and this computer's record does not hold it. Defender for Identity's record of the sensor stays with its domain controller until the servers are gone.";

/// Whether the result already has a line about the lab's Active Directory group.
fn names_identity_group(report: &DehydrateReport, lab_id: &str) -> bool {
    let group = super::identity::rg_name(lab_id);
    report.residuals.iter().any(|r| r.label.contains(&group))
}

/// Once the lab's agent is deleted (with its Foundry resource or resource
/// group), Microsoft still keeps its Teams copies and its Entra agent
/// blueprints: every one the lab's name is on is deleted (see published.rs),
/// and one that could not be is named with where to delete it.
///
/// What this computer knows of the agent is kept until that is done, so a
/// cleanup that was cut off, or could not read them, leaves it to the next.
/// `again` is the running cleanup's own advice, a whole sentence.
pub(super) async fn check_agent_identity_gone(lab: &LabContext, api: &dyn Api, journal: &Journal, report: &mut DehydrateReport, again: &str) -> Result<(), String> {
    const IDENTITY: &str = "agentIdentityId";
    let id = &lab.lab_id;
    let identity = journal.output(id, IDENTITY)?.filter(|i| !i.is_empty());
    // Built on another computer, this one knows of no agent. When it removed
    // that lab's group or Foundry account (found by the lab's marker, under
    // the leftover search's own labels), it looks by the lab's name.
    let found_elsewhere = report.removed.iter().any(|r| r.starts_with("Azure resource group") || r.starts_with("Deleted Foundry account"));
    let made_here = identity.is_some() || journal.output(id, foundry::PUBLISHED_KEY)?.is_some();
    if lab.subscription_id.is_empty() || !(made_here || found_elsewhere) {
        return Ok(());
    }
    let button = own_button(again);
    let unread = |label: String, error: &str| {
        let why = cleanup_reason(error, button);
        let why = why.trim_end_matches('.');
        let said = format!("Not read ({why}), so copies of the lab's agent may still be listed there.");
        Residual { label: format!("{UNCHECKED}{label}"), reason: format!("{said} {again}"), portal_url: None }
    };
    // They stay while the agent answers in them: Azure says whether it is gone.
    match api.get_opt(&foundry::lab_account_url(lab)).await {
        Ok(None) => {}
        Ok(Some(_)) => return Ok(()),
        Err(e) => {
            report.residuals.push(unread(format!("Foundry resource {}", foundry::account_name(id, &lab.tenant_id)), &e.to_string()));
            return Ok(());
        }
    }
    let agent = foundry::lab_agent_name(journal, id).unwrap_or_else(|_| foundry::agent_name(id));
    let done = super::published::delete_after_agent(api, id, &lab.tenant_id, identity.as_deref(), &agent).await;
    if done.failed.is_empty() && done.unread.is_empty() {
        journal.delete_output(id, IDENTITY)?;
        journal.delete_output(id, foundry::PUBLISHED_KEY)?;
    }
    report.removed.extend(done.removed);
    report.residuals.extend(done.failed.into_iter().map(|(label, reason, portal)| Residual { label, reason, portal_url: Some(portal.into()) }));
    report.residuals.extend(done.unread.into_iter().map(|(label, error)| unread(label, &error)));
    Ok(())
}

/// Delete Intune EDR policies named for this lab. True when one was deleted.
async fn delete_named_edr_policy(api: &dyn Api, lab_id: &str) -> Result<bool, String> {
    let name = super::steps::edr_policy_name(lab_id);
    let policies = api
        .list(&format!("{}/beta/deviceManagement/configurationPolicies?$select=id,name", crate::api::GRAPH))
        .await
        .map_err(|e| e.to_string())?;
    let mut deleted = false;
    for p in policies.iter().filter(|p| p.get("name").and_then(serde_json::Value::as_str) == Some(name.as_str())) {
        let id = p.get("id").and_then(serde_json::Value::as_str).unwrap_or_default();
        api.delete(&format!("{}/beta/deviceManagement/configurationPolicies/{id}", crate::api::GRAPH)).await.map_err(|e| e.to_string())?;
        deleted = true;
    }
    Ok(deleted)
}
