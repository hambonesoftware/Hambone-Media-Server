# Hambone Media Server product and acceptance scope

Original native Rust server (HTTP, catalog, SQLite, authentication, local
authorization, media identity, stream delivery, playback state). FFmpeg
and FFprobe are subordinate local codec tools. No Jellyfin, Emby or Plex
wrapper. Windows HMS.exe embeds the engine, tray and reviewed private
mobile PWA; the independent public Pages app is only a preview/launcher.

The flagship milestone prioritizes one integrated release with a consistent
design, full tests for supported behavior, and explicit limitations over
incremental end-user builds. The detailed machine-readable coverage and gap
list is [tests/flagship_features.json](../tests/flagship_features.json);
[FLAGSHIP-ACCEPTANCE.md](FLAGSHIP-ACCEPTANCE.md) describes the fail-closed gate.

| Domain | Intended supported scope |
|---|---|
| Windows | Portable one-executable tray; graphical first-run, native folder picker and typed libraries; optional sign-in startup; owned-child lifecycle; recoverable backup/restore; upgrade preserving settings |
| Identity | Local accounts, salted password hashes, revocable per-device sessions, administrator management, library restrictions, recognized rating tiers |
| Security | Loopback default; explicit local/private VPN interface HTTPS and exact trusted hostname/IP; rate limits; origin guards; bounded authorized file mapping; private cache policy |
| Catalog | Multiple non-overlapping roots; stable identities; periodic scans; search; types; grouped series/artist/album/photos/genres; pagination before filters, possible duplicate review |
| Metadata | JSON/NFO/manual priority, local photos/posters/backdrops/subtitle sidecars; opt-in official TMDB movie/strict episode matching, cache/manual ambiguity approval, no shared token |
| Browse | Cinematic responsive shelves, detail backdrops, continue/recent/favorites, private ordered collections and queues |
| Playback | Direct ranges/seek/resume, bounded progressive 720/1080p conversion, validated fixed-profile fast HLS and prepared adaptive HLS, audio/caption/chapter selection and truthful playback failure/recovery; capability-gated CPU progressive HDR→SDR |
| Music/photos | Artist/album and album folders, original playback, next/previous, shuffle/repeat, photo slideshow |
| Offline | Explicit administrator-opt-in original OS-managed download for unrestricted accounts; no hidden media cache, no recall of received copies |
| Admin | Aggregate health/resource counts, scan state, user and session controls, native private backups and validated restore |
| Mobile | Independent private same-origin PWA, local account, explicit HTTPS setup, public fictional preview only |
| Maintenance | Locked Windows/Linux builds, real hardware-independent media and browser tests, real Windows runner GUI, previous release DB upgrade, actual visual proof and fixture timing |

## Explicit scope and constraints

- Live TV/DVR and native sideloaded iOS IPA are excluded at the owner's request.
- Actual device AirPlay may be exposed through native browser capability,
  and a preconfigured trusted private overlay can reach the HTTPS server;
  no public relay, router forwarding, installation of a VPN or proprietary
  receiver protocol is bundled. Physical receiver and overlay tests are
  device acceptance, not automated simulations.
- OS-managed original-file download is not DRM or an encrypted in-app
  offline vault. No hidden downloads; old copies cannot be remotely revoked.
- Physical GPU/phone/real Windows PC and live TMDB credentials require actual
  equipment or owner opt-in. Advertise only profiles verified in their
  actual context. Synthetic PQ/HLG CPU SDR conversion is verified on a fixed filter chain; it is not a guarantee of physical display colorimetry, GPU/HLS tone mapping or bitmap rendering.
- Media files and credentials remain private, no personal media in tests;
  use only licensed/authorized media and metadata.
- No separate installer, resident Windows service, or cloud account is
  required for the portable GUI workflow.

Treat these as concrete scope boundaries and never as proof of complete
Plex/Emby feature parity. Close actual required product gaps with real
tests before shipping the flagship release.
