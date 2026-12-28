# HMS: native Windows server manager

**Double-click HMS.exe.** This single executable contains the original
native Rust engine, desktop notification-area controller and the complete
mobile web client. Extract it from the release ZIP and keep the documentation
for reference. There is no second visible executable, command prompt, or
PowerShell script for normal use.

First-run Settings is a native Windows form. Browse to your existing media
folder, set a local administrator username and password, and optionally
configure FFmpeg/FFprobe and encoder for conversion. Set the local port and
scan interval as desired. Save & start launches the server in the background.
The password is masked and is passed directly to the in-process local account
creation code, never in a process argument or launcher settings. Existing
local admins and media database are preserved. To upgrade, stop and exit
the prior server, back up the database, and replace the executable.

The teal H/play icon appears near the Windows clock (check hidden icons).
Right-click for Open Dashboard, Settings, Mobile access / copy details,
Start Server, Stop Server, Status and Exit. Stop before changing settings. The stopped-only Add library folder and Backup database actions use native folder/file pickers; backups never overwrite an existing file.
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
