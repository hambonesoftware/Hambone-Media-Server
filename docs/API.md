# API v1 — Hambone native Rust server

Default `http://127.0.0.1:8096`, or an explicitly configured private HTTPS
address (see [secure LAN](SECURE-LAN.md)). Exact Host/port and Origin are
validated. Use 43-character opaque bearer tokens in Authorization, or the
same-origin host-only HttpOnly/SameSite=Strict cookie (Secure on HTTPS).
Cookie-based mutation requires exact Origin; no CORS or query tokens.
Avoid logging tokens and private data.

| Method | Path | Authorization | Payload/result |
|---|---|---|---|
| GET | /api/health | None | name, version, api |
| POST | /api/auth/login | None | username,password → token,expires_at,user and cookie |
| GET | /api/auth/me | User | id,username,admin |
| POST | /api/auth/logout | User | 204; revoke token |
| GET | /api/auth/sessions | User | only own device session IDs, device label, created_at,last_seen,expires_at,current; no token hashes |
| DELETE | /api/auth/sessions/{id} | Owner | revoke one own session |
| GET | /api/admin/scan/status | Admin | running, found (files seen so far), last_started, last_finished, last_count, last_error |
| GET | /api/media/{id}/subtitles | Authorized user | available local caption track IDs/labels/languages |
| GET | /api/media/{id}/subtitles/{track_id} | Authorized user | sanitized WebVTT; optional start_ms offset |
| GET | /api/media/{id}/embedded-subtitles | Authorized user | configured FFmpeg/FFprobe text track list |
| GET | /api/media/{id}/embedded-subtitles/{index} | Authorized user | bounded text track conversion to safe WebVTT; optional start_ms |
| GET | /api/media/{id}/artwork | Authorized user | bounded JPEG/PNG/WebP poster; 404 if absent |
| GET | /api/hls/capabilities | User | prepared HLS profiles and limits |
| POST | /api/media/{id}/hls | Authorized user | optional start_ms → 202 job_id,state |
| GET | /api/hls/{id} | Job owner with current media access | job state, master_url when ready |
| DELETE | /api/hls/{id} | Job owner | cancel and expire job (even if media permission removed) |
| GET/HEAD | /api/hls/{id}/master.m3u8 | Job owner with current media access | validated master |
| GET/HEAD | /api/hls/{id}/{profile}/{file} | Same as master | validated low/high playlist or named TS segment |
| POST | /api/auth/password | User | current_password,new_password → 204; revoke all sessions |
| GET | /api/admin/users | Admin | account and library grant summaries |
| POST | /api/admin/users | Admin | username,password,admin → 201 |
| PUT | /api/admin/users/{id}/access | Admin | restricted,libraries (IDs); cannot restrict admins |
| POST | /api/admin/users/{id}/revoke | Admin | 204; revoke all sessions |
| GET | /api/admin/diagnostics | Admin | media,library,account,active-session counts |
| POST | /api/admin/scan | Admin | scan fixed local roots → media_count |
| GET | /api/libraries | User | permitted id,name,kind, never paths |
| GET | /api/media?limit=50&offset=0 | User | items/total/limit/offset; optional q,library,view (favorites,continue,recent) |
| GET | /api/media/{id} | Authorized user | item id,title,size,content_type,library_id,metadata,favorite |
| PUT | /api/media/{id}/metadata | Admin | optional title,year,genre,summary,rating,series,season,episode,artist,album; 204 |
| PUT | /api/media/{id}/favorite | Authorized user | favorite bool → 204 |
| GET/HEAD | /api/media/{id}/stream | Authorized user | full 200, Range 206/416; media bytes |
| GET | /api/media/{id}/probe | Authorized user | selected FFprobe format/track/chapter fields; 503 if unavailable |
| GET | /api/transcode/capabilities | User | configured,profile,heights,limits,seekable |
| GET/HEAD | /api/media/{id}/transcode?start_ms=0&height=1080 | Authorized user | fMP4 H.264/AAC; 429 busy; 422 encoder error; 503 unconfigured |
| GET | /api/media/{id}/progress | Authorized user | position_ms,duration_ms (nullable),completed |
| PUT | /api/media/{id}/progress | Authorized user | persist per account |
| GET | /api/collections | User | own id,name,media_ids filtered by access |
| POST | /api/collections | User | name,media_ids; create/replace same-name ordered collection |
| DELETE | /api/collections/{id} | Owner | remove collection, not media |

Restriction changes apply to new API/stream requests. An already-open media
response may continue until disconnected; revocation prevents future requests.
FFmpeg/FFprobe binaries and local library roots can only be configured by the
local PC operator, never via HTTP. No arbitrary encoder arguments, remote file
URLs, or HTTP-supplied filesystem paths. API page limit 1–200; no private OS
paths in responses. A transcode stream is not byte-range seekable and must be
restarted with an offset; it can stop on timeout, output ceiling, or codec error.
HLS VOD uses three generated, validated renditions (360p/720p/1080p) with aligned
segments. It is prepared, not immediate or live. Client ABR switching is
player-dependent. Auth is checked for every playlist and segment. Temporary
job directories are private to the process; cancellation or inactivity
cleans them up, and cached or running jobs are capped at two. A crash could
leave temporary files to clean up under the OS temp directory.
Optional explicit hardware encoding applies to progressive MP4 only and is
tested at startup on the operator's PC. No HDR tone mapping, bitmap subtitles or audio-track
selection yet. Direct browser playback depends on browser
codec support. No iOS PWA is supplied in this release.

Progressive transcode `height` accepts only `720` (default) and `1080`; invalid values return HTTP 400. Dimensions are bounded to 1280×720 or 1920×1080 without enlarging smaller source images. CPU 1080p is Main profile level 4.0 and frame rate is capped at 30fps. `max_stream_bytes` is 5 GiB. HLS adds `fullhd/index.m3u8`, state `encoding_fullhd`, and a soft 9 GiB/job cache limit.

Selectable audio: `GET/HEAD /api/media/{id}/transcode?...&audio_stream=2` and `POST /api/media/{id}/hls` body `{"start_ms":0,"audio_stream":2}` accept an optional unsigned **absolute stream index** from the authenticated `/api/media/{id}/probe` response (`streams[].index` where `codec_type` is `audio`). Explicit choices need configured FFprobe; missing/non-audio indices return 400. Omitted selection preserves first audio track if present. HLS job responses identify the selection; jobs have unique isolated caches. The dashboard labels tracks from source title/language/codec/channels. Choose a track before conversion or adaptive preparation; switching a prepared HLS track requires stopping and preparing again. Direct play remains original and browser-dependent.

## Home rows

`GET /api/home` returns `{rows:[{show,sort,library?,genre?}],custom}` for the
signed-in account: always three rows, `custom:false` while they are the standard
ones. `PUT /api/home` with `{"rows":[…]}` saves three rows and `DELETE` restores
the standard ones. `show` is `all`, `continue`, `movies`, `shows`, `music`,
`photos`, `favorites`, `library` (with a library id) or `genre` (with a group key
from `/api/groups?facet=genre`). `sort` is `newest`, `title`, `title-desc`,
`year` (newest release first), `year-old` or `random`.

## Posters and details (administrators)

`GET /api/admin/metadata/status` returns `{enabled,job,movies,shows,attention}`.
`movies` and `shows` count `{total,done,attention,waiting}`; `job` holds
`{running,stopping,total,checked,matched,current,error,last_finished}`; and
`attention` lists up to 200 titles as `{id,title,reason}`. `POST
/api/admin/metadata/start` starts the background download, with `{"retry":true}`
to include titles that found no match before, and `POST
/api/admin/metadata/stop` stops it after the current title. Both return the same
status. `POST /api/admin/media/{id}/metadata/search` accepts an optional
`{"title","year"}` to search for something other than the file name.

## Grouped library navigation

`GET /api/groups?facet=series|artist|album|photo_album|genre|duplicates&limit=24&offset=0`
returns `{items:[{key,title,subtitle,count,artwork_id}],limit,offset,total}`.
Optional `q` searches group title/subtitle and `library` narrows to an authorized
library. The opaque lowercase hexadecimal key is generated from the group
identity; do not construct it client-side. Series use local metadata when
available, otherwise strict single-episode filenames; an explicit series
year in the filename distinguishes remakes. Unattributed audio remains in
clearly labelled unknown artist/album buckets. Photo groups expose only
the adjacent folder label and library name, never its full path. Identical
folder labels in separate locations remain separate groups. Genres split
comma, semicolon, or pipe-separated labels.

`GET /api/media?facet=<facet>&group=<key>&sort=episode&limit=50&offset=0`
returns ordinary media items filtered **before** count and pagination.
Supported sort values: `title`, `title-desc`, `newest`, `year`,
`episode` (season/episode order), `filename` (relative path order).
Optional existing q/kind/library/view filters still apply. Invalid facets,
keys or sort options return 400. Both the group index, visible group count,
representative artwork ID and member retrieval reapply current library and
parental rating authorization; a stale key cannot grant access. The optional duplicates facet only shows two or more currently visible candidate versions with matching title/year/type (episode number or artist/album where relevant); it does not claim identical bytes and never deletes files.

### Aggregate administration diagnostics

`GET /api/admin/diagnostics` is admin-only. Besides catalogue, account and
active-session counts, it reports `encoder_active`, `encoder_limit`,
`ffmpeg_configured`, `encoder`, `hls_preparing`, `hls_ready`, `hls_failed`,
`downloads_active` and `downloads_limit`. These are momentary aggregate
resource counts, not claims of physical GPU throughput or concurrent
direct-play viewers. No source paths, remote addresses, job tokens or
individual viewing details are exposed. An unopened Settings page should
not continuously poll the server.
