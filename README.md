# Hambone Media Server

**Your media. Your space.** A native Rust personal media server with its own
catalog, local accounts, permissions, playback engine, Windows tray, and
installable mobile web client. No Plex, Emby or Jellyfin runtime dependency
and no cloud account required for your own library.

The flagship build is deliberately release-gated. A candidate is not a
finished release just because it compiles. See [acceptance](docs/FLAGSHIP-ACCEPTANCE.md)
and the feature registry for the current scope, verified evidence and
remaining limitations. Use only the final tested Windows artifact, not
an intermediate staging artifact.

## Get started on Windows

1. Extract the final **HMS-flagship-windows-x64** archive into a permanent
   folder you own. Double-click **HMS.exe**. It contains the native tray,
   Rust server, desktop dashboard and private mobile client.
2. In the first-run window, confirm or browse to your main media folder.
   Create a local administrator password (12+ bytes). The username defaults
   to **admin**; default local port, CPU encoder, and 15-minute automatic
   scan are preselected. Standard Videos and trusted installed FFmpeg tools
   are suggested when found. Choose **Save & start**.
3. Right-click the Hambone icon near the Windows clock (including hidden
   icons) and choose **Open Dashboard**. Your library begins indexing
   automatically. Sign in with your local account.

The default server is **local-only**. No automatic firewall, router,
trust-store or external account changes are made. If the chosen loopback port
is busy, HMS finds a free port without stopping the other service.

### All normal operations are graphical

- **Settings…** while stopped: primary folder, optional FFmpeg/FFprobe paths,
  encoder, private LAN/overlay HTTPS, port and scan interval.
- **Add library folder…** while stopped: choose Mixed (default), Movies, TV,
  Music, Photos or Home videos, browse to a non-overlapping folder and confirm.
- **Start / Stop / Status**: the tray owns and controls only its own server
  process and conversion children.
- **Back up database… / Restore backup…** while stopped: choose an existing
  private snapshot or a new destination. Restoration validates the selected
  backup and media root, retains a pre-restore database, and invalidates
  old sessions. It never changes media files.
- Optional **Launch at sign-in…** asks before registering this HMS.exe in
  the current Windows user's startup configuration. Disable it from the
  same menu before moving/removing the portable executable.

Local settings and database reside in the standard local app-data directory.
To upgrade from 0.7, back up the database using the tray, exit HMS, then
replace only HMS.exe. Your settings, accounts and media are retained.
Do not run two tray instances or move a working library without a separate
migration.

## Your library

- Cinematic featured artwork, responsive poster shelves, details,
  Continue Watching, recently added, favorites and private collections.
- Movie and series/episode navigation, artist/album music grouping,
  photo albums, genres, sort/filter/search and possible-duplicate review.
  Duplicate groups are candidate versions, not proof of identical bytes;
  no media is ever removed by the server.
- Queue play, previous/next, shuffle/repeat and photo slideshow controls.
- Local user administration, passwords, per-device session revocation,
  library grants and parental ratings. Restricted accounts see only
  permitted, recognized content ratings; missing/unrecognized ratings
  are hidden until an administrator assigns one.
- Settings and diagnostics expose aggregate catalogue/session/encoder,
  HLS and download activity, not viewing history or paths belonging to
  another user.

## Metadata and posters

Existing JSON and NFO metadata, local posters/backdrops and manual
administrator edits work without an external API. Local metadata is preferred.
The optional TMDB integration uses the official developer API, not web scraping:

1. Visit [TMDB API settings](https://www.themoviedb.org/settings/api) and
   obtain your own API Read Access Token under the applicable terms.
2. On your **local** HMS dashboard, go to **Settings → Server administration →
   Movie and TV artwork**. Paste the token only there; enable metadata.
3. Choose **Find missing matches**. The server auto-matches confident unique
   title/year results; ambiguous results require manual approval. Stop
   a batch when desired. Strict single-episode filenames such as
   `Series Name (2020) S01E02.mp4` support episode matching.

Artwork is cached locally, and your media files are not uploaded. TMDB
offers free personal/noncommercial API use subject to its [terms and FAQ](https://developer.themoviedb.org/docs/faq);
third-party service availability and actual account authentication are separate
from the simulated-provider test suite. This product uses the TMDB API but
is not endorsed or certified by TMDB.

## Playback

Direct play serves your original with authenticated HTTP byte ranges.
Install/select a trusted FFmpeg and FFprobe pair for conversion and technical
inspection; the native setup detects existing trusted tools and offers a
link to obtain them. No codec executable is silently downloaded.

- Browser playback supports saved progress, seek and available caption tracks.
- **Fast stream** uses one chosen fixed 360p, 720p or 1080p profile and begins
  as soon as validated segments become available. Changing quality or jumping
  to another source position starts a new bounded job.
- **Adaptive** prepares three aligned H.264/AAC HLS renditions; it can adapt
  among prepared 360p, 720p and 1080p. It remains a safe fallback and must
  finish preparation before playback. Fixed fast-stream playback is not
  advertised as automatic adaptive switching.
- Progressive 720p/1080p conversion and selectable audio are available when
  FFmpeg is configured. Direct play preserves the original resolution; smaller
  progressive sources are not needlessly upscaled. Native client/codec support
  determines which files can play without conversion.
- Source chapters are available from valid FFprobe chapter metadata; timings
  are source-relative and bounded. Unsupported bitmap captions and detected HDR transfer metadata are labeled
  honestly. Eligible tagged 10-bit PQ or HLG sources can optionally be
  converted to SDR with a validated CPU FFmpeg filter chain. The explicit
  mode is progressive only, fixed reference/peak assumptions; no automatic
  HLS, GPU, Dolby Vision or display calibration claims. Bitmap subtitle
  rendering is not implemented. See [HDR to SDR](docs/HDR-TONE-MAPPING.md).

GPU progressive encoding options (NVENC/QSV/AMF) require the user's supported
GPU, drivers and FFmpeg build. The native setup tests the selected encoder
before starting. Actual hardware performance depends on that machine; no
GPU, HDR or real-phone throughput guarantee is inferred from software tests.

## iPhone, iPad and private network access

Stop the server, open native Settings, enable private HTTPS and choose
the PC's exact private home-network IPv4 address (or a separately configured
private VPN/overlay IPv4 address). An actual local interface and available
port are required. HMS makes a private device-specific certificate and displays
only the public CA fingerprint and client URL in **Mobile access / copy details**.
Verify the fingerprint and explicitly trust only the public CA on your own
phone; never transfer server-key.pem. Open that private HTTPS URL in Safari
and choose **Add to Home Screen**.

See [iPhone PWA setup](docs/IPHONE-PWA-LAN.md). The public [launcher/preview](https://hambonesoftware.github.io/Hambone-Media-Client/)
contains fictional artwork and only opens the private server address. It
does not accept credentials or proxy anyone's media.

Optional original file downloads are **off by default**. An administrator
may enable explicit OS-level downloads for unrestricted local accounts.
The saved file is managed by the device's Downloads/Files app; no hidden
private browser cache or encrypted offline vault is implied. Received copies
cannot be recalled by logout or revocation. Native Safari AirPlay appears
only when the browser and receiver expose suitable capabilities; actual
receiver and private VPN operation depend on your equipment and existing
network setup. No VPN installation, public relay, casting server or
automatic port forwarding is included. See [offline, AirPlay and private
remote access](docs/OFFLINE-AND-CASTING.md).

## Verification and scope

The [flagship gate](docs/FLAGSHIP-ACCEPTANCE.md) requires actual named Rust
tests, generated-media HTTP/TLS/FFmpeg tests, genuine native Windows GUI
execution, desktop and 390px mobile Chromium tests with real media,
screen captures, an actual previous-release database/config upgrade,
and measured catalogue, browser and playback timing. It rejects skipped,
failed, missing or stale evidence. The final strict-gated package contains
an exact coverage report. Physical Windows/iPhone, real GPU, live TMDB and
AirPlay/VPN receiver acceptance remain separately identified limitations.

No Live TV/DVR (excluded by design), native iOS IPA, paid streaming catalogues,
DRM circumvention, proprietary receiver protocol, or remote public service.
Only stream files you are entitled to use. Private databases, credentials,
certificate keys and media must never be committed or uploaded.

## Developer reference

Original Rust server and native Windows tray build:
`cargo build --locked --release`. The user-visible binary is
`target/release/HMS.exe` on Windows. FFmpeg/FFprobe are subordinate local
codec/inspection tools, not another media server. The standalone developer
CLI is available from source, but is not required for routine use.

See [API](docs/API.md), [local sidecars](docs/LOCAL-SIDECARS.md),
[ratings](docs/PARENTAL-RATINGS.md), [Windows tray](docs/WINDOWS-TRAY.md),
[private TLS](docs/SECURE-LAN.md), [incremental HLS](docs/INCREMENTAL-HLS.md),
[chapters](docs/CHAPTERS-AND-PLAYBACK-METADATA.md), and [verification](docs/TESTING.md).
