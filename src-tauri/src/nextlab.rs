//! A Hydrate after a Dehydrate that removed the whole lab builds a new lab:
//! the saved lab gets a new id, the date and local time the build starts
//! (`261221-1930`), so every name it builds says which lab it is and when
//! it was made. Tenant, app registration, subscription, Lab options and the
//! sign-in stay; what the last lab left in the tenant on purpose (a tenant
//! setting you chose to keep, Juice Shop's home) goes on the new lab's
//! record, so its Dehydrate still offers it.

use crate::engine::{self, journal::Journal};
use crate::state::AppState;

/// The output of the old lab that holds the id its next build gets.
const NEXT_ID: &str = "nextLabId";

/// The lab's id changed for a new build.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Renamed {
    pub from: String,
    pub to: String,
    /// A whole sentence, so the window can show it in any language.
    pub message: String,
}

/// Whether the next Hydrate starts a new lab: the lab was built and every
/// change of its own is undone (its resource groups, group, personas and
/// device records are gone), and no step is under way. A lab never built,
/// a run that stopped halfway, or one after Save cost or Remove Active
/// Directory keeps its id.
pub(crate) fn starts_over(journal: &Journal, lab_id: &str) -> Result<bool, String> {
    if journal.open_entries(lab_id)?.iter().any(|e| !engine::is_tenant_wide(e)) {
        return Ok(false);
    }
    if journal.steps(lab_id)?.iter().any(|s| s.state != engine::journal::StepState::Pending) {
        return Ok(false);
    }
    journal.undid_own(lab_id)
}

/// Whether a saved lab was never built and has an id of an earlier form: a
/// version before 1.0.62 saved it. Nothing carries that id yet, so its first
/// Hydrate takes one of today, and its names with it.
pub(crate) fn never_built_with_earlier_id(journal: &Journal, lab_id: &str) -> Result<bool, String> {
    Ok(!engine::is_me7(lab_id) && !journal.knows(lab_id)?)
}

/// Whether a lab this computer removed whole gets a new id, given what the
/// tenant shows now. A tenant with no lab does. A tenant that has a lab
/// does not: this same lab was built again from another computer, so the
/// Hydrate continues it, or it is another lab, and the run says so under
/// the id the user knows.
fn new_id_for(tenant: &Option<crate::tenantlab::TenantLab>) -> bool {
    tenant.is_none()
}

/// The id the next build gets, kept with the old lab until the saved lab has
/// it: a move that a crash or a full disk cut short goes on with the same id,
/// so no change is left under an id that no lab has.
fn next_id(journal: &Journal, lab_id: &str, fresh: impl FnOnce() -> Result<String, String>) -> Result<String, String> {
    if let Some(chosen) = journal.output(lab_id, NEXT_ID)? {
        // One a version before 1.0.62 chose, with nothing under it yet, would
        // give the new lab the names of that time.
        if engine::is_me7(&chosen) || journal.knows(&chosen)? {
            return Ok(chosen);
        }
    }
    let id = fresh()?;
    journal.set_output(lab_id, NEXT_ID, &id)?;
    Ok(id)
}

/// The lab the next Hydrate builds, for its plan: when that Hydrate gives it
/// a new id, the plan names what will be made under an id of now, not what
/// Dehydrate removed. Nothing is saved: the Hydrate takes its own id, for
/// the time it starts.
pub(crate) async fn planned(state: &AppState, lab: engine::LabContext) -> Result<(engine::LabContext, Option<Journal>), String> {
    let old = lab.lab_id.clone();
    if !starts_over(&state.journal, &old)? && !never_built_with_earlier_id(&state.journal, &old)? {
        return Ok((lab, None));
    }
    match crate::tenantlab::owner(&crate::engine_api(state, &old, false), &lab.default_domain).await {
        Ok(tenant) if new_id_for(&tenant) => {}
        _ => return Ok((lab, None)),
    }
    let lab_id = state.profiles.id_now()?;
    let journal = record_to_come(&state.journal, &old, &lab_id)?;
    Ok((engine::LabContext { lab_id, ..lab }, Some(journal)))
}

/// The record the new lab starts with: what the last one left in the tenant
/// on purpose.
fn record_to_come(journal: &Journal, from: &str, to: &str) -> Result<Journal, String> {
    let next = Journal::in_memory()?;
    for entry in journal.open_entries(from)? {
        next.record(to, &entry.step_id, &entry.change)?;
    }
    Ok(next)
}

/// Gives the lab a new id when `starts_over` says so, before a Hydrate.
pub(crate) async fn before_hydrate(state: &AppState, lab_id: &str) -> Result<Option<Renamed>, String> {
    let gets_new_id = || Ok::<_, String>(starts_over(&state.journal, lab_id)? || never_built_with_earlier_id(&state.journal, lab_id)?);
    if !gets_new_id()? {
        return Ok(None);
    }
    let _lock = crate::lablock::acquire(lab_id, crate::lablock::Work::Other, &format!("Starting a new lab after lab {lab_id}"))?;
    // Read again under the lock: another run may have started meanwhile.
    if !gets_new_id()? {
        return Ok(None);
    }
    // Without a sign-in the tenant shows nothing, which is not "no lab".
    crate::signed_in(state, lab_id).await?;
    let domain = state.profiles.get(lab_id)?.default_domain;
    let tenant = match crate::tenantlab::owner(&crate::engine_api(state, lab_id, false), &domain).await {
        Ok(tenant) => tenant,
        // Refused before the lab gets a new name, unless the account may not read it.
        Err(e) => {
            crate::tenantlab::unread(lab_id, &e)?;
            None
        }
    };
    if !new_id_for(&tenant) {
        if let Some(owner) = &tenant {
            if owner.lab_id.eq_ignore_ascii_case(lab_id) {
                let machine = if owner.last_machine.is_empty() { "another computer".to_owned() } else { format!("the computer {}", owner.last_machine) };
                crate::activitylog::write(lab_id, "note", "", &format!("Lab {lab_id} was removed by Dehydrate on this computer and built again on {machine}, so this Hydrate continues it under the same id."));
            }
        }
        return Ok(None);
    }
    let to = next_id(&state.journal, lab_id, || state.profiles.fresh_id())?;
    for entry in state.journal.open_entries(lab_id)? {
        state.journal.transfer(entry.id, &to)?;
    }
    state.journal.move_grants_to_check(lab_id, &to)?;
    state.profiles.rename(lab_id, &to)?;
    // Used: the old lab, should another computer build it again, gets another one.
    let _ = state.journal.delete_output(lab_id, NEXT_ID);
    if let Some(session) = state.session.lock().await.as_mut().filter(|s| s.lab_id == lab_id) {
        session.lab_id = to.clone();
    }
    crate::cli::move_refresh(lab_id, &to);
    let message = if state.journal.undid_own(lab_id)? {
        format!("Lab {lab_id} was removed by Dehydrate, so this Hydrate builds a new lab, named for the date and time it starts: {to}. Its resources are named after it (resource group rg-me7lab-{to}, group LAB-ME7-{to}); your tenant, sign-in, subscription and Lab options stay.")
    } else {
        format!("Nothing was built for lab {lab_id} yet, so this Hydrate gives it a new id, for the date and time it starts: {to}. Its resources are named after it (resource group rg-me7lab-{to}, group LAB-ME7-{to}); your tenant, sign-in, subscription and Lab options stay.")
    };
    crate::activitylog::write(lab_id, "note", "", &message);
    crate::activitylog::write(&to, "note", "", &message);
    Ok(Some(Renamed { from: lab_id.to_owned(), to, message }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::journal::{Change, StepState};

    fn setting() -> Change {
        Change::Patched {
            label: "Intune automatic enrollment scope".into(),
            url: "https://graph.microsoft.com/x".into(),
            restore_method: "PATCH".into(),
            prior: serde_json::json!({}),
            applied: serde_json::json!({}),
            compare_keys: vec![],
        }
    }

    fn created(label: &str) -> Change {
        Change::Created { label: label.into(), delete_url: format!("https://management.azure.com/{label}"), purge_url: None }
    }

    #[test]
    fn only_a_lab_dehydrate_removed_whole_starts_over() {
        let journal = Journal::in_memory().unwrap();
        // Never built: keeps its id.
        assert!(!starts_over(&journal, "ccb502").unwrap());
        // Built: keeps its id.
        let group = journal.record("ccb502", "lab-group", &created("group")).unwrap();
        let rg = journal.record("ccb502", "resource-group", &created("rg")).unwrap();
        let scope = journal
            .record("ccb502", "mdm-scope", &setting())
            .unwrap();
        journal.set_step("ccb502", "lab-group", StepState::Done, "Created.").unwrap();
        assert!(!starts_over(&journal, "ccb502").unwrap());
        // Save cost or Remove Active Directory: something of its own is left.
        journal.mark_undone(rg).unwrap();
        journal.set_step("ccb502", "lab-group", StepState::Pending, "Undone.").unwrap();
        assert!(!starts_over(&journal, "ccb502").unwrap());
        // Dehydrate removed it all; a tenant setting kept on purpose does not count.
        journal.mark_undone(group).unwrap();
        assert!(starts_over(&journal, "ccb502").unwrap());
        // A step under way or done since: not now.
        journal.set_step("ccb502", "licenses", StepState::Done, "Checked.").unwrap();
        assert!(!starts_over(&journal, "ccb502").unwrap());
        journal.reset_lab("ccb502").unwrap();
        assert!(starts_over(&journal, "ccb502").unwrap());
        // Only tenant settings were ever undone: the lab was never built.
        journal.mark_undone(scope).unwrap();
        let other = Journal::in_memory().unwrap();
        let only_setting = other
            .record("abc123", "mdm-scope", &setting())
            .unwrap();
        other.mark_undone(only_setting).unwrap();
        assert!(!starts_over(&other, "abc123").unwrap());
    }

    /// Every new lab has the names of today: one Dehydrate removed, and one
    /// an earlier version saved and never built.
    #[test]
    fn no_new_lab_gets_an_id_of_an_earlier_form() {
        let journal = Journal::in_memory().unwrap();
        for saved in ["ccb502", "20261225-1611"] {
            assert!(never_built_with_earlier_id(&journal, saved).unwrap());
            journal.record(saved, "lab-group", &created("group")).unwrap();
            assert!(!never_built_with_earlier_id(&journal, saved).unwrap(), "a lab with a record keeps its id");
        }
        assert!(!never_built_with_earlier_id(&journal, "261226-0930").unwrap());
        // Chosen by the version before, and nothing under it yet.
        journal.set_output("20261225-1611", NEXT_ID, "20261226-0930").unwrap();
        assert_eq!(next_id(&journal, "20261225-1611", || Ok("261226-0931".into())).unwrap(), "261226-0931");
        assert_eq!(next_id(&journal, "20261225-1611", || panic!("an id was chosen already")).unwrap(), "261226-0931");
        // Something is under it already: the move goes on with it.
        journal.set_output("ccb502", NEXT_ID, "20261226-0900").unwrap();
        journal.record("20261226-0900", "mdm-scope", &setting()).unwrap();
        assert_eq!(next_id(&journal, "ccb502", || panic!("something is under that id")).unwrap(), "20261226-0900");
    }

    #[test]
    fn the_plan_of_a_new_lab_knows_only_what_was_kept_for_it() {
        let journal = Journal::in_memory().unwrap();
        let group = journal.record("ccb502", "lab-group", &created("group")).unwrap();
        journal.record("ccb502", "mdm-scope", &setting()).unwrap();
        journal.mark_undone(group).unwrap();
        let next = record_to_come(&journal, "ccb502", "261226-0930").unwrap();
        let steps: Vec<String> = next.open_entries("261226-0930").unwrap().into_iter().map(|e| e.step_id).collect();
        assert_eq!(steps, ["mdm-scope"]);
        assert!(!journal.knows("261226-0930").unwrap(), "nothing is saved under that id");
    }

    #[test]
    fn a_move_that_was_cut_short_goes_on_with_the_same_id() {
        let journal = Journal::in_memory().unwrap();
        assert_eq!(next_id(&journal, "ccb502", || Ok("261221-1930".into())).unwrap(), "261221-1930");
        assert_eq!(next_id(&journal, "ccb502", || panic!("an id was chosen already")).unwrap(), "261221-1930");
    }

    #[test]
    fn a_removed_lab_gets_a_new_id_only_when_the_tenant_has_no_lab() {
        use crate::tenantlab::TenantLab;
        let lab = |id: &str| TenantLab {
            lab_id: id.into(),
            group_id: "g1".into(),
            created: String::new(),
            options: None,
            last_machine: "DESKTOP-B".into(),
            subscription_id: String::new(),
            subscription_name: String::new(),
            record_unread: None,
        };
        assert!(new_id_for(&None));
        // Built again from another computer: the Hydrate continues it.
        assert!(!new_id_for(&Some(lab("20261221-0930"))));
    }

    #[test]
    fn grants_still_to_check_move_with_the_lab() {
        use crate::engine::journal::GRANTS_TO_CHECK;
        let journal = Journal::in_memory().unwrap();
        journal.move_grants_to_check("old", "new").unwrap();
        assert_eq!(journal.output("new", GRANTS_TO_CHECK).unwrap(), None, "nothing to move");
        journal.set_output("old", GRANTS_TO_CHECK, "o:role-sec:me1 a:ara1").unwrap();
        journal.set_output("new", GRANTS_TO_CHECK, "a:ara1 a:ara2").unwrap();
        journal.move_grants_to_check("old", "new").unwrap();
        assert_eq!(journal.output("new", GRANTS_TO_CHECK).unwrap().as_deref(), Some("a:ara1 a:ara2 o:role-sec:me1"));
        assert_eq!(journal.output("old", GRANTS_TO_CHECK).unwrap(), None);
    }
}
