//! What Dehydrate, Save cost, Remove Active Directory and the leftover
//! search share: applying what came of each undo to the lab's record and to
//! the report, and waiting for the Azure deletes that take long, together.

use super::journal::{Entry, Journal};
use super::report::{DehydrateReport, Residual};
use super::teardown::{halt_reason, not_tried};
use super::undo::{device_delete_refused, is_deleting, undo, UndoOutcome, DEVICE_DELETE_REFUSED, ENTRA_DEVICES, POLL, STILL_DELETING};
use super::{cleanup_reason, licenses, sweep};
use crate::api::Api;

/// The cleanup a removal belongs to: its lines name that cleanup's button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cleanup {
    Dehydrate,
    SaveCost,
    RemoveIdentity,
}

impl Cleanup {
    /// The cleanup's own retry as it reads after "choose" ("Save cost again").
    fn button(self) -> &'static str {
        match self {
            Cleanup::Dehydrate => "Dehydrate lab again",
            Cleanup::SaveCost => "Save cost again",
            Cleanup::RemoveIdentity => "Remove Active Directory again",
        }
    }

    /// The same as a sentence of its own.
    fn choose_button(self) -> &'static str {
        match self {
            Cleanup::Dehydrate => "Choose Dehydrate lab again",
            Cleanup::SaveCost => "Choose Save cost again",
            Cleanup::RemoveIdentity => "Choose Remove Active Directory again",
        }
    }

    /// What to do about a delete Azure is still at.
    fn look_later(self) -> &'static str {
        match self {
            Cleanup::Dehydrate => "Choose Dehydrate lab again in 15 minutes to confirm it is gone.",
            Cleanup::SaveCost => "Choose Save cost again in 15 minutes to confirm it is gone.",
            Cleanup::RemoveIdentity => "Choose Remove Active Directory again in 15 minutes to confirm it is gone.",
        }
    }

    /// What to do about a delete Azure stopped.
    fn after_stopped(self) -> &'static str {
        match self {
            Cleanup::Dehydrate => "Look at it in the Azure portal (its activity log says why the delete failed), then choose Dehydrate lab again.",
            Cleanup::SaveCost => "Look at it in the Azure portal (its activity log says why the delete failed), then choose Save cost again.",
            Cleanup::RemoveIdentity => "Look at it in the Azure portal (its activity log says why the delete failed), then choose Remove Active Directory again.",
        }
    }

    /// The activity log's line for an item that could not be removed.
    fn could_not_remove(self, label: &str, error: &str) -> String {
        match self {
            Cleanup::Dehydrate => format!("Dehydrate: could not remove {label}: {error}"),
            Cleanup::SaveCost => format!("Save cost: could not remove {label}: {error}"),
            Cleanup::RemoveIdentity => format!("Remove Active Directory: could not remove {label}: {error}"),
        }
    }

    /// The activity log's line for a pass that stopped early.
    fn stopped(self, why: &str) -> String {
        match self {
            Cleanup::Dehydrate => format!("Dehydrate stopped: {why}."),
            Cleanup::SaveCost => format!("Save cost stopped: {why}."),
            Cleanup::RemoveIdentity => format!("Remove Active Directory stopped: {why}."),
        }
    }
}

/// An Azure delete still running, checked again at the end of the pass.
pub(super) struct PendingDelete {
    pub(super) entry_id: i64,
    pub(super) step_id: String,
    pub(super) label: String,
    pub(super) url: String,
}

/// One pass over the lab's record: each change is undone in turn, and
/// [`Removal::finish`] waits for the slow Azure deletes together.
pub(super) struct Removal<'a> {
    cleanup: Cleanup,
    lab_id: &'a str,
    api: &'a dyn Api,
    journal: &'a Journal,
    pending: Vec<PendingDelete>,
    halted: Option<String>,
    /// The pass stopped because a delete lost the network or the sign-in.
    lost: bool,
}

/// How a pass ended.
pub(super) struct Finished {
    /// The slow deletes Azure finished.
    pub(super) gone: Vec<PendingDelete>,
    /// Why the pass stopped before its end, if it did.
    pub(super) halted: Option<String>,
}

impl<'a> Removal<'a> {
    pub(super) fn new(cleanup: Cleanup, lab_id: &'a str, api: &'a dyn Api, journal: &'a Journal) -> Self {
        Self { cleanup, lab_id, api, journal, pending: vec![], halted: None, lost: false }
    }

    /// Whether to go on with the next item: not once access was lost, or
    /// another computer took the lab over.
    pub(super) fn goes_on(&mut self) -> bool {
        if self.halted.is_none() {
            self.halted = halt_reason(self.lab_id, None);
        }
        self.halted.is_none()
    }

    /// Undoes one change and applies what came of it. True when it is removed.
    pub(super) async fn remove<F: FnMut(String) + Send>(&mut self, entry: &Entry, report: &mut DehydrateReport, notify: &mut F) -> Result<bool, String> {
        notify(format!("Removing {}…", entry.change.label()));
        let outcome = undo(self.api, Some(self.lab_id), &entry.change, true).await;
        self.apply(entry, outcome, report, notify)
    }

    /// Applies what came of undoing one change to the lab's record and to the
    /// report. True when it is removed.
    pub(super) fn apply<F: FnMut(String) + Send>(&mut self, entry: &Entry, outcome: Result<UndoOutcome, String>, report: &mut DehydrateReport, notify: &mut F) -> Result<bool, String> {
        let label = entry.change.label().to_owned();
        note_undo(self.journal, self.lab_id, entry.id, outcome.is_err())?;
        match outcome {
            Ok(UndoOutcome::Removed) => {
                self.journal.mark_undone(entry.id)?;
                report.removed.push(if licenses::is_borrow(&entry.change) { format!("Gave back: {label}") } else { label });
                return Ok(true);
            }
            Ok(UndoOutcome::Drifted(reason)) => {
                self.journal.mark_undone(entry.id)?;
                report.residuals.push(Residual { label, reason, portal_url: None });
            }
            Ok(UndoOutcome::Manual(hint, portal)) => {
                self.journal.mark_undone(entry.id)?;
                report.residuals.push(Residual { label, reason: hint, portal_url: Some(portal) });
            }
            Ok(UndoOutcome::Deleting(url)) => {
                notify(format!("Azure is deleting {label}; the app checks it again at the end."));
                self.pending.push(PendingDelete { entry_id: entry.id, step_id: entry.step_id.clone(), label, url });
            }
            // A stale Entra device record costs nothing. Deleting it needs the
            // lab app's Directory.AccessAsUser.All permission (added in 1.0.8)
            // and a device admin role. Kept open: the next run retries.
            Err(e) if device_delete_refused(&e) => report.residuals.push(Residual { label, reason: DEVICE_DELETE_REFUSED.into(), portal_url: Some(ENTRA_DEVICES.into()) }),
            Err(e) => {
                // Microsoft's full answer goes to the activity log; the line says what to do.
                crate::activitylog::write(self.lab_id, "error", &entry.step_id, &self.cleanup.could_not_remove(&label, &e));
                report.residuals.push(Residual { label, reason: cleanup_reason(&e, self.cleanup.button()), portal_url: None });
                // Each further delete would wait and fail the same way.
                self.halted = halt_reason(self.lab_id, Some(&e));
                self.lost = self.halted.is_some() && super::access_lost(&e);
            }
        }
        Ok(false)
    }

    /// Waits for the slow Azure deletes, which ran on meanwhile, together
    /// (unless access was lost: then they are said as taken and not read),
    /// and says what a stopped pass did not try.
    pub(super) async fn finish<F: FnMut(String) + Send>(self, report: &mut DehydrateReport, notify: &mut F) -> Result<Finished, String> {
        let gone = settle_deletes(self.lab_id, self.api, self.journal, self.pending, report, notify, self.cleanup, self.lost).await?;
        if let Some(why) = &self.halted {
            crate::activitylog::note(self.lab_id, "", &self.cleanup.stopped(why));
            report.residuals.push(not_tried(why, self.cleanup.choose_button()));
        }
        Ok(Finished { gone, halted: self.halted })
    }
}

/// Remembers which undos failed, so the leftover search and the billing
/// check look for those objects instead of trusting the record.
pub(super) fn note_undo(journal: &Journal, lab_id: &str, entry_id: i64, failed: bool) -> Result<(), String> {
    let key = sweep::undo_failed_key(entry_id);
    if failed {
        journal.set_output(lab_id, &key, &chrono::Utc::now().to_rfc3339())
    } else {
        journal.delete_output(lab_id, &key)
    }
}

/// Up to 25 minutes, for all the deletes still running together.
const PENDING_POLLS: u32 = 150;
/// Read back this many times in a row without Azure deleting it: the delete
/// stopped (Azure puts a resource whose delete failed back as it was).
const STOPPED_AFTER: u32 = 3;
/// Failed reads in a row (a minute) after which a delete Azure took is no
/// longer waited for: it is said as not read, never as still being deleted.
pub(super) const UNREAD_AFTER: u32 = 6;

/// How the wait for one Azure delete ended.
#[derive(Clone, Debug)]
enum Ended {
    Gone,
    /// Azure stopped deleting it: it still exists and still bills.
    Stopped,
    /// Nothing says whether it is gone. With what Microsoft answered, or
    /// nothing when the network or the sign-in was lost.
    Unread(Option<String>),
    /// Azure is still at it, 25 minutes on.
    Deleting,
}

/// Waits for Azure deletes (label and address) together, says each minute
/// what it waits for, and answers how each one ended, in the same order.
/// `gone` is called as soon as one is gone. `lost`: access was lost before
/// this wait. Then nothing is read: a read of Azure would not end the wait
/// at once either, but be tried for a minute for each item.
async fn wait_for_deletes<F, G>(api: &dyn Api, lab_id: &str, items: &[(&str, &str)], mut lost: bool, notify: &mut F, mut gone: G) -> Result<Vec<Ended>, String>
where
    F: FnMut(String) + Send,
    G: FnMut(usize) -> Result<(), String> + Send,
{
    /// One delete while it is waited for: reads in a row that found it not
    /// being deleted, reads in a row that failed, and how the wait ended.
    #[derive(Clone, Default)]
    struct Watch {
        idle: u32,
        unread: u32,
        ended: Option<Ended>,
    }
    let mut watches = vec![Watch::default(); items.len()];
    for poll in 0..PENDING_POLLS {
        if lost || watches.iter().all(|w| w.ended.is_some()) || halt_reason(lab_id, None).is_some() {
            break;
        }
        for (i, (_, url)) in items.iter().enumerate() {
            let watch = &mut watches[i];
            if watch.ended.is_some() {
                continue;
            }
            match api.get_opt(url).await {
                Ok(None) => {
                    gone(i)?;
                    watch.ended = Some(Ended::Gone);
                }
                Ok(Some(body)) => {
                    watch.unread = 0;
                    watch.idle = if is_deleting(&body) { 0 } else { watch.idle + 1 };
                    if watch.idle >= STOPPED_AFTER {
                        watch.ended = Some(Ended::Stopped);
                    }
                }
                Err(e) => {
                    let e = e.to_string();
                    // Every further read fails the same way.
                    if super::access_lost(&e) {
                        lost = true;
                        break;
                    }
                    // Asked again next time, for a minute: 25 minutes of failing
                    // reads would only end in "still being deleted", which no
                    // read confirmed.
                    watch.unread += 1;
                    if watch.unread >= UNREAD_AFTER {
                        watch.ended = Some(Ended::Unread(Some(e)));
                    }
                }
            }
        }
        let waiting: Vec<&str> = items.iter().zip(&watches).filter(|(_, w)| w.ended.is_none()).map(|((label, _), _)| *label).collect();
        if lost || waiting.is_empty() {
            break;
        }
        if poll % 6 == 0 {
            notify(format!("Waiting for Azure to finish deleting {} (this can take up to 25 minutes)…", waiting.join(", ")));
        }
        tokio::time::sleep(POLL).await;
    }
    Ok(watches.into_iter().map(|w| w.ended.unwrap_or(if lost { Ended::Unread(None) } else { Ended::Deleting })).collect())
}

/// Waits for the Azure deletes a pass left running. Each one gone is taken
/// off the lab's record. The others stay on it: one Azure is still deleting
/// is no failure (costs stop as it goes); one Azure stopped deleting, or
/// that could not be read, is. Returns the ones gone.
#[allow(clippy::too_many_arguments)]
pub(super) async fn settle_deletes<F>(
    lab_id: &str,
    api: &dyn Api,
    journal: &Journal,
    pending: Vec<PendingDelete>,
    report: &mut DehydrateReport,
    notify: &mut F,
    cleanup: Cleanup,
    lost: bool,
) -> Result<Vec<PendingDelete>, String>
where
    F: FnMut(String) + Send,
{
    let items: Vec<(&str, &str)> = pending.iter().map(|p| (p.label.as_str(), p.url.as_str())).collect();
    let ended = wait_for_deletes(api, lab_id, &items, lost, notify, |i| journal.mark_undone(pending[i].entry_id)).await?;
    let mut gone = vec![];
    for (item, ended) in pending.into_iter().zip(ended) {
        let (level, line, reason) = match ended {
            Ended::Gone => {
                report.removed.push(item.label.clone());
                gone.push(item);
                continue;
            }
            Ended::Stopped => (
                "error",
                format!("Azure stopped deleting {}: it still exists.", item.label),
                format!("{} {}", "Azure stopped deleting it, so it still exists and still costs what it cost before.", cleanup.after_stopped()),
            ),
            Ended::Unread(why) => (
                "error",
                format!("Azure took the delete of {}, but the app could not read whether it is gone.", item.label),
                leftover_unread(why.as_deref(), cleanup.button()),
            ),
            Ended::Deleting => (
                "warn",
                format!("{} is still being deleted by Azure.", item.label),
                format!("{STILL_DELETING} {} {}", "Azure is still deleting it; this can take half an hour, and costs stop as it goes.", cleanup.look_later()),
            ),
        };
        crate::activitylog::write(lab_id, level, &item.step_id, &line);
        // Not known to be on its way out: the leftover search looks for it
        // instead of trusting the record.
        if level == "error" {
            note_undo(journal, lab_id, item.entry_id, true)?;
        }
        report.residuals.push(Residual { label: item.label, reason, portal_url: None });
    }
    Ok(gone)
}

/// Why a leftover Azure is still deleting stays on the list, naming the
/// button (or command) that looks again.
pub(crate) fn leftover_still_deleting(again: &str) -> String {
    format!("{STILL_DELETING} {} {}", "Azure is still deleting it; this can take half an hour, and costs stop as it goes.", named("Choose Dehydrate lab again in 15 minutes to confirm it is gone.", again))
}

/// One of Dehydrate's sentences with the button (or command) of another
/// cleanup in it. The window knows the sentence in Dehydrate's wording and
/// puts that button's name in, so it reads right in every language.
fn named(sentence: &str, again: &str) -> String {
    sentence.replace("Dehydrate lab again", again)
}

/// What became of the leftovers Azure was still deleting.
#[derive(Default)]
pub(crate) struct Settled {
    pub(crate) gone: Vec<String>,
    /// Label and why: Azure is still at it.
    pub(crate) deleting: Vec<(String, String)>,
    /// Label and why: Azure stopped, so it still exists.
    pub(crate) stopped: Vec<(String, String)>,
    /// Label and why: Azure took the delete, and then could not be read, so
    /// nothing says whether it is gone.
    pub(crate) unread: Vec<(String, String)>,
}

/// Said of a leftover, or of a change on the lab's record, whose delete
/// Azure took, when Azure could then not be read: not "still being
/// deleted", which no read confirmed. `why`: what Microsoft said, or nothing
/// when the network or the sign-in was lost (the item that lost it says
/// what happened). Each sentence is its own text, with what Microsoft said
/// closed as a sentence between them.
pub(crate) fn leftover_unread(why: Option<&str>, again: &str) -> String {
    let look = named("Choose Dehydrate lab again once Azure can be read: it looks again.", again);
    match why {
        None => format!("{} {look}", "Azure took the delete, but the network or your sign-in was lost before the app could read whether it is gone."),
        // Advice that comes with Microsoft's answer names this cleanup's retry too, not Hydrate's.
        Some(why) => format!("{} {} {look}", "Azure took the delete, but the app could not read whether it is gone.", super::closed(&crate::api::clip(&super::cleanup_reason(why, again), 300))),
    }
}

/// Waits for the leftovers Azure is still deleting (label and address), as
/// [`wait_for_deletes`] does.
pub(crate) async fn wait_for_leftovers<F: FnMut(String) + Send>(api: &dyn Api, lab_id: &str, pending: Vec<(String, String)>, again: &str, lost: bool, notify: &mut F) -> Settled {
    let items: Vec<(&str, &str)> = pending.iter().map(|(label, url)| (label.as_str(), url.as_str())).collect();
    let mut settled = Settled::default();
    // Nothing is recorded as each one goes, so the wait itself cannot fail.
    let ended = wait_for_deletes(api, lab_id, &items, lost, notify, |_| Ok(())).await.unwrap_or_default();
    for ((label, _), ended) in pending.into_iter().zip(ended) {
        match ended {
            Ended::Gone => settled.gone.push(label),
            Ended::Stopped => settled.stopped.push((label, format!("{} {}", "Azure stopped deleting it, so it still exists and still costs what it cost before.", named(Cleanup::Dehydrate.after_stopped(), again)))),
            Ended::Unread(why) => settled.unread.push((label, leftover_unread(why.as_deref(), again))),
            Ended::Deleting => settled.deleting.push((label, leftover_still_deleting(again))),
        }
    }
    settled
}
