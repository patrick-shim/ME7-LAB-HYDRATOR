#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// The installed app is a window program, so Windows gives it no console.
/// For `cli`, use the console of the terminal it was started from, so its
/// output shows there (pipes and redirects keep working as they are).
#[cfg(windows)]
fn use_parent_console() {
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(process_id: u32) -> i32;
        fn GetStdHandle(which: u32) -> isize;
    }
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    // SAFETY: plain Win32 calls; failure (no parent console) is harmless.
    unsafe {
        // Output already going to a pipe or a file (`| Out-String`, `> file`)
        // stays there; only a program with nowhere to write borrows the console.
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        if out == 0 || out == -1 {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

fn main() {
    if let Some(command) = me7_lab_hydrator_lib::cli::command_in(std::env::args().skip(1).collect()) {
        #[cfg(windows)]
        use_parent_console();
        std::process::exit(me7_lab_hydrator_lib::cli::main(command));
    }
    me7_lab_hydrator_lib::run();
}
