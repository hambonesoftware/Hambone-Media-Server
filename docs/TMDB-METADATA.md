# Optional TMDB metadata and artwork

Hambone uses the official TMDB developer API, not a website scraper.
For personal/noncommercial use, TMDB offers developer API access without
a fee subject to its terms and attribution requirements. See [TMDB FAQ](https://developer.themoviedb.org/docs/faq).
Obtain your own **API Read Access Token** from your TMDB account's API
settings ([official authentication documentation](https://developer.themoviedb.org/docs/authentication-application)).
No shared token is bundled. Never put a token into GitHub, an email, or a
public Pages site.

On the server's web page, open **You > Posters & details**, paste the token and
choose **Save key and download**. TMDB's older 32-character API key works too. The
server checks the key with TMDB first and says so if it is refused. The key is
stored only in a private local file, `tmdb-read-token`, in the data directory
(LocalAppData on the standard HMS installation); it is not in SQLite backups,
responses or application logs. Removing it stops future lookups and keeps the
metadata and artwork already downloaded.

## What happens then

Downloading runs on the server, starting when the key is saved and again after
every library scan, so the page can be closed. **Posters & details** shows live
how many movies and TV episodes are done, what is being downloaded, and which
titles need help. It can be stopped, and unmatched titles can be tried again.
Without a key the server never contacts TMDB.

A search sends only a title, a year and, for TV, season and episode numbers. It
never sends a file, path, account detail or library location. TMDB inevitably
sees the network connection from the PC.

Titles are read from the file name, then from the folder around it
(`Heat (1995)/movie.mkv`, `Show Name/Season 1/S01E02.mkv`), and local JSON/NFO
details take precedence over both. A title is accepted automatically only when
the name is the same apart from case, accents, spacing and punctuation, and:

- the year agrees, or is one year off when no exact year exists; or
- there is no year in the name and only one title fits, or one is clearly far
  better known than the others (ten times the votes, and at least 50).

Everything else is listed under **titles need your help**, with the reason and a
search box. Unmatched titles are tried again automatically after seven days.
Multi-episode files and alternate numbering are not guessed. Music and personal
photos are not looked up.

`Example Movie (2020).mp4` and `Example Series (2020) S01E02.mp4` match best.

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
TMDB's HTTPS image CDN using validated relative image paths. No arbitrary
URLs, redirects, proxy, SVG artwork or web scraping; the token is used only for
the official JSON API, never the image CDN. Images must pass JPEG/PNG signature,
dimension and MIME checks, with a 2 MiB cap per image and a 1 GiB logical SQLite
artwork cap. The oldest images are removed when the cap is exceeded (metadata
stays). Requests are bounded to 20 seconds and metadata JSON to 1 MiB. A request
that fails is retried three times. If TMDB or its image CDN stays unreachable the
download stops, says why, and carries on after the next scan, so a title is never
recorded as done with its poster missing. Local poster images take precedence.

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

Tests use a compile-test-only mocked provider and, in debug builds only, a
loopback stand-in for TMDB (`HAMBONE_TMDB_TEST_PORT`); no genuine token or live
metadata API request is used. Online
provider configuration and real artwork availability require your own
explicit opt-in token.
