//! Native Windows applications. The outage policy and SSH argument validation
//! are independent of Win32 so they also run in Linux CI.
#[cfg_attr(not(windows), allow(dead_code))]
#[cfg(any(windows, test))]
mod admin;
#[cfg(windows)]
mod askpass;
#[cfg(windows)]
mod bootstrap;
#[cfg(windows)]
mod clipboard;
#[cfg(windows)]
pub mod control;
#[cfg(windows)]
mod dashboard;
#[cfg(windows)]
mod image;
#[cfg_attr(not(windows), allow(dead_code))]
#[cfg(any(windows, test))]
mod monitor;
#[cfg(windows)]
mod native;
#[cfg(windows)]
mod network;
#[cfg(windows)]
mod restart;
#[cfg(windows)]
mod ssh;
#[cfg(windows)]
mod transfer;
#[cfg(windows)]
pub mod tray;
