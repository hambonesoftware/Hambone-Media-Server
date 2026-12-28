# Local subtitles, artwork and NFO metadata

Hambone never fetches media attachments from network services. Put related files
beside the video or music in a configured, read-only indexed media library.
These additions use the same per-library access checks as the original media.
The API accepts existing media IDs and opaque subtitle track IDs, not paths
or URLs.

## Subtitles

For `My Movie.mp4`, examples include:

- `My Movie.srt`, `My Movie.vtt` (language undetermined)
- `My Movie.en.srt`, `My Movie.en-US.vtt`, `My Movie.ja.vtt`
- `My Movie.en.forced.srt`, `My Movie.en.sdh.vtt` (labels only; selection is client controlled)

The filename must match the exact, case-sensitive media basename and use
an optional simple BCP-47-like language tag. Supported UTF-8 SRT
and WebVTT tracks convert to plain WebVTT for native browser text tracks.
BOM and Windows line endings are supported. Input must contain ordered
timed cues; malformed, unsupported encoding or invalid times return 422.
Unsafe/nonessential style and region directives are dropped and cue markup
is escaped. Formatting and positioning are flattened. PGS/DVD bitmap and automatic
subtitle downloads are not supported. Standalone ASS/SSA sidecar parsing
is not supported. With trusted FFmpeg and FFprobe configured, embedded text
tracks (SubRip, ASS/SSA, WebVTT, MOV text) can be extracted to sanitized
WebVTT through `GET /api/media/{id}/embedded-subtitles` and
`GET /api/media/{id}/embedded-subtitles/{index}`. The stream must be a
supported text track advertised by FFprobe for the authorized media ID.
Extraction is bounded to 2 MiB/25 seconds/2 hours of media and shares the
encoder gate. No client-supplied FFmpeg args or arbitrary paths.

- `GET /api/media/{id}/subtitles` returns an array of `id,label,language,kind,url`;
  IDs are SHA-256 hashes of discovered sibling filenames (not filesystem paths).
  A valid media item without sidecars returns an empty array.
- `GET /api/media/{id}/subtitles/{track_id}` returns
  `text/vtt; charset=utf-8`, authorized anew per request.
  Missing items/tracks and restricted libraries return 404, unauthenticated
  requests 401, malformed subtitle data 422, expensive or excessive inputs
  413/429 as applicable.
- Limits: 4096 directory entries, 32 matching tracks, 2 MiB input per track,
  4 MiB converted output, 20,000 cues, 256 lines per block, eight concurrent
  sidecar requests. Symlink sidecars and other nonregular files are excluded.

Direct-play subtitle timing corresponds to the media timeline. Pass
`?start_ms=500` (0 through 24 hours) to either text-subtitle endpoint to
drop earlier cues and shift later cues to match an offset transcoded stream.

## Posters and album artwork

For `My Movie.mp4`, place `My Movie-poster.jpg`, `My Movie.poster.png`, or
`My Movie.webp` next to it. Hambone tries these basename patterns first,
then generic `poster`, `cover`, and `folder` images in that same directory.
Supported extensions are `.jpg`, `.jpeg`, `.png`, and `.webp` (lowercase
candidate naming; Windows filesystem case behaviour may differ).
Use per-media names for shared folders.

`GET /api/media/{id}/artwork` returns the first valid adjacent candidate
as JPEG, PNG, or static WebP. It checks format signatures and dimensions with
a cap of 8 MiB, 8192 pixels per side and 24 million pixels total. It does not
decode/re-encode the image; the client remains responsible for decoding.
SVG, arbitrary artwork URLs, and embedded album-art extraction are unsupported.
Absent, oversized, malformed or unsupported candidates are skipped; if none
remain the endpoint returns 404. No poster cache is written to disk.

## NFO metadata fallback

For `My Movie.mp4`, optionally place `My Movie.nfo`, UTF-8 XML with a
Kodi-style root such as `movie`, `episodedetails`, `tvshow`, `musicvideo`,
`album`, or `artist`. Direct plain fields supported include title, year (or
premiered year), genre, plot/outline, MPAA/certification, showtitle, season,
episode, artist, and album. Multiple genres and artists are joined.
Numeric critic ratings are not age classifications. URL-bearing artwork,
IDs, cast lists, nested fields, remote lookups, and scraper configuration are
not imported. Plain text is restricted to 4096 bytes per field.

Existing administrative edits always win; a valid existing basename JSON
sidecar wins over NFO, then a valid NFO is used; otherwise the original
filename supplies the title. Scanning imports metadata without changing files.
NFO input is capped at 64 KiB/2048 XML nodes. DTD, custom/external entity
resolution, namespaced XML, nonregular and symlink files are rejected.
There are no network calls or arbitrary XML resolvers.

Integration tests exercise authenticated subtitle/artwork routes, unauthenticated
and restricted denial, unrelated/symlink subtitle exclusion, parser sanitization
and malformed/oversized input, image signature/dimension checks, malicious NFO
DTD rejection, and actual scan metadata precedence. Real physical-client subtitle
rendering and poster appearance remain separate acceptance checks.

For photo catalogue cards, when no local cover is present, the artwork route can serve the original validated JPEG/PNG/WebP within its bounded image size and dimension limits. Larger or unsupported photos are still available via the authorized original stream; a card falls back rather than loading an unbounded image.
