# Hambone Media Server — original Rust engine

**No Jellyfin, Plex or Emby server dependency.** Hambone implements the core
media server in Rust: local accounts and revocable sessions, SQLite catalog,
administrator-only directory scans, authenticated HTTP byte-range streaming,
per-user playback progress, and a small embedded local web interface.
FFmpeg/ffprobe integration is planned for codecs, metadata and transcoding.

## Run on your PC (Windows)

A built Windows executable will be available from a successful
[Windows GitHub Actions build](https://github.com/hambonesoftware/Hambone-Media-Server/actions).
Download the Windows artifact, extract it into a folder you own, and open
PowerShell in that folder. When there is no compiled artifact yet, build from
source with the official [Rust installation](https://rustup.rs/), including any
required Windows C++ build tools:

```powershell
cargo build --locked --release
```

The resulting executable is `target\release\hambone-media-server.exe`.
Use a consistent private data folder for both commands. For a packaged executable:

```powershell
.\hambone-media-server.exe --data-dir "$env:LOCALAPPDATA\HamboneMediaServer" create-user --username admin --admin
.\hambone-media-server.exe --data-dir "$env:LOCALAPPDATA\HamboneMediaServer" serve --media-root "D:\Media"
```

From source you can replace `.\hambone-media-server.exe` with
`cargo run --` or `.\target\release\hambone-media-server.exe`.
Replace `D:\Media` with your actual media folder. Passwords are requested by a
hidden prompt, not command-line arguments. First account must be an admin.
Create normal family accounts with the same command without `--admin`.

Open **http://127.0.0.1:8096/** on the PC. Sign in, click Scan library, then select
an indexed supported video or audio file. Direct playback depends on the
browser's codec support. Stop with Ctrl+C in the server console.

**Loopback only.** This first release deliberately does not expose the service
to other devices. No firewall/router changes, cloud account or automatic
external access. LAN HTTPS and the separate client PWA are subsequent milestones.
Do not expose this build through a public reverse proxy.

## What is implemented

- Local Argon2id-hashed user passwords, random seven-day bearer sessions hashed
  at rest, local HttpOnly/SameSite session cookies, logout and expiry.
- Read-only recursive catalog scanning of an explicit media root; no media
  deletion and no client-provided filesystem paths. Supported catalog file
  extensions include common video and audio formats.
- Administrator-only scans; authenticated paginated catalog, direct GET/HEAD
  and single-byte-range streaming, per-account resume progress.
- Same-origin/loopback host checks, no-store responses; local management UI
  with sign-in, catalog, scan and compatible browser playback.
- SQLite data persists; the configured media root is pinned to the database.
  Use a distinct data directory for a different root. Give the server read-only
  OS access to media and private access to the database. The filesystem root must
  be trusted against concurrent hostile OS-level path changes.
- Every authenticated user can access the single indexed root in this MVP.
  Per-library family restrictions, multiple roots, password management UI,
  robust login rate limiting, HLS/transcoding and remote access are not yet
  implemented. This is not production-hardened.

See [full feature/acceptance roadmap](docs/PRODUCT-PLAN.md), [API v1](docs/API.md)
and [test notes](docs/TESTING.md). Windows CI and actual device tests are tracked
separately.

Do not commit media, private database files, user information, tokens, passwords,
local paths, certificates or logs to this public project. The earlier
proof-of-concept based on an existing media server was archived and is not part
of this Rust engine.
