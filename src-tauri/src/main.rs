#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// The installed app is a window program, so Windows gives it no console.
/// For `cli`, use the console of the terminal it was started from, so its
/// output shows there (pipes and redirects keep working as they are).
#[cfg(windows)]
fn use_parent_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(process_id: u32) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    // SAFETY: plain Win32 call; failure (no parent console) is harmless.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn main() {
    let mut args = std::env::args();
    if args.nth(1).as_deref() == Some("cli") {
        #[cfg(windows)]
        use_parent_console();
        std::process::exit(e7_lab_hydrator_lib::cli::main(args.collect()));
    }
    e7_lab_hydrator_lib::run();
}
