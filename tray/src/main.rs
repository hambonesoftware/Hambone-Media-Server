#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod config;

#[cfg(windows)]
mod native;

#[cfg(windows)]
fn main() {
    if let Err(error) = native::run() {
        native::show_error(&error);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Hambone Media Tray is available on Windows. Run hambone-media-server directly on this platform.");
}
