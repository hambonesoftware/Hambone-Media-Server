# Optional TMDB metadata and artwork

Hambone uses the official TMDB developer API, not a website scraper.
For personal/noncommercial use, TMDB offers developer API access without
a fee subject to its terms and attribution requirements. See [TMDB FAQ](https://developer.themoviedb.org/docs/faq).
Obtain your own **API Read Access Token** from your TMDB account's API
settings ([official authentication documentation](https://developer.themoviedb.org/docs/authentication-application)).
No shared token is bundled. Never put a token into GitHub, an email, or a
public Pages site.

In the local server's administrator dashboard, enable the optional TMDB
provider and enter the read token. The server stores it only in a private
local file `tmdb-read-token` in its data directory (LocalAppData on the
standard HMS installation); it is not in SQLite backups, responses or
application logs. Protect that directory with your own OS account permissions.
Disabling removes the credential and stops future provider lookups.
Previously matched metadata and bounded artwork remain locally available.
No external queries occur on startup or ordinary filesystem scan.

After scanning media, choose **automatic match** or look up an individual
movie and approve a candidate. Search sends only a normalized media filename
title and optional four-digit year, not a filesystem path, account details,
library location or media bytes. TMDB inevitably sees the query and network
connection from the PC; use this only for movie libraries you are comfortable
matching. Automatic matching skips existing local metadata, already-matched
items, excluded file types and files without a recognizable year. Only a
unique exact normalized title **and year**, on a complete search result page,
is automatically accepted; the details response must agree. A manual
approval may choose a candidate from a fresh search. Strict single-episode filenames such as `Show Name (2020) S01E02.mp4` in TV or mixed libraries also match: search returns a series candidate, then the official episode endpoint verifies the exact season and episode. Automatic TV matching requires the unique exact series name and first-air year; filenames without the series year require manual approval. No multi-episode or alternate numbering is guessed. Music and personal-photo matching are not supported.

For sample naming use `Example Movie (2020).mp4` or `Example Series (2020) S01E02.mp4`. Each explicit batch
makes at most 10 movie/episode match attempts and scans up to 200 local candidate
rows. Unmatched/ambiguous/skipped results are deferred by the default
batch for 24 hours so the next batch can progress; the response reports processed/attempted counts, remaining candidates and provider errors. User-initiated repeated batches stop when remaining reaches zero, no progress occurs, or a provider error arrives. Explicitly selecting
the movie remains possible. No title is uploaded from a public client.

## Metadata, provenance, ratings

TMDB matches are stored separately with media identity, provider ID,
manual/automatic approval and date; **local JSON/NFO and administrator
manual edits take priority** over all provider fields. Remote title,
release year, overview, genre, studio, director, cast, runtime and
tagline are catalogue fallback fields only. Media files and sidecars are
never rewritten. The API exposes effective `metadata_source`,
`tmdb_id` and `tmdb_kind` for provenance. For TV, TMDB ID is the series ID; season/episode/title/summary are from the verified episode, with series poster/backdrop. Replacing the source with a different filename
or size invalidates its match.

The provider deliberately does not assign a parental rating. Restricted
accounts still need a recognized local/manual rating and library permission;
unknown or unverified movies remain inaccessible even at the highest tier.
Cached artwork and backdrop also recheck the same item permissions.

## Posters and backdrops

After approval, the server attempts poster and backdrop retrieval from
TMDB's HTTPS image CDN using validated relative image paths and sizes
confirmed by its configuration API. No arbitrary URLs, redirects, proxy,
SVG artwork or web-scraping requests; the token is used only for the official
JSON API, never the image CDN. Images must pass JPEG/PNG signature,
dimension and MIME checks, with a 2 MiB cap per image and 64 MiB logical
SQLite artwork-cache cap. Oldest cached images are removed when the cap is
exceeded (metadata stays); re-match manually to retrieve them again.
Network responses are bounded to 8 seconds per request and metadata
JSON to 1 MiB. Existing adjacent local poster images take precedence;
a failed artwork download does not invalidate the metadata match.

See official [movie search](https://developer.themoviedb.org/reference/search-movie),
[movie details](https://developer.themoviedb.org/reference/movie-details),
[TV search](https://developer.themoviedb.org/reference/search-tv),
[TV series details](https://developer.themoviedb.org/reference/tv-series-details),
[TV episode details](https://developer.themoviedb.org/reference/tv-episode-details),
[configuration](https://developer.themoviedb.org/reference/configuration-details),
and [images](https://developer.themoviedb.org/docs/image-basics).

This product uses the TMDB API but is not endorsed or certified by TMDB.
The approved logo is from [TMDB's logos and attribution page](https://www.themoviedb.org/about/logos-attribution).
Its official blue-short SVG is preserved unmodified in `web/vendor/tmdb-logo.svg`
(SHA-256: 8e7b30f73a4020692ccca9c88bafe5dcb6f8a62a4c6bc55cd9ba82bb2cd95f6c).
The same logo is rasterized with original colors/aspect in `tmdb-logo.png`
for safe offline same-origin display.

Tests run actual authenticated HTTP routes using a compile-test-only mocked
provider; no genuine token or live metadata API request is used. Online
provider configuration and real artwork availability require your own
explicit opt-in token.
