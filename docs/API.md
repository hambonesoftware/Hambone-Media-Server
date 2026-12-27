# API v1 — local Rust server

Base URL for this version: `http://127.0.0.1:8096`. The server accepts loopback
connections only. Use the returned 43-character session token as an
`Authorization: Bearer …` header for API clients. The same-origin local web UI
receives a host-only HttpOnly SameSite=Strict cookie; mutating cookie-authenticated
requests must supply the matching browser Origin. Login response includes the
token for CLI/API interoperability; the UI never stores it. Do not log tokens.
Cookie Secure and TLS are required before moving beyond local HTTP loopback.

| Method | Path | Authentication | Body / response |
|---|---|---|---|
| GET | /api/health | None | name, version, api |
| POST | /api/auth/login | None | username, password → token, expires_at, user; cookie |
| GET | /api/auth/me | User | id, username, admin |
| POST | /api/auth/logout | User | 204; revoke session, expire cookie |
| POST | /api/admin/scan | Admin | configured media root only → media_count |
| GET | /api/media?limit=50&offset=0 | User | items, limit, offset, total; media IDs, title, size, content_type |
| GET/HEAD | /api/media/{id}/stream | User | 200 or single Range 206 with content type, length and range; 416 invalid |
| GET | /api/media/{id}/progress | User | position_ms, duration_ms (nullable), completed |
| PUT | /api/media/{id}/progress | User | validate and persist those fields for session's user only |

MVP users share one configured media root. Local admin creates accounts via CLI.
The indexed media root is never accepted from HTTP. No URL query-string token
authorization, no remote media URLs, no cross-origin credentials. Media
supported by the browser may be played directly using same-origin cookie auth.
Future separately hosted iOS PWA must use a trusted same-origin HTTPS
deployment, not public GitHub Pages fetching insecure LAN HTTP, and should
reuse versioned APIs rather than reimplement auth or database functions.

Use solid client capability negotiation before FFmpeg transcode/HLS; unsupported
codec handling is explicitly future work.
