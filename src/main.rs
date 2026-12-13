#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(not(windows))]
compile_error!("Codex Session Tray requires Windows.");

#[cfg(windows)]
mod ide;
#[cfg(windows)]
mod live;
#[cfg(windows)]
mod locator;
#[cfg(windows)]
mod scanner;
#[cfg(windows)]
mod virtual_desktop;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
fn main() {
    windows::run();
}
