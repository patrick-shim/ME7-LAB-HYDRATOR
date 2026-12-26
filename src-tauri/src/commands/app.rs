//! The app itself: the operation running now, diagnostics, updates and the
//! computer check.

use crate::{computer, diagnostics, lablock, updater};
use crate::state::{ensure_idle, running_operation, AppState, Operation};
use tauri::State;

/// Writes a diagnostics zip (this computer's logs, and a lab's step states,
/// activity log and settings when one is given; no tokens) and returns
/// where it went. An empty lab ID saves this computer's logs only.
#[tauri::command]
pub(crate) fn save_diagnostics(lab_id: String, state: State<'_, AppState>) -> Result<String, String> {
    diagnostics::save(&state.journal, &state.profiles, &lab_id, None).map(|p| p.display().to_string())
}

/// The lab operation running now, if any; pages call this when they open.
#[tauri::command]
pub(crate) fn current_operation(state: State<'_, AppState>) -> Option<Operation> {
    running_operation(&state).or_else(operation_elsewhere)
}

/// A run another process holds (another app window, the command line), so
/// the window shows it as running rather than interrupted. Reads lock files
/// only: cheap enough for the window's 5-second poll.
fn operation_elsewhere() -> Option<Operation> {
    lablock::held_elsewhere().into_iter().next().map(|(lab_id, held)| Operation {
        lab_id,
        kind: held.kind,
        label: format!("{} in another app window or on the command line", held.label),
        started_at: chrono::DateTime::parse_from_rfc3339(&held.started_at).map(|t| t.with_timezone(&chrono::Utc)).unwrap_or_else(|_| chrono::Utc::now()),
        place: "elsewhere",
    })
}

/// The version, whether updates install by themselves, and "Updated to ..."
/// right after an update.
#[tauri::command]
pub(crate) fn update_status() -> updater::Status {
    updater::status()
}

/// What the app's maintainer says about a change at Microsoft, if anything.
#[tauri::command]
pub(crate) fn notices() -> Vec<crate::notices::Notice> {
    crate::notices::current()
}

/// "Check for updates": installs at once when a newer version is out and no
/// lab operation runs (the app then restarts).
#[tauri::command]
pub(crate) async fn check_for_updates(app: tauri::AppHandle) -> Result<updater::Status, String> {
    use tauri::Emitter;
    crate::notices::look().await;
    let _ = app.emit("notices", crate::notices::current());
    updater::check_now(&app).await
}

/// The computer check (PowerShell 7, modules, network). `repair` installs
/// what is missing; `only` redoes one row. Rows arrive as "computer-item"
/// events and log lines as "computer-log" while it works.
#[tauri::command]
pub(crate) async fn computer_check(app: tauri::AppHandle, state: tauri::State<'_, AppState>, repair: bool, only: Option<String>) -> Result<computer::Report, String> {
    use tauri::Emitter;
    if repair {
        // Installing modules under a running step could break that step.
        ensure_idle(&state)?;
    }
    let client = state.client.clone();
    let mut emit = |event: computer::Event| match event {
        computer::Event::Item(item) => {
            crate::activitylog::write("computer", "item", "", &format!("{}: {:?} {}", item.label, item.state, item.detail));
            let _ = app.emit("computer-item", item);
        }
        computer::Event::Line(line) => {
            crate::activitylog::write("computer", "line", "", &line);
            let _ = app.emit("computer-log", line);
        }
    };
    computer::check(&client, repair, only.as_deref(), &mut emit).await
}

/// The last computer check since the app started, if any.
#[tauri::command]
pub(crate) fn computer_status() -> Option<computer::Report> {
    computer::last()
}

#[tauri::command]
pub(crate) fn set_auto_update(on: bool) -> Result<updater::Status, String> {
    updater::set_auto(on)?;
    Ok(updater::status())
}
