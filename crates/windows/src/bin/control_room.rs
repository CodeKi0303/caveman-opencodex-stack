#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    caveman_windows::control::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("ControlRoom requires Windows.");
    std::process::exit(1);
}
