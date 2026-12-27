# Local parental controls and metadata

For a non-admin account, select **Restrict libraries and content ratings** in
the administrator account panel, check allowable libraries and choose its
maximum content rating. Restricted accounts require both library permission
and a recognized rating. Unrestricted and administrator accounts retain
existing access. Existing restricted accounts default to tier 0.

| Tier | Accepted maximum |
|---|---|
| 0 | G, TV-Y, TV-G |
| 1 | PG, TV-PG, TV-Y7, TV-Y7-FV |
| 2 | PG-13, TV-14 |
| 3 | R, TV-MA |
| 4 | NC-17 |

Each tier includes lower tiers. Only exact US film/TV labels above (case and
outer spaces ignored) are recognized. Unrated, malformed, foreign, unknown,
numeric, NR and ambiguous ratings never pass restricted access, even tier 4.
A library without ratings must be manually reviewed/tagged before restricted
users can browse it. These are classification tiers, not age or suitability
guarantees; local administrators control the metadata.

GET admin accounts includes integer max_rating; PUT account access accepts
max_rating 0–4 (omission defaults to 0). Restricted access applies to
catalogue pages/search, details, all new stream and HLS asset requests,
subtitles/artwork/probe, progress/favorites and collection membership.
Already-open network responses cannot be recalled. No automatic external
rating lookups are performed.

NFO and manual metadata now include original_title, tagline, studio,
director, cast, and runtime_minutes (1–10080). NFO reads originaltitle,
tagline, studio, director, actor/name, and runtime; no nested URL fields are
imported. Existing valid JSON and manual metadata precedence is unchanged.
