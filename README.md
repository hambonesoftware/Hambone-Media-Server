# Hambone Media Server — original Rust engine

**No Jellyfin, Plex or Emby runtime dependency.** Hambone owns local identity,
library management, media authorization, database, direct streaming, and
playback history in Rust. Optional FFmpeg and FFprobe executables do codec
conversion and media inspection; they are not other media servers.

## Run on Windows

Download the most recent successful [Windows GitHub Actions artifact](https://github.com/hambonesoftware/Hambone-Media-Server/actions).
Extract the entire package, not just the executable. Run `Start-Hambone.cmd`
for a guided local setup (or run `Start-Hambone.ps1` in PowerShell according to
your system's script policy). It asks for your media directory, optional
trusted FFmpeg/FFprobe paths, and a first local administrator. It stores
launcher options in your private LocalAppData folder.

Alternatively, open PowerShell in the extracted folder:

```powershell
.\hambone-media-server.exe --data-dir "$env:LOCALAPPDATA\HamboneMediaServer" create-user --username admin --admin
.\hambone-media-server.exe --data-dir "$env:LOCALAPPDATA\HamboneMediaServer" serve --media-root "D:\Media"
```

Replace the example media directory with yours. The password is prompted
and is never a command argument. Run **http://127.0.0.1:8096/** on the PC;
sign in, click Scan library, browse and play. Stop with Ctrl+C.

Build from source with [official Rust](https://rustup.rs/) and its Windows
C++ toolchain: `cargo build --locked --release`. The executable is
`target\release\hambone-media-server.exe`.

### Conversion and technical details

Install a trusted FFmpeg build with `libx264` and AAC encoders. Point the
server explicitly to the installed binaries (not internet URLs):

```powershell
.\hambone-media-server.exe --data-dir "$env:LOCALAPPDATA\HamboneMediaServer" serve --media-root "D:\Media" --ffmpeg "C:\ffmpeg\bin\ffmpeg.exe" --ffprobe "C:\ffmpeg\bin\ffprobe.exe"
```

Direct play sends the original file with authenticated byte ranges. The
dashboard offers **Convert for browser (720p)** for formats that aren't
directly supported. Conversion is a fixed CPU H.264/AAC fragmented MP4
stream, not yet adaptive HLS. Start at a saved offset; continuous seeking in
converted streams is not promised. Two concurrent conversions, bounded
memory and time, and cancellation on connection close. Browser playback
compatibility depends on the browser and encoder.

### Multiple directories

Start once with the primary `--media-root`, then use the local CLI to add a
separate, non-overlapping directory. Rescan using the dashboard.

```powershell
.\hambone-media-server.exe --data-dir "$env:LOCALAPPDATA\HamboneMediaServer" add-library --name "Music" --kind music --root "E:\Music"
```

Types: movies, tv, music, photos, home, mixed. The scanner only reads allowed
media extensions. A failed/inaccessible root aborts the scan rather than
marking the previous catalog missing. Stable IDs persist on repeat scans.

Users can search by title/local metadata, filter by library, see favorites,
recent additions and continue watching, create ordered personal collections,
play media and view photos. Administrators can create local accounts,
restrict non-admin accounts to selected libraries, revoke their sessions,
edit metadata, and see diagnostic counts. Existing viewers have access to
all libraries unless explicitly restricted; this is not rating-based filtering.
Use the same-origin dashboard for all local operations.

For metadata, place optional `Movie.json` beside `Movie.mp4` with fields such
as `{"title":"My Movie","year":2020,"genre":"Adventure","summary":"..." }`.
Supported fields include title, year, genre, summary, rating, series, season,
episode, artist, album. Admin edit overrides sidecar data. No internet metadata
provider or copyrighted artwork download is configured.

### Backup and recovery

```powershell
.\hambone-media-server.exe --data-dir "$env:LOCALAPPDATA\HamboneMediaServer" backup --output "D:\PrivateBackups\hambone.sqlite3"
.\hambone-media-server.exe --data-dir "$env:LOCALAPPDATA\HamboneRestored" restore --source "D:\PrivateBackups\hambone.sqlite3"
.\hambone-media-server.exe --data-dir "$env:LOCALAPPDATA\HamboneMediaServer" reset-password --username admin
```

Backup uses a consistent SQLite snapshot and integrity check. Restore requires
a new, nonexistent data directory and revokes all old sessions; it doesn't
copy or change your media. Store backups privately (they contain account
hashes and local media catalog). Password changes reset all account sessions.

### Secure LAN access (optional)

Local-only remains the default. Read [secure LAN configuration](docs/SECURE-LAN.md)
for explicit private-address HTTPS, trusted client certificates, exact hosts,
Secure cookies, and login limiting. No wildcard/public binding, router
forwarding, or firewall changes performed automatically. Do not use a browser's
certificate warning bypass or expose the server through a public proxy.

### Verification and limits

See [API v1](docs/API.md), [feature/acceptance roadmap](docs/PRODUCT-PLAN.md)
and [test evidence](docs/TESTING.md). The project is still an independently
built media engine, not complete Plex/Emby parity. Adaptive HLS, GPU conversion,
subtitles, artwork/cast providers, tuners/DVR, device sync/casting,
a native Windows service/tray installer, and physical PC acceptance remain
further work. The separate iOS PWA is deferred at the owner's request.

Media files, private databases, paths, passwords, tokens, certs and logs must
never be committed to this public repository. Keep media roots trusted and
read-only to the server OS account; avoid concurrent untrusted filesystem
changes. The archived wrapper prototype is not part of the current Rust engine.
