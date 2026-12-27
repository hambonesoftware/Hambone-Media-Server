# Client API contract (planned PWA)

The separate client repository uses the installed Jellyfin server's public API, never a fixed administrator API key and never a Hambone cloud login. The supported server version must be pinned before development; consult its Swagger schema at `/api-docs/swagger/index.html`, [API reference](https://api.jellyfin.org/), and [official TypeScript SDK](https://github.com/jellyfin/jellyfin-sdk-typescript).

## Authentication and browsing

- Connection check: `GET /System/Info/Public`; validate server response and do not expose instance identifiers in telemetry.
- Local login: `POST /Users/AuthenticateByName` using an on-server account and the version-specific authorization header/device metadata. Follow local permission policy. Never keep credentials in code, logs, or persistent browser storage.
- Revoke session on logout via server session API. In-memory token for first implementation; a longer-lived production session requires same-origin backend-for-frontend using secure HttpOnly, SameSite cookies and CSRF checks. No admin token in the browser.
- Browse user-scoped views/items, image endpoints, favorites, played state and search. Validate API signatures against the installed version rather than hardcoding assumptions.
- Playback negotiation: `POST /Items/{id}/PlaybackInfo` with the actual iOS codec and bitrate profile. Respect chosen media source, direct play or remux or transcode URL; report playing, progress and stopped to the corresponding `/Sessions/Playing*` endpoints. Track playback session IDs and resume state. Do not send unknown-origin URLs or forward credentials to arbitrary hosts.

## Deployment

Host the built PWA as static assets at a controlled same-origin trusted HTTPS endpoint on the user's PC (or private VPN), alongside a reverse proxy to Jellyfin. GitHub Pages can show a fixture/demo but is not a secure generic bridge into a household HTTP service. No router mapping, automatic public access or broad credentialed CORS. Keep backend and proxy access logs free of authentication query strings; use no third-party trackers and no-referrer policy. Native iOS HLS sometimes needs server-generated URLs, so constrain to verified same-origin playback and avoid caching or logging tokens. Service worker caches only versioned app shell by default, not authenticated metadata or media. Explicit opt-in offline download requires storage/security tests.

## First acceptance test

On real Windows/IPhone, create a test-only local user and fixture library, verify invalid login rejected, valid login allowed without external accounts, unauthorized library absent, playback (direct and transcoded) works, seek/resume survives restart, and logout revokes access. Test Add to Home Screen and iOS background behavior separately. A desktop mock is not real-device proof.
