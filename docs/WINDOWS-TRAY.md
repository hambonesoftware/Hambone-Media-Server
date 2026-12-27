# Windows tray companion

Extract the entire Windows build ZIP to a folder on your PC. Keep
`hambone-media-tray.exe`, `hambone-media-server.exe`, and
`Start-Hambone.ps1` together.

**Double-click `hambone-media-tray.exe`.** It adds a teal Hambone play/H
notification-area icon (check the taskbar's hidden-icons menu if necessary)
and starts the local Rust media server. Normal tray operation has no visible
console. On the first run, the native Rust server's `setup` command opens a visible
console to select the media folder, optional FFmpeg/FFprobe paths and
encoder, scan interval, and local dashboard port, and create the first local admin account. After
successful setup the console exits and the tray automatically starts the
hidden server. No PowerShell execution-policy override is needed. The
bundled PowerShell script remains an optional manual setup/foreground fallback.

Right-click the icon to:

- **Open Dashboard**: launch the default browser at the configured loopback URL (default `http://127.0.0.1:8096/`)
  after verifying the local health endpoint. Double-clicking the icon also opens it.
- **Start Server**: start the existing configured local instance.
- **Stop Server**: stop the server owned by this tray companion, retaining
  account and library data.
- **Status / Local Log Location**: display readiness, failure details and
  the private settings/log paths.
- **Exit (stop server)**: stop the owned server and remove the tray icon.

The server executable contains the media server engine. The tray executable
is its small Windows-only launcher and lifecycle manager; it is not a
second media engine. You can still run the engine independently with
the original CLI or `Start-Hambone.cmd`, which retains foreground operation.

The wizard saves non-secret settings to
`%LOCALAPPDATA%\HamboneMediaServer\launcher.json`. Passwords are entered
only at the visible account-creation prompt. The server DB and logs remain
in LocalAppData, not the archive or Git. If you need to change setup,
stop the server, keep your DB, move the launcher.json file aside, and
click Start to run the setup wizard again; changing the primary media root
of an initialized database still requires the documented migration procedure.
The tray creates/replaces `tray-server.log` on each server start; it may
contain private local paths or error information. Never publish it blindly.

The tray explicitly binds loopback-only (127.0.0.1, configurable port); it does not
enable network sharing, firewall rules, router forwarding, startup at login,
or a Windows service. Secure LAN operation is separately opt-in with the
server CLI and trusted TLS, described in [SECURE-LAN.md](SECURE-LAN.md).
No administrator privilege is required for normal local use.

The first-run wizard suggests port 8096 if free, otherwise a free alternate. Existing launcher files without a port use 8096. If an unrelated program occupies the configured port, the tray automatically selects and persists a free alternate without stopping the other program. To choose a particular port later, stop the tray, edit the numeric `port` in launcher.json, and restart it. A recognized independently launched Hambone instance on the configured port is left alone; stop it yourself before starting the tray. The dashboard and status show the actual selected port. The manual PowerShell launcher reads and respects the same port; manually choose a different port in its setup or config if occupied. The native tray handles fallback automatically. A random per-launch health identifier prevents confusing an unrelated listener that wins the bind race with the child.

A session-scoped mutex avoids duplicate companion windows. A preflight
port bind and actual child health check avoid treating an independent
server as the owned child. Port conflicts and child startup failures show
a dialog and status, with no attempt to terminate an unowned process.
Readiness is checked for up to 25 seconds.

On Stop/Exit the tray writes a unique private stop marker and the server
uses its existing normal graceful shutdown path. A very long stream can
delay shutdown; after a 15-second timeout the tray closes its Windows Job
Object to terminate only its managed process tree. The same Job Object
prevents orphaned managed FFmpeg/server processes if the tray crashes.
SQLite transactions remain atomic, but forced termination can interrupt a
current stream or uncommitted operation. The tray is **not** a substitute
for a backup; use the existing backup command for recovery.

Build both executables from the workspace with
`cargo build --locked --release`. The Linux tray executable is an explicit
unsupported-platform stub, while the Linux server works normally. Windows
CI compiles the native GUI and packages both EXEs. The real HTTP smoke
test checks the readiness response and file-marker shutdown protocol on
Linux. Native Windows tray icon appearance, Explorer behavior, and the
interactive setup prompt require physical Windows acceptance testing.
