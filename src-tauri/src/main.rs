#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let mut args = std::env::args();
    if args.nth(1).as_deref() == Some("cli") {
        std::process::exit(e7_lab_hydrator_lib::cli::main(args.collect()));
    }
    e7_lab_hydrator_lib::run();
}
