//! Headless mode for end-to-end testing: `me7-lab-hydrator cli <command> ...`.
//!
//! `sign-in --remember`, and the window's sign-in, keep the refresh token in the system keychain (Windows Credential Manager, macOS Keychain)
//! (target "ME7LabHydrator", user "refresh:<lab>") so later commands run without
//! a browser. `forget-sign-in` deletes it. Tokens are never printed.

// Output nobody reads any more (a pipe to `head` or `Select-Object -First`
// that closed early) is dropped: std's println! would panic there and end
// the command in the middle of its work. These shadow std's macros in every
// module of the command line.
macro_rules! println {
    () => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout());
    }};
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($arg)*);
    }};
}

macro_rules! eprintln {
    () => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr());
    }};
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}

mod args;
mod cleanup;
mod help;
mod options;
mod output;
mod pages;
mod run;
mod runs;
mod setup;
mod sign_in;
mod through_app;
mod until_ready;
mod updates;

// What the app and the engine's tests use of the command line.
pub(crate) use sign_in::{forget_refresh, keep_rotated, load_refresh, move_refresh, save_ticket, store_refresh_token_at};
pub(crate) use setup::REMOVE_SETUP_NEEDS_YES;
#[cfg(test)]
pub(crate) use output::headlines;
#[cfg(test)]
pub(crate) use until_ready::is_refusal;

use args::{check_usage, parse_args};
use help::usage;
use run::run;

/// The command line in the program's arguments: what follows `cli`, or a
/// command written without it. None opens the window. A forgotten `cli` must
/// not: a script would open one window after the other.
pub fn command_in(mut args: Vec<String>) -> Option<Vec<String>> {
    let first = args.first()?.as_str();
    if first == "cli" {
        args.remove(0);
        return Some(args);
    }
    (run::COMMANDS.contains(&first) || matches!(first, "help" | "--help" | "-h" | "/?" | "version" | "--version" | "-V")).then_some(args)
}

/// Entry point for `me7-lab-hydrator cli ...`. Returns the process exit code.
pub fn main(args: Vec<String>) -> i32 {
    if args.first().is_some_and(|a| matches!(a.as_str(), "help" | "--help" | "-h" | "/?")) {
        usage(true);
        return 0;
    }
    if args.first().is_some_and(|a| matches!(a.as_str(), "version" | "--version" | "-V")) {
        println!("Microsoft ME7 Lab Hydrator {}", env!("CARGO_PKG_VERSION"));
        return 0;
    }
    let parsed = match parse_args(&args).and_then(|parsed| check_usage(&parsed).map(|()| parsed)) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("ERROR: {error}");
            usage(false);
            return 2;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(_) => {
            eprintln!("ERROR: could not start the async runtime.");
            return 1;
        }
    };
    crate::install_panic_log();
    match runtime.block_on(run(parsed)) {
        Ok(()) => 0,
        Err(error) => {
            let error = if error == MISSING_LAB { missing_lab(&crate::profiles::ProfileStore::new(&crate::profiles::data_dir())) } else { error };
            // Found in the middle of a command: the way on names commands here too.
            let error = if crate::auth::is_app_missing(&error) { output::for_command_line(&error, None) } else { error };
            eprintln!("ERROR: {error}");
            exit_code(&error)
        }
    }
}

/// What a command that needs a lab says without --lab, here or in the window.
pub(crate) const MISSING_LAB: &str = "Missing --lab.";

/// Missing --lab, with the labs on this computer to choose from.
pub(super) fn missing_lab(profiles: &crate::profiles::ProfileStore) -> String {
    let labs: Vec<String> = profiles.load().unwrap_or_default().iter().map(|p| format!("{} ({})", p.lab_id, p.tenant)).collect();
    if labs.is_empty() {
        format!("{MISSING_LAB} There is no lab on this computer yet: add one with add-lab --tenant <tenant>.")
    } else {
        format!("{MISSING_LAB} Labs on this computer: {}. Add --lab <id>.", labs.join(", "))
    }
}

/// 0 done or ready, 1 failed, 2 usage, 3 waiting for you (a portal step, a
/// check not visible yet, built steps waiting on an earlier one, a pre-flight
/// stop).
pub(super) fn exit_code(error: &str) -> i32 {
    if error.starts_with("Unknown command ") || error.starts_with("Missing --") || error.starts_with("Unknown step ") || error.starts_with("Unknown item ") {
        2
    } else if error.starts_with("Waiting for you on:")
        || error.starts_with("Not confirmed yet:")
        || error.contains("are not built yet (waiting on an earlier step")
        // The pre-flight found what only you can fix: your turn, not a failure.
        || crate::engine::preflight::waits_for_you(error)
    {
        3
    } else {
        1
    }
}

#[cfg(test)]
mod tests;
