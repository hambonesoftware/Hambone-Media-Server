# HMS: native Windows server manager

**Double-click HMS.exe.** This single executable contains the original
native Rust engine, desktop notification-area controller and the complete
mobile web client. Extract it from the release ZIP and keep the documentation
for reference. There is no second visible executable, command prompt, or
PowerShell script for normal use.

First-run Settings is a native Windows form with only the basic fields
shown. Confirm the suggested Videos folder or use Browse to select your
media directory. Enter and confirm a local password. The default account is
admin, CPU encoding, port 8096 and automatic scans every 15 minutes, including
an initial scan. Paired local conversion tools are detected if available;
expand Advanced settings to review, clear or pick tools and change the
username, encoder, port or scan interval. Save & start launches the server
in the background. Private HTTPS is optional and off by default.
The password is masked and is passed directly to the in-process local account
creation code, never in a process argument or launcher settings. Existing
local admins and media database are preserved. To upgrade, stop and exit
the prior server, back up the database, and replace the executable.

The teal H/play icon appears near the Windows clock (check hidden icons).
Right-click for Open Dashboard, Settings, Mobile access / copy details,
Start Server, Stop Server, Status and Exit. Stop before changing settings. The stopped-only Add library folder and Backup database actions use native folder/file pickers; backups never overwrite an existing file. Add library uses the chosen folder name and mixed media type. Database restore into a new directory remains an advanced recovery procedure, not an in-place GUI overwrite.
Double-click the tray icon to open the dashboard. The web dashboard is also
a GUI for media browsing/playback, scanning, local accounts, parental access,
metadata, favorites, collections and sessions.

Default operation is loopback-only on the PC, often port 8096. Another
program occupying the chosen local port is left alone and a free alternate
port can be selected. A separately launched Hambone instance is never
adopted or terminated. Explicit private HTTPS in Settings is required for
access from another device. See [iPhone setup](IPHONE-PWA-LAN.md). No
firewall/router settings, port forwarding or trust stores are modified.

The launcher owns only its own hidden HMS engine child, uses a random
per-launch identity checked through health, and stops gracefully using a
private marker. A Windows Job Object bounds orphan process cleanup if the
tray crashes or graceful stop times out. Stop/Exit may interrupt playback.
Settings, SQLite database and private logs are in
`%LOCALAPPDATA%\HamboneMediaServer`. Never publish private logs, database,
or TLS private keys.

This release does not automatically start at Windows login or install as a
Windows service. Physical Windows tray appearance, firewall behavior, and
iPhone certificate trust and Safari playback must be verified on the actual
devices. The build includes a Windows GUI smoke test where an interactive
Explorer notification area is available; a runner without one reports a skip.

## Optional launch at Windows sign-in and safe recovery

Hambone remains a portable single GUI executable, with no system service or
installer required. The tray menu offers **Launch at sign-in…** and **Disable
launch at sign-in…**. The app asks before changing the current Windows user's
Run registry value; it never registers itself by default and never modifies
another application's value or machine-wide settings. Move HMS.exe to its
intended permanent folder before enabling this option. If you move it later,
disable the old entry and enable the new location. Windows controls actual
sign-in behavior ([Microsoft Run keys](https://learn.microsoft.com/windows/win32/setupapi/run-and-runonce-registry-keys)).

When the server is stopped, choose **Back up database…** to save a new local
snapshot. Choose **Restore backup…**, select your own Hambone SQLite backup,
and review the explicit confirmation. The restore validates the staged database
and the current media root and local administrator, clears sessions, keeps a
verified private recovery snapshot of the current database, and replaces the
active file only after closing the SQLite WAL. Existing launcher settings and
media files remain unchanged; start the server explicitly, then sign in again.
A backup for a different media root is rejected. If current data cannot be safely
backed up, the operation fails without intentionally replacing it. Keep both the
backup and recovery snapshot private. The same-volume replacement uses Rust's
[documented file rename](https://doc.rust-lang.org/std/fs/fn.rename.html) semantics.
