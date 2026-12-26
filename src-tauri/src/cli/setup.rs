//! The commands that add a lab, sign it in and set up its tenant.

use super::args::Args;
use super::output::print;
use super::sign_in::{auth_config, connect, first_error, forget_refresh, load_refresh, resume, save_rotated};
use crate::auth::{self, Resource};
use crate::engine;
use crate::lablock::{self, LabWork, Work};
use crate::{bootstrap, readiness, AppState};
use serde_json::json;
use tokio_util::sync::CancellationToken;

/// The window's language; the command line itself stays in English.
pub(super) fn language(args: &Args) -> Result<(), String> {
    if let Some(lang) = args.value("set") {
        crate::save_ui_language(lang)?;
    }
    let saved = crate::saved_ui_language();
    print(&serde_json::json!({ "language": saved.as_deref().unwrap_or("system"), "choices": crate::UI_LANGUAGES }));
    if args.value("set").is_some() {
        eprintln!("The window shows this language the next time it opens.");
    }
    Ok(())
}

/// The uninstaller runs this when you choose to delete the app's data:
/// no remembered sign-in stays in Credential Manager or the Keychain.
pub(super) fn forget_sign_ins(state: &AppState) -> Result<(), String> {
    let labs = state.profiles.load()?;
    // Every lab's, also after one the credential store would not remove.
    first_error(labs.iter().map(|lab| forget_refresh(&lab.lab_id)))?;
    println!("FORGOTTEN the remembered sign-in of {} lab(s) on this computer.", labs.len());
    Ok(())
}

/// `cli setup`.
pub(super) async fn setup(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    let mut profile = state.profiles.get(&id)?;
    if let Some(client_id) = args.value("id") {
        // An existing app registration: check the ids and store it. No browser, no admin consent.
        let checked = auth::AuthConfig { tenant: profile.tenant.clone(), client_id: client_id.to_owned() }.validate()?;
        let changed = !profile.client_id.eq_ignore_ascii_case(&checked.client_id);
        profile.client_id = checked.client_id;
        print(&serde_json::to_value(state.profiles.upsert(profile)?).unwrap_or_default());
        new_registration_note(&id, changed)?;
        return Ok(());
    }
    let scopes: Vec<&str> = auth::GRAPH_SCOPES.iter().chain(auth::GRAPH_WRITE_SCOPES.iter()).copied().collect();
    let result = bootstrap::run(&profile.tenant, &scopes, None, Some(&profile.client_id), &[], &CancellationToken::new(), |step| eprintln!("SETUP: {}", super::output::for_command_line(&step, None))).await?;
    // With permissions it may have lacked: the next Hydrate tries again what it could not delete.
    let _ = state.journal.delete_output(&id, engine::published::TIDY_KEY);
    // The sign-in service may not know a new registration for a minute or
    // two, whether this run made it or found one made a moment ago.
    if result.fresh {
        auth::note_registration_made(&result.app_id);
    }
    let changed = !profile.client_id.eq_ignore_ascii_case(&result.app_id);
    profile.client_id = result.app_id;
    if !result.tenant_id.is_empty() {
        profile.tenant_id = result.tenant_id;
    }
    if !result.tenant_name.is_empty() {
        profile.tenant_name = result.tenant_name;
    }
    print(&serde_json::to_value(state.profiles.upsert(profile)?).unwrap_or_default());
    new_registration_note(&id, changed)?;
    Ok(())
}

/// `cli browser-profile`.
pub(super) fn browser_profile(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    if let Some(wanted) = args.value("browser-profile") {
        set_browser_profile(state, &id, wanted)?;
    }
    state.profiles.get(&id)?;
    print(&serde_json::json!({ "profiles": crate::browser::edge_profiles(), "using": crate::browser::current(), "edgeInstalled": crate::browser::edge_installed(), "choices": ["default", "inprivate", "<profile name, folder or account>"] }));
    Ok(())
}

/// `cli sign-in`.
pub(super) async fn sign_in(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    if let Some(wanted) = args.value("browser-profile") {
        set_browser_profile(state, &id, wanted)?;
    }
    state.profiles.get(&id)?;
    match crate::browser::current() {
        Some(choice) if choice == crate::browser::INPRIVATE => eprintln!("Using an Edge InPrivate window."),
        Some(dir) => eprintln!("Using Edge profile {dir}."),
        None => {}
    }
    // Before the browser opens: with a registration that is gone,
    // Microsoft shows its own error page and the command would wait.
    let config = auth_config(state, &id)?;
    if let Some(message) = crate::registration_refusal(&config, auth::app_registration_state(&config).await) {
        return Err(super::output::for_command_line(&message, Some(&id)));
    }
    eprintln!("Opening the browser for sign-in (5 minute limit)...");
    let auth = auth::sign_in(config, CancellationToken::new(), crate::browser::open_sign_in)
    .await?;
    // A sign-in kept earlier is replaced by this one: left as it was,
    // an expired one would fail every later command again.
    let kept = !args.flag("remember") && matches!(super::sign_in::load_refresh(&id), Ok(Some(_)));
    let remember = args.flag("remember") || kept;
    let mut summary = connect(state, &id, auth, remember).await?;
    // Azure (or write access) may ask for a verification the first
    // sign-in did not: do it now, while you are at the browser, not as
    // a failed step later.
    let ask = crate::Ask {
        browser: true,
        run: false,
        strict: false,
        again: "Run cli sign-in again to finish it.",
        cancel: "press Ctrl+C to stop waiting.",
    };
    for resource in [Resource::GraphWrite, Resource::Azure, Resource::Foundry, Resource::Exchange] {
        if let Err(error) = crate::ensure_access(state, &id, resource, &|message: &str| eprintln!("{message}"), &ask).await {
            println!("NOTE {error}");
        }
    }
    // One tenant, one lab: this computer may continue the lab another one
    // made, under that lab's id. First, so that the lines below name the
    // id the lab has from now on: a command with the old one would fail.
    let notice = crate::continue_tenant_lab(state, &id).await?;
    let now = notice.as_ref().filter(|notice| notice.continued).map_or_else(|| id.clone(), |notice| notice.tenant_lab.clone());
    // After the lab was continued: the kept sign-in has moved to that id,
    // and the line this prints when the store refuses names a command.
    if remember {
        save_rotated(state, &now).await?;
    }
    if let Some(notice) = &notice {
        println!("{} {}", if notice.continued { "CONTINUED" } else { "NOTE" }, notice.message);
        if notice.continued {
            println!("LAB {now} (use --lab {now} from now on)");
        }
        summary["labId"] = json!(now);
        summary["notice"] = serde_json::to_value(notice).unwrap_or_default();
    }
    if let Some(note) = kept_sign_in_note(&now, kept, remember) {
        println!("NOTE {note}");
    }
    // As in the window: say so when the account is not an active Global Administrator.
    let warning = {
        let mut guard = state.session.lock().await;
        match guard.as_mut() {
            Some(session) => match session.auth.access_token(Resource::Graph).await {
                Ok(token) => readiness::admin_role_warning(&state.client, &token, &session.info).await,
                Err(_) => None,
            },
            None => None,
        }
    };
    if let Some(warning) = warning {
        // The window's buttons are not here: name the command.
        let warning = super::output::for_command_line(&warning, Some(&now));
        println!("NOTE {warning}");
        summary["roleWarning"] = json!(warning);
    }
    print(&summary);
    Ok(())
}

/// `cli subscription`.
pub(super) async fn subscription(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    let wanted = args.require("id")?;
    let sub = subscriptions(state)
        .await?
        .into_iter()
        .find(|s| s.id.eq_ignore_ascii_case(wanted) && s.state.eq_ignore_ascii_case("Enabled"))
        .ok_or("That subscription is not an enabled subscription in the signed-in tenant.")?;
    let mut profile = state.profiles.get(&id)?;
    // Same guard as the window: a lab's resources live in one subscription.
    if let Some(why) = engine::subscription_switch_blocker(&state.journal, &id, &profile.subscription_id, &sub.id)? {
        return Err(why);
    }
    profile.subscription_id = sub.id;
    profile.subscription_name = sub.display_name;
    print(&serde_json::to_value(state.profiles.upsert(profile)?).unwrap_or_default());
    Ok(())
}

/// `cli forget-lab`.
pub(super) async fn forget_lab(state: &AppState, id: String) -> Result<(), String> {
    let _lock = lablock::acquire(&id, Work::Other, &format!("Forgetting lab {id} on this computer"))?;
    let message = crate::forget_here(state, &id).await?;
    println!("FORGOTTEN {id}");
    println!("NOTE {message}");
    Ok(())
}

/// `cli remove-setup`.
pub(super) async fn check_remove_setup(state: &AppState, id: String) -> Result<(), String> {
    if let Some(why) = engine::setup_removal_blocker(&state.journal, &id)? {
        println!("NOT YET: {why}");
        return Ok(());
    }
    // What still bills is read from Azure, with the remembered sign-in.
    if load_refresh(&id)?.is_none() {
        println!("READY: nothing of lab {id} is left on this computer's record apart from tenant-wide changes you kept. remove-setup also checks that nothing of the lab still bills.");
        return Ok(());
    }
    resume(state, &id).await?;
    let billing = crate::refuse_if_billing(state, &id).await;
    save_rotated(state, &id).await?;
    match billing {
        Err(why) => println!("NOT YET: {why}"),
        Ok(()) => println!("READY: nothing of lab {id} is left on this computer's record apart from tenant-wide changes you kept, and nothing of it still bills. Run remove-setup --lab {id} --yes to remove the tenant setup."),
    }
    Ok(())
}

/// `cli remove-setup`.
pub(super) async fn remove_setup(state: &AppState, args: &Args, id: String) -> Result<(), String> {
    if !args.flag("yes") {
        return Err(REMOVE_SETUP_NEEDS_YES.into());
    }
    let _work = LabWork::start(&id, Work::Sweep, &format!("Removing the tenant setup of lab {id}"))?;
    if let Some(why) = engine::setup_removal_blocker(&state.journal, &id)? {
        return Err(why);
    }
    resume(state, &id).await?;
    crate::refuse_if_not_clean(&state.journal, &id)?;
    crate::refuse_if_billing(state, &id).await?;
    let profile = state.profiles.get(&id)?;
    let mut kept = String::new();
    if !profile.client_id.is_empty() {
        let keep = state.profiles.client_ids_of_other_labs(&id)?;
        kept = bootstrap::run(&profile.tenant, &[], Some(&profile.client_id), None, &keep, &CancellationToken::new(), |step| {
            crate::activitylog::note(&id, "", &format!("Removing the tenant setup: {step}"));
            eprintln!("SETUP: {step}");
        })
        .await
        .map_err(|e| bootstrap::removal_message(&e, Some(&id)))
        .inspect_err(|why| crate::activitylog::note(&id, "", &format!("Removing the tenant setup failed: {why}")))?
        .kept;
    }
    // As in the window: the lab leaves this PC with its setup. Its app is
    // deleted, so a sign-in the credential store would not remove opens nothing.
    let _ = forget_refresh(&id);
    crate::drop_after_setup_removal(state, &id)?;
    if kept.is_empty() {
        println!("Tenant setup removed.");
        println!("{REMOVED_SETUP_NOTE}");
    } else {
        println!("KEPT {kept}");
    }
    println!("FORGOTTEN {id}");
    Ok(())
}

pub(super) async fn subscriptions(state: &AppState) -> Result<Vec<crate::models::Subscription>, String> {
    let (lab_id, tenant) = state.session.lock().await.as_ref().map(|s| (s.lab_id.clone(), s.info.tenant_id.clone())).ok_or("Not signed in.")?;
    let token = crate::state::session_token(&state.session, &lab_id, Resource::Azure).await.map_err(|why| why.user_message(Resource::Azure))?;
    let all = readiness::list_subscriptions(&state.client, &token).await?;
    Ok(all.into_iter().filter(|s| s.tenant_id.eq_ignore_ascii_case(&tenant)).collect())
}

/// What `sign-in` says about keeping the sign-in on this computer. `lab`
/// is the id the lab has once the sign-in is done: another one when this
/// computer went on with the tenant's lab, and the only one the command
/// named here works with.
pub(super) fn kept_sign_in_note(lab: &str, kept: bool, remember: bool) -> Option<String> {
    if kept {
        Some(format!("The sign-in kept on this computer for lab {lab} was replaced with this one (cli forget-sign-in removes it)."))
    } else if !remember {
        Some(format!("This sign-in was not kept: it ends with this command. For other commands with the app closed, run cli sign-in --lab {lab} --remember (the app window keeps its own sign-in)."))
    } else {
        None
    }
}

/// After `setup` stored another app registration: a sign-in kept for the
/// command line was made with the old one and cannot be resumed with the
/// new one, so it is forgotten and the way on is said (the window does the
/// same after its own setup).
fn new_registration_note(lab_id: &str, changed: bool) -> Result<(), String> {
    if !changed {
        return Ok(());
    }
    let kept = load_refresh(lab_id).ok().flatten().is_some();
    forget_refresh(lab_id)?;
    if kept {
        println!("NOTE Lab {lab_id} now uses another app registration, so the sign-in kept on this computer no longer fits and was removed. Run cli sign-in --lab {lab_id} --remember before other commands.");
    } else {
        println!("NOTE Lab {lab_id} now uses this app registration. Run cli sign-in --lab {lab_id} --remember before other commands.");
    }
    Ok(())
}

/// Said after remove-setup deleted the app registration, here and through the window.
pub(crate) const REMOVED_SETUP_NOTE: &str = "NOTE Other computers that used this tenant setup can no longer sign in to this tenant. To use it from one of them again, run cli setup --lab <id> there once.";

/// Said when remove-setup comes without --yes, here and through the window.
pub(crate) const REMOVE_SETUP_NEEDS_YES: &str = "remove-setup deletes the lab's app registration in the tenant and forgets the lab on this computer. Other computers that use the same tenant setup can no longer sign in to the lab until you run setup on each of them again. To see first whether it can be removed, add --check-only. To remove it, pass --yes.";

/// Save the lab's Edge profile, given by Edge's display name, folder,
/// "default" (system browser) or "inprivate" (an Edge InPrivate window).
pub(super) fn set_browser_profile(state: &AppState, lab_id: &str, wanted: &str) -> Result<(), String> {
    let directory = if wanted.eq_ignore_ascii_case(crate::browser::DEFAULT_BROWSER) {
        crate::browser::DEFAULT_BROWSER.to_owned()
    } else if wanted.eq_ignore_ascii_case(crate::browser::INPRIVATE) {
        if !crate::browser::edge_installed() {
            return Err("InPrivate needs Microsoft Edge, which is not installed here.".into());
        }
        crate::browser::INPRIVATE.to_owned()
    } else {
        crate::browser::edge_profiles()
            .into_iter()
            .find(|p| p.directory == wanted || p.name == wanted || p.user_name.eq_ignore_ascii_case(wanted))
            .map(|p| p.directory)
            .ok_or_else(|| format!("No Edge profile named {wanted}. Run: cli browser-profile --lab <id> to list them."))?
    };
    let mut profile = state.profiles.get(lab_id)?;
    profile.browser_profile = Some(directory);
    state.profiles.upsert(profile)?;
    Ok(())
}

/// Puts a damaged lab journal back from its newest good copy: what the
/// window offers when it opens. A journal that works is left alone.
pub(super) fn restore_record(args: &super::args::Args) -> Result<(), String> {
    use crate::record_copies as copies;
    let path = copies::journal();
    if !copies::damaged(&path) {
        println!("OK {} is not damaged; nothing to restore.", path.display());
        return Ok(());
    }
    let Some((copy, made)) = copies::newest_good(&path) else { return Err(copies::advice(&path)) };
    println!("COPY {} {}", made.format("%Y-%m-%d %H:%M"), copy.display());
    if !args.flag("yes") {
        return Err("The lab journal is damaged. Add --yes to restore this copy; changes made after it are not in it.".into());
    }
    let aside = copies::restore(&path, &copy)?;
    println!("RESTORED {}", path.display());
    println!("NOTE The damaged file is kept as {}.", aside.display());
    Ok(())
}
