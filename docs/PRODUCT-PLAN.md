# Hambone Media Server — native Rust product plan

## Decision

Original server, not a Jellyfin, Plex, or Emby wrapper. Rust owns the HTTP API,
authentication, database/schema, library scanner, media identity, authorization,
stream delivery, sessions, and playback state. Use FFmpeg/ffprobe as subordinate
codec/inspection tools, not a media-server dependency. Build an independent
iOS/iPadOS PWA repository after stabilizing the server API. No cloud account or
subscription required for local media and accounts.

## Architecture direction

- `server`: Rust async HTTP service, originally loopback-only. SQLite catalog,
  salted Argon2id password hashing, revocable random per-user sessions, admin-only
  mutations, structured migrations and persistent progress.
- `library`: allowlisted local directories, stable item IDs, media file
  discovery/read-only scans, metadata providers, background queues, error recovery.
  Never accept a file-system path directly from a playback client; map authorized
  item IDs to contained media paths. Prevent symlink/junction traversal and
  path escape. Keep data/media outside the source checkout.
- `playback`: authenticated direct-stream byte ranges; inspect tracks using
  ffprobe; an explicit transcoding scheduler will run FFmpeg with argument
  arrays, constrained input/output paths, controlled codecs, resource limits,
  cancellation, no shell interpolation, and cleanup. Support HLS, subtitles,
  seeking, capability negotiation, direct play/remux/transcode and HDR.
- `identity`: local accounts, password hashing, session expiry/revocation,
  permissions and library visibility. Later device sessions, parent profiles,
  account recovery, rate limits, audit event retention. Do not allow remote
  login until HTTPS, origin protection and tests are ready.
- `ui`: first browser/CLI administration then native Windows tray/config
  installer. Separate PWA client builds static UI and uses versioned REST API.
  Host client and API under same trusted HTTPS origin; public GitHub Pages only
  a fixture/demo, not an insecure LAN gateway. No service-worker cache of private
  media, credentials or metadata by default.
- `ops`: versioned database migrations, snapshot/restore, safe updates, separate
  logs without credentials or private media paths where possible, Windows
  installer/service, optional private VPN. No automatic router forwarding.

## Feature matrix

Current 0.6 baseline: the Rust service now includes local account management,
per-library family grants, multiple roots, local JSON metadata and manual edits,
search/favorites/resume/recent views, private ordered collections, photo
display, FFprobe technical data, bounded fixed-profile H.264/AAC conversion,
private HTTPS with login limiting, SQLite backup/restore, and a Windows launcher
script. Linux unit and actual HTTP/HTTPS transcoding smoke tests passed.
The table below defines broader product acceptance, not a claim of parity.
0.3 adds prepared 360p/720p/1080p HLS VOD and selectable 1080p progressive conversion, optional tested-at-startup hardware
encoder profiles (physical GPU acceptance pending), local and embedded text subtitle tracks,
local artwork, NFO fallback, periodic scan monitoring, and per-device session
revocation. 0.4 adds the native Rust Windows tray companion and first-run setup. 0.5 adds selectable audio for conversion and prepared HLS, expanded NFO/manual metadata, and fail-closed parental content rating tiers for restricted accounts. Unrated items are hidden from restricted users until reviewed. 0.6 adds the separately-versioned mobile PWA, public launcher, same-origin embedded shell, and a single native HMS.exe with graphical setup and private TLS configuration. TV/DVR remains excluded. Remaining
enhancements include just-in-time HLS and further profiles, bitmap subtitle selection, HDR tone mapping, optional licensed
external metadata/cast providers, full Windows service/installer lifecycle,
casting/sync and real device acceptance.

| Domain | Required planned capability | Acceptance evidence |
|---|---|---|
| Windows lifecycle | Desktop/tray manager, installer, start/stop/status, optional startup and service, graceful shutdown, update/rollback | Real PC clean install and restart preserving settings |
| Local identity | First-admin bootstrap, local account management, password change/reset, revoke sessions, expiry, roles | Local/offline login succeeds; wrong passwords denied; other users isolated |
| Security | LAN-first, trusted HTTPS and same-origin client, rate limit, CSRF/origin policy, safe secret storage, explicit remote opt-in | Authz tests, path escape rejection, TLS/device smoke test |
| Catalog | Multiple media roots, movie/TV/music/photo/home-video library types, recursive scan, incremental changes, watchers, duplicate detection | Fixture hierarchy indexed with stable IDs; missing files handled; no accidental deletes |
| Metadata | Tags, ffprobe technical info, artwork/cast/episodes, matching, manual edits, poster caches, local NFO, optional licensed providers | Local metadata independent of internet, online providers configurable |
| Browse | Continue watching, recently added, library, search, filters, favorites, genres, collections, playlists | Per-user views and empty/errors; pagination |
| Direct play | MIME/content range, seek, progress, playback session IDs | Byte-range tests; actual H.264 MP4 seek and resume |
| Transcode | FFmpeg HLS/adaptive quality, remux/conversion, audio/subtitle selection, chapters, HDR tone mapping, hardware accelerators | CPU/GPU fixture playback, cancellation, cleanup, per-client cap |
| Family profiles | Restricted libraries, age/rating/pin restrictions, admin/family roles | Child cannot access forbidden item/API/stream |
| Music & photos | Artists/albums/tracks, queues/shuffle/repeat, artwork, slideshow | Real browser/iPhone playback and image navigation |
| Live TV/DVR | Excluded at owner request | Not in current scope |
| Offline | User-approved downloads, offline index, storage quota and removal | Test Safari storage and OS background limitations |
| Device/session | Multiple clients, active playback, remote controls, optional synchronized playback/casting | Multi-device test and explicit browser capabilities |
| Admin | Library/user editing, activity, transcode jobs, resource health, diagnostics, backups and restore, notifications | Restore fixture DB, admin authorization and private log controls |
| Remote | Optional VPN or domain/HTTPS setup, no default external exposure | Authenticated encrypted connection without cloud account |
| PWA | Independent installable same-origin client | Browser CI and physical iPhone acceptance |
| Maintenance | Windows/Linux builds, automated unit/integration tests, dependency lock/audit, release artifacts | CI plus physical Windows+iPhone acceptance |

Commercial licensed streaming catalogs, DRM circumvention and provider-paid content
are not automatically included. Use media the owner has rights to stream; native
casting, notifications, background and offline features must be evaluated on iOS
rather than promised.

## Milestones

1. Original Rust service and real integration test: CLI bootstrap, local login,
   scanner, catalog, authenticated direct byte-range playback, user progress.
2. Rust modularization, admin browser UI and library/user management;
   Windows release build and one-click local setup, real PC test.
3. FFmpeg probing and playback policy engine/HLS; metadata, watch state, search.
4. Separate iOS PWA repo; same-origin HTTPS and local auth; playback acceptance.
5. Family permissions, playlists/collections, audio/photos, offline,
   casting, monitoring, backup and optional encrypted remote access (TV/DVR excluded).
6. Feature-by-feature parity validation. Only claim completed capabilities with
   actual test evidence.
