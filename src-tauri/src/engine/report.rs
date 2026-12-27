//! What a cleanup reports: what it removed, what it left and why, and
//! whether that makes the lab clean.

use super::juice_waf;
use super::journal::Journal;
use super::tenant_wide::affects;
use super::undo::{DEVICE_KEPT_ON_LIST, STILL_DELETING};
use serde::{ser::SerializeStruct as _, Deserialize, Serialize};

/// An item a cleanup left, and why.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Residual {
    pub label: String,
    pub reason: String,
    pub portal_url: Option<String>,
}

/// With its kind, so the window and a script need not read the reason.
impl Serialize for Residual {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut fields = serializer.serialize_struct("Residual", 4)?;
        fields.serialize_field("label", &self.label)?;
        fields.serialize_field("reason", &self.reason)?;
        fields.serialize_field("portalUrl", &self.portal_url)?;
        fields.serialize_field("kind", &self.kind())?;
        fields.end()
    }
}

/// How one item a cleanup left is shown, and whether it makes the result
/// "not clean". The window reads it with each item (cleanup.ts).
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
    // Raw strings: how such a line starts is a mark, not a text of its own.
    // Front Door's stands in the record as the version that kept it worded it.
    reason.starts_with(r"Kept: you chose to leave it") || reason.starts_with(r"Kept: Front Door, its WAF policy and the agent's access stay,")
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

/// Before the label of an item Dehydrate could not check: the result is
/// then Not confirmed clean.
pub const UNCHECKED: &str = "Could not check: ";

/// How [`PERCEPTION_OUT_OF_VIEW`] starts: what marks it as "could not check".
pub const PERCEPTION_OUT_OF_VIEW_START: &str = "Could not find where Perception pay-as-you-go bills";
