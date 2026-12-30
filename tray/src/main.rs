#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod config;

#[cfg(windows)]
mod native;
#[cfg(windows)]
mod theme;
#[cfg(windows)]
mod wizard;

fn main() {
    // Hidden local child invocation, not a separate distributed engine executable.
    // Stdout/stderr are inherited from the tray's private log handles.
    let mut args = std::env::args_os();
    let program = args.next().unwrap_or_else(|| "HMS".into());
    if args.next().is_some_and(|arg| arg == "--engine") {
        if let Err(error) =
            hambone_media_server::run_cli_with_args(std::iter::once(program).chain(args))
        {
            eprintln!("{error:#}");
            std::process::exit(1);
        }
        return;
    }
    #[cfg(windows)]
    if let Err(error) = native::run() {
        native::show_error(&error);
        std::process::exit(1);
    }
    #[cfg(not(windows))]
    eprintln!(
        "HMS native GUI is available on Windows. Use the developer server CLI on this platform."
    );
}
