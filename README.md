# Hambone Media Server — original Rust engine

**No Jellyfin, Plex or Emby runtime dependency.** Hambone owns local identity,
library management, media authorization, database, direct streaming, and
playback history in Rust. Optional FFmpeg and FFprobe executables do codec
conversion and media inspection; they are not other media servers.

## Run on Windows

Download the successful [Windows package](https://github.com/hambonesoftware/Hambone-Media-Server/actions),
extract the ZIP into a folder you own, and double-click **HMS.exe**. This
single native program contains the Rust engine, Windows tray controller,
local dashboard and mobile PWA. No separate engine EXE or PowerShell setup
is required for normal use.

First-run Settings opens a simple native form. Confirm or browse to your
media folder and choose a local password. The default username is admin;
CPU encoding, local port 8096 (with automatic collision fallback), and a
15-minute scan schedule are preselected. Your standard Videos folder is
suggested if present and paired trusted local FFmpeg/FFprobe installations
are detected when possible. **Advanced settings** exposes all optional
controls. **Save & start** launches the server and begins indexing. The tray icon stays near the Windows clock
(check hidden icons). Right-click to open the dashboard, stop/start,
configure Settings, add another library folder, back up the database, view mobile access details or exit. Settings and local
database remain in `%LOCALAPPDATA%\HamboneMediaServer`; back up and exit old
Hambone before upgrading. Existing accounts are preserved.

For an iPhone, stop the server and open Settings to explicitly enable
private HTTPS. The mobile access dialog supplies the actual URL and public
CA certificate instructions. No network, router, or trust-store changes are
performed automatically. See [iPhone setup](docs/IPHONE-PWA-LAN.md).

Default mode is loopback-only. If an unrelated process occupies the local
port, the tray can select another free port without stopping that process.
The tray controls only its own child, using a unique readiness identifier
and a Windows Job Object. Normal stop is graceful. Physical desktop and
phone acceptance remain separate from automated tests.

For developers, build with [official Rust](https://rustup.rs/) and Windows
C++ tools: `cargo build --locked --release`. The user binary is
`target\release\HMS.exe`. A developer-only CLI build remains available
from source, but is not required or included in the normal Windows package.

### Conversion and technical details

Install a trusted FFmpeg build with libx264 and AAC encoders if you need
conversion. In HMS Settings select the installed FFmpeg and FFprobe paths.
Direct media playback does not require these tools.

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

Optional GPU progressive conversion: select NVENC (NVIDIA), QSV (Intel), or AMF (AMD) in HMS Settings. The selected hardware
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
generation, bitmap subtitles, HDR tone
mapping, licensed external metadata/cast providers, synchronized playback/
casting, native Windows service/installer and physical PC acceptance
remain separate enhancements. TV/DVR is excluded. The separate iOS PWA and same-origin server hosting are included.

Media files, private databases, paths, passwords, tokens, certs and logs must
never be committed to this public repository. Keep media roots trusted and
read-only to the server OS account; avoid concurrent untrusted filesystem
changes. The archived wrapper prototype is not part of the current Rust engine.

1080p conversion preserves smaller source dimensions and limits output to 30 fps; direct playback keeps the original source. The prepared HLS ladder uses padded 16:9 canvases (including upscaling), CPU H.264 at 360p/720p/1080p, 1080p Main level 4.0 at 4.5 Mbps target / 5 Mbps cap. All variants must finish before playback. Cache ceiling is 9 GiB/job (18 GiB across two jobs, soft monitored limit); progressive output is capped at 5 GiB/stream. GPU 1080p performance depends on the encoder and hardware.

Selectable audio: `GET/HEAD /api/media/{id}/transcode?...&audio_stream=2` and `POST /api/media/{id}/hls` body `{"start_ms":0,"audio_stream":2}` accept an optional unsigned **absolute stream index** from the authenticated `/api/media/{id}/probe` response (`streams[].index` where `codec_type` is `audio`). Explicit choices need configured FFprobe; missing/non-audio indices return 400. Omitted selection preserves first audio track if present. HLS job responses identify the selection; jobs have unique isolated caches. The dashboard labels tracks from source title/language/codec/channels. Choose a track before conversion or adaptive preparation; switching a prepared HLS track requires stopping and preparing again. Direct play remains original and browser-dependent.

## 0.5 upgrade notes

For restricted accounts, access now requires a permitted library **and** a recognized film/TV rating at or below the selected tier. Existing restricted accounts default to the G/TV-Y/TV-G tier; unrated or unrecognized items are hidden until an administrator assigns a rating. Unrestricted accounts and administrators are unchanged. See [parental controls and local metadata](docs/PARENTAL-RATINGS.md). Back up the database before upgrading and stop the tray/server before upgrading HMS.exe.

## 0.6 mobile web client

The single HMS.exe embeds the reviewed independent iPhone-first PWA. The public [Hambone Media Client launcher](https://hambonesoftware.github.io/Hambone-Media-Client/) links to the private server; it never handles local credentials or media. For installation from the private HTTPS origin, see [iPhone PWA setup](docs/IPHONE-PWA-LAN.md) and [mobile client packaging](docs/MOBILE-CLIENT.md). Enable private HTTPS in the native HMS Settings window after stopping the server.

## 0.7 cinematic dashboard and metadata

The desktop dashboard and installed mobile client feature cinematic backdrops, poster shelves,
recent additions, continue watching, favorites, and detail pages. Existing media, accounts, and
ratings are preserved. Local posters and `-fanart` or `-backdrop` images take precedence over cached
online images.

Optional TMDB matching: go to **Settings → Server administration → Movie and TV artwork** on your
server, obtain a personal API Read Access Token at [TMDB API settings](https://www.themoviedb.org/settings/api),
and paste it into the local form; do not share it. Enable the provider, then choose **Find missing
matches**. Unique exact title/year matches are automatic; uncertain matches need approval. Strict
TV filenames such as `Series Name (2020) S01E02.mp4` support series/episode metadata; ambiguous
numbering is not guessed. Ratings for restricted accounts must still be set locally. Artwork and
metadata are stored locally. No media files or paths are sent to the provider. TMDB's free API is
for noncommercial use subject to its terms. The public launcher preview contains fictional artwork,
not your personal library.

Provider HTTP behavior is checked using synthetic responses; live TMDB requires your own token.
