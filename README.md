# Hambone Media Server — original Rust engine

**No Jellyfin, Plex or Emby runtime dependency.** Hambone owns local identity,
library management, media authorization, database, direct streaming, and
playback history in Rust. Optional FFmpeg and FFprobe executables do codec
conversion and media inspection; they are not other media servers.

## Run on Windows

Download the most recent successful [Windows package](https://github.com/hambonesoftware/Hambone-Media-Server/actions).
Extract the entire ZIP into a folder you own. Double-click
**`hambone-media-tray.exe`**. On the first run, a visible native Rust setup
console asks for your media folder, optional FFmpeg/FFprobe paths, encoder
and scan interval, and first local administrator password. It saves private
launcher options (never passwords) in LocalAppData and starts the server.
No PowerShell script or execution-policy bypass is needed.

After setup, the tray runs without a persistent console window. Find its teal
H/play icon in the Windows notification area (check hidden icons if needed).
Right-click for Start Server, Stop Server, Open Dashboard, Status, and Exit.
Double-click opens the local dashboard. The companion starts
`hambone-media-server.exe` from the same folder, so both executables must be
kept together. It controls only its own child, refuses to take over other
processes using the configured port (default 8096), chooses a free alternate for unrelated listeners, defaults to loopback, and does not modify firewall,
router, Windows startup or services. Normal Stop/Exit requests graceful
shutdown; after a 15-second drain timeout the managed process tree is stopped.
Local settings and server log stay under `%LOCALAPPDATA%\HamboneMediaServer`.
Actual physical Windows UI acceptance remains to be tested.

Alternatively, open PowerShell in the extracted folder:

```powershell
.\hambone-media-server.exe --data-dir "$env:LOCALAPPDATA\HamboneMediaServer" create-user --username admin --admin
.\hambone-media-server.exe --data-dir "$env:LOCALAPPDATA\HamboneMediaServer" serve --media-root "D:\Media"
```

Replace the example media directory with yours. The password is prompted
and is never a command argument. Run **http://127.0.0.1:8096/** on the PC;
sign in, click Scan library, browse and play. Stop with Ctrl+C.

Build from source with [official Rust](https://rustup.rs/) and its Windows
C++ toolchain: `cargo build --locked --release`. The executables are
`target\release\hambone-media-server.exe` and
`target\release\hambone-media-tray.exe`.

### Conversion and technical details

Install a trusted FFmpeg build with `libx264` and AAC encoders. Point the
server explicitly to the installed binaries (not internet URLs):

```powershell
.\hambone-media-server.exe --data-dir "$env:LOCALAPPDATA\HamboneMediaServer" serve --media-root "D:\Media" --ffmpeg "C:\ffmpeg\bin\ffmpeg.exe" --ffprobe "C:\ffmpeg\bin\ffprobe.exe"
```

Direct play sends the original file with authenticated byte ranges. The
dashboard offers **Convert for browser (720p or 1080p)** (fragmented MP4), or
**Adaptive stream (360p / 720p / 1080p)**, which prepares three aligned H.264 HLS VOD
renditions. Playback starts when all three renditions finish and validate, not
immediately. Native HLS or the bundled hls.js player selects quality;
automatic network-driven switching still requires client testing.
Prepared HLS uses the software encoder, permits seeks within the generated
window, and expires after 15 minutes idle. Generation is capped at two jobs,
2 hours of media and a 1-hour preparation deadline; 9 GiB per job is a
polled soft quota. Cancel from the player when leaving a stream.
Progressive fragmented MP4 supports a saved start offset but not continuous
byte-range seeking. Both modes share a two-process encoder limit.

Optional GPU progressive conversion: add `--encoder nvenc` (NVIDIA),
`--encoder qsv` (Intel), or `--encoder amf` (AMD). The selected hardware
encoder must pass a tiny actual encode on your PC before the server starts.
If not, select `--encoder cpu`; no silent fallback. FFmpeg build and GPU
driver are prerequisites. This uses a hardware H.264 encoder with software
input decoding/scaling; it does not claim hardware decode or HDR tone mapping.
Real GPU hardware performance remains unverified in development.

### Multiple directories

Start once with the primary `--media-root`, then use the local CLI to add a
separate, non-overlapping directory. Rescan using the dashboard.

```powershell
.\hambone-media-server.exe --data-dir "$env:LOCALAPPDATA\HamboneMediaServer" add-library --name "Music" --kind music --root "E:\Music"
```

Types: movies, tv, music, photos, home, mixed. The scanner only reads allowed
media extensions. Add `--scan-interval-minutes 15` to enable optional
background scanning (0–1440; 0 is off). The dashboard reports scan state. A failed/inaccessible root aborts the scan rather than
marking the previous catalog missing. Stable IDs persist on repeat scans.

Users can search by title/local metadata, filter by library, see favorites,
recent additions and continue watching, create ordered personal collections,
play media and view photos. Administrators can create local accounts,
restrict non-admin accounts to selected libraries, revoke their sessions,
edit metadata, and see diagnostic counts. Each user can review and revoke
individual signed-in device sessions. Existing viewers have access to
all libraries unless explicitly restricted; this is not rating-based filtering.
Use the same-origin dashboard for all local operations.

For metadata, place optional `Movie.json` beside `Movie.mp4` with fields such
as `{"title":"My Movie","year":2020,"genre":"Adventure","summary":"..." }`.
Supported fields include title, year, genre, summary, rating, series, season,
episode, artist, album. Admin edit overrides JSON, which overrides local NFO.
Adjacent UTF-8 SRT/VTT captions and JPEG/PNG/WebP poster or cover artwork
also work. See [local sidecars](docs/LOCAL-SIDECARS.md) for exact file naming.
Supported embedded text subtitle tracks can also be extracted through the
configured FFmpeg/FFprobe pair; UTF-8 captions can shift to a progressive
start offset. Bitmap subtitles and automatic subtitle/artwork downloads are
not configured. No online provider is required.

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
built media engine, not complete Plex/Emby parity. Prepared 360p/720p/1080p HLS, optional GPU encoding, local captions and artwork,
and per-device session revocation have been added. Instant adaptive segment
generation, bitmap subtitles, audio-track selection, HDR tone
mapping, licensed external metadata/cast providers, synchronized playback/
casting, native Windows service/installer and physical PC acceptance
remain separate enhancements. TV/DVR and the separate iOS PWA are explicitly
excluded at the owner's request.

Media files, private databases, paths, passwords, tokens, certs and logs must
never be committed to this public repository. Keep media roots trusted and
read-only to the server OS account; avoid concurrent untrusted filesystem
changes. The archived wrapper prototype is not part of the current Rust engine.

1080p conversion preserves smaller source dimensions and limits output to 30 fps; direct playback keeps the original source. The prepared HLS ladder uses padded 16:9 canvases (including upscaling), CPU H.264 at 360p/720p/1080p, 1080p Main level 4.0 at 4.5 Mbps target / 5 Mbps cap. All variants must finish before playback. Cache ceiling is 9 GiB/job (18 GiB across two jobs, soft monitored limit); progressive output is capped at 5 GiB/stream. GPU 1080p performance depends on the encoder and hardware.

Selectable audio: `GET/HEAD /api/media/{id}/transcode?...&audio_stream=2` and `POST /api/media/{id}/hls` body `{"start_ms":0,"audio_stream":2}` accept an optional unsigned **absolute stream index** from the authenticated `/api/media/{id}/probe` response (`streams[].index` where `codec_type` is `audio`). Explicit choices need configured FFprobe; missing/non-audio indices return 400. Omitted selection preserves first audio track if present. HLS job responses identify the selection; jobs have unique isolated caches. The dashboard labels tracks from source title/language/codec/channels. Choose a track before conversion or adaptive preparation; switching a prepared HLS track requires stopping and preparing again. Direct play remains original and browser-dependent.

## 0.5 upgrade notes

For restricted accounts, access now requires a permitted library **and** a recognized film/TV rating at or below the selected tier. Existing restricted accounts default to the G/TV-Y/TV-G tier; unrated or unrecognized items are hidden until an administrator assigns a rating. Unrestricted accounts and administrators are unchanged. See [parental controls and local metadata](docs/PARENTAL-RATINGS.md). Back up the database before upgrading and stop the tray/server before replacing both executables.

## 0.6 mobile web client

The Windows package includes an independently authored iPhone-first PWA under `client/`. The public [Hambone Media Client launcher](https://hambonesoftware.github.io/Hambone-Media-Client/) links to the private server; it never handles local credentials or media. For installation from the private HTTPS origin, see [iPhone PWA setup](docs/IPHONE-PWA-LAN.md) and [mobile client packaging](docs/MOBILE-CLIENT.md). Use the optional private-LAN launcher only after exiting the normal tray.
