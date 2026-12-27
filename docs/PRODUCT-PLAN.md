# Product plan: Hambone media platform

## Goal

A PC-hosted, family-oriented media server and an independently developed iPhone/iPad PWA. Local account creation and authentication are essential; no mandatory third-party identity, subscription, or public exposure. Free open-source components and content the household is authorized to access. This is feature-parity engineering, not an assertion of current parity.

## Architecture

- **Engine:** independent upstream [Jellyfin server](https://github.com/jellyfin/jellyfin) installed by the user from the official Windows distribution. It supplies the database, media indexing, metadata, library/user permissions, playback, FFmpeg transcoding, subtitles, artwork, and session API. Jellyfin is GPL-2.0; retain its notices if distributing or modifying it. This repository does not redistribute its binaries or source.
- **Windows manager:** own app providing setup status, local server launch/management, official installer access, and a link to the engine's existing administration UI. No credentials in the manager. Auto-start and updates should use supported Windows tray/service mechanisms, with explicit administrator consent. Media folders default to read-only.
- **Client repository (next phase):** separately build the original Hambone PWA and use the engine API. The client should support saved server profiles, on-server local login, browse, play, search, user settings, watch state and device-friendly controls. Use the engine's documented API and pinned upstream OpenAPI version.
- **Network boundary:** server default to trusted LAN, disable remote access and automatic router mapping at setup. Never expose this service directly from an unpatched host. GitHub Pages may distribute a demo shell, but an HTTPS public page cannot reliably connect to an insecure local HTTP API. Production PWA assets and API should be served from the same HTTPS origin on the PC or a trusted private VPN/proxy. Do not disable TLS checks or use wildcard credentialed CORS. No public-facing access until explicitly enabled and tested.
- **Identity:** create server-local administrator in setup; each family member gets separate local credentials, role, library restrictions, and watch state. No hardcoded accounts or passwords. API session tokens are issued on successful login and revoked on logout; design client for memory-only token or future same-origin HttpOnly session bridge. Never persist account passwords in browser or commit them.
- **Upgrades and backups:** keep upstream versions separately pinned/tested. Back up database/configuration locally; validate restore. Media files remain outside repository.

## Capability and acceptance matrix

Status key: **engine** means available in upstream Jellyfin subject to configuration; **planned** means our manager/client has not yet implemented or validated it. Engine capabilities are not evidence of our app's integration. Each feature requires real smoke/acceptance evidence.

| Domain | Scope | Foundation | Acceptance |
|---|---|---|---|
| Windows lifecycle | Interactive setup, health, open dashboard, start/stop, tray, startup, update, graceful shutdown | Engine tray; manager planned | Fresh Windows user install; restart preserves library; no surprise firewall/port changes |
| Local authentication | First admin, independent family accounts, password change/reset, logout/revocation, sessions | Engine | Offline LAN login and failed password; separate watch states; no central account |
| Permissions | Per-user libraries, admin capabilities, device policy, age/parental restrictions | Engine | Child account cannot access restricted media or admin endpoints |
| Library management | Movies, television, music, music videos, photos, home videos, collections, multiple folders, scan/refresh | Engine | Fixture libraries index; changes detected; no user-media deletion by default |
| Metadata | Artwork, cast, posters, seasons/episodes, matching/editing, sort, subtitle metadata, NFO | Engine | Local metadata works offline; online providers optional and configurable |
| Browse & discovery | Home, continue watching, recently added, favorites, search, genres, filters, collections | Engine API; PWA planned | Correct user scoping; loading/empty/error views |
| Playback | Direct play, direct stream, adaptive transcode, progress, seek, resume, bitrate, audio/subtitle tracks, chapters, autoplay | Engine; PWA planned | Test H.264 MP4 + MKV/HEVC transcode, subtitles, seek, resumption on iOS |
| Hardware transcode | Intel QSV, NVIDIA NVENC, AMD GPU support as hardware allows, HDR-to-SDR | Engine | Verify real PC GPU/driver and FFmpeg transcode logs; software fallback |
| Music | Artists/albums, tracks, queues, playlists, repeat/shuffle, background playback where browser permits | Engine; PWA planned | Queue advances; playback survives screen locking only if OS supports it |
| Photos | Personal photo albums, browsing/slideshow | Engine; PWA planned | Access restrictions and image navigation |
| Live TV/DVR | Supported tuner, licensed/authorized channel playlists, EPG, scheduling/recordings | Engine; requires hardware/guide | Tune/record a lawful source, server storage limits |
| Offline | Download eligible personal media, on-device index, remove/download management | PWA planned | Confirm iOS storage quota, background and offline limits; no caching private content by default |
| Multi-device | Active sessions, remote control, playback reporting, casting and SyncPlay | Engine; PWA planned | Test client capability; platform limitations documented |
| Remote access | Optional private VPN and validated HTTPS; optional managed domain later | Planned, opt-in | No default internet ports; verify authenticated encrypted remote playback |
| Administration | Users, libraries, transcode settings, live sessions, logs, backup/restoration, plugins | Engine dashboard; manager planned | Nonadmin denied; recovery verified on fixture |
| Accessibility | Responsive iPhone/iPad, focus/keyboard, VoiceOver labels, large touch targets, captions | PWA planned | Real Safari/iOS checks |
| Security | Local-only credentials, TLS, safe update, no media/secrets in git, no default remote exposure | Required throughout | Versioned test plan, user isolation/security tests before remote use |

## Boundaries

Paid/proprietary Plex content catalogues, commercial streaming services, DRM-protected media, provider subscriptions, and platform-specific native behaviors are not automatically reproduced by a self-hosted PWA. User-owned media streaming and legitimate tuner/guide/plugin integrations are in scope. For iOS offline files, background playback, casting, 4K/HDR and local network discovery, verify device/browser support rather than promising parity.

## Milestones

1. Windows engine installation and Hambone manager, local admin setup, fixture health and one library/player smoke test.
2. Dedicated client repository, secure same-origin connectivity, native-feeling responsive PWA, local account login/logout and library browsing.
3. Playback capability negotiation (direct/HLS transcoding), resume, subtitles, music, metadata and preferences.
4. Family permissions, TV/DVR, downloads, casting/device sessions, backups, optional secure remote access.
5. Feature audit against original scope, real Windows+iPhone acceptance testing and documented remaining OS/provider limitations.

## References

- [Jellyfin Windows installation](https://jellyfin.org/docs/general/installation/windows/)
- [Local users and permissions](https://jellyfin.org/docs/general/server/users/), [libraries](https://jellyfin.org/docs/general/server/libraries/)
- [Networking](https://jellyfin.org/docs/general/post-install/networking/), [reverse proxies](https://jellyfin.org/docs/general/post-install/networking/reverse-proxy/)
- [Transcoding](https://jellyfin.org/docs/general/server/transcoding/), [live TV](https://jellyfin.org/docs/general/server/live-tv/index.html), [backup and restore](https://jellyfin.org/docs/general/administration/backup-and-restore/)
- [Source and API documentation](https://github.com/jellyfin/jellyfin) (the installed server exposes Swagger at /api-docs/swagger/index.html).
