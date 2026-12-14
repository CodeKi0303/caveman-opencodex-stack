#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    caveman_windows::tray::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Bridge requires Windows.");
    std::process::exit(1);
}
