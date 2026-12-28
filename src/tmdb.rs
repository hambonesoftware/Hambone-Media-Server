//! Explicitly enabled, read-only TMDB movie metadata. No generic URL fetcher.
use super::*;
use std::{
    io::{Read, Write},
    time::Duration,
};
use zeroize::Zeroizing;

const ATTRIBUTION: &str =
    "This product uses the TMDB API but is not endorsed or certified by TMDB.";
const MAX_JSON: usize = 1024 * 1024;
const MAX_IMAGE: usize = 2 * 1024 * 1024;
const CACHE_LIMIT: i64 = 64 * 1024 * 1024;
const TOKEN_FILE: &str = "tmdb-read-token";
const MAX_BATCH: usize = 10;
#[derive(Clone)]
pub struct Provider {
    file: Option<PathBuf>,
    token: Arc<Mutex<Option<Zeroizing<String>>>>,
    gate: Arc<Semaphore>,
    #[cfg(test)]
    fixture: bool,
}
impl Provider {
    pub fn disabled() -> Self {
        Self {
            file: None,
            token: Arc::new(Mutex::new(None)),
            gate: Arc::new(Semaphore::new(1)),
            #[cfg(test)]
            fixture: false,
        }
    }
    pub fn load(data: &Path) -> anyhow::Result<Self> {
        let mut p = Self::disabled();
        let file = data.join(TOKEN_FILE);
        // A missing/malformed optional credential must not prevent local
        // playback. Fail closed and let an admin replace it from settings.
        let loaded = (|| -> anyhow::Result<Zeroizing<String>> {
            let m = std::fs::symlink_metadata(&file)?;
            if !m.is_file() || m.file_type().is_symlink() || m.len() > 4096 {
                bail!("Invalid TMDB credential file");
            }
            let mut raw = Zeroizing::new(String::new());
            std::fs::File::open(&file)?
                .take(4097)
                .read_to_string(&mut raw)?;
            if !valid_token(&raw) {
                bail!("Invalid TMDB credential format");
            }
            Ok(raw)
        })();
        if let Ok(raw) = loaded {
            *p.token
                .lock()
                .map_err(|_| anyhow!("Metadata state unavailable"))? = Some(raw);
        }
        p.file = Some(file);
        Ok(p)
    }
    fn permit(&self) -> ApiResult<tokio::sync::OwnedSemaphorePermit> {
        self.gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| ApiError::busy())
    }
    fn token(&self) -> ApiResult<Zeroizing<String>> {
        self.token
            .lock()
            .map_err(|_| ApiError::internal())?
            .clone()
            .ok_or_else(|| {
                ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "TMDB provider is disabled; configure and opt in first",
                )
            })
    }
    fn enabled(&self) -> bool {
        self.token.lock().is_ok_and(|v| v.is_some())
    }
    fn configure(&self, enabled: bool, token: Option<Zeroizing<String>>) -> ApiResult<()> {
        let _permit = self.permit()?;
        let path = self.file.as_ref().ok_or_else(ApiError::internal)?;
        if enabled {
            let value = match token {
                Some(t) if valid_token(&t) => t,
                Some(_) => return Err(ApiError::bad("Use a valid TMDB API Read Access Token")),
                None => self.token()?,
            };
            let mut tmp =
                tempfile::NamedTempFile::new_in(path.parent().ok_or_else(ApiError::internal)?)
                    .map_err(|_| ApiError::internal())?;
            tmp.write_all(value.as_bytes())
                .map_err(|_| ApiError::internal())?;
            tmp.as_file().sync_all().map_err(|_| ApiError::internal())?;
            tmp.persist(path).map_err(|_| ApiError::internal())?;
            *self.token.lock().map_err(|_| ApiError::internal())? = Some(value);
        } else {
            match std::fs::remove_file(path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err(ApiError::internal()),
            }
            *self.token.lock().map_err(|_| ApiError::internal())? = None;
        }
        Ok(())
    }
}
fn valid_token(v: &str) -> bool {
    (16..=4096).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}
pub fn migrate(c: &Connection) -> anyhow::Result<()> {
    c.execute_batch("CREATE TABLE IF NOT EXISTS tmdb_matches(media_id INTEGER PRIMARY KEY REFERENCES media(id) ON DELETE CASCADE,tmdb_id INTEGER NOT NULL,kind TEXT NOT NULL DEFAULT 'movie',source_title TEXT NOT NULL,source_size INTEGER NOT NULL,value TEXT NOT NULL,method TEXT NOT NULL,matched_at INTEGER NOT NULL,poster BLOB,poster_mime TEXT,backdrop BLOB,backdrop_mime TEXT); CREATE TABLE IF NOT EXISTS tmdb_attempts(media_id INTEGER PRIMARY KEY REFERENCES media(id) ON DELETE CASCADE,source_title TEXT NOT NULL,source_size INTEGER NOT NULL,status TEXT NOT NULL,attempted_at INTEGER NOT NULL);")?;
    let mut stmt = c.prepare("PRAGMA table_info(tmdb_matches)")?;
    let cols = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    if !cols.iter().any(|c| c == "kind") {
        c.execute_batch("ALTER TABLE tmdb_matches ADD COLUMN kind TEXT NOT NULL DEFAULT 'movie';")?;
    }
    Ok(())
}
async fn admin(state: &AppState, headers: &HeaderMap) -> ApiResult<User> {
    let u = authenticated(state, headers).await?;
    if !u.admin {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Administrator required",
        ));
    }
    Ok(u)
}
fn status(provider: &Provider) -> serde_json::Value {
    serde_json::json!({"enabled":provider.enabled(),"configured":provider.enabled(),"provider":"TMDB","attribution":ATTRIBUTION})
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderConfig {
    enabled: bool,
    token: Option<String>,
}
pub async fn provider_status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<serde_json::Value>> {
    admin(&state, &headers).await?;
    Ok(Json(status(&state.tmdb)))
}
pub async fn provider_config(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<ProviderConfig>,
) -> ApiResult<Json<serde_json::Value>> {
    let token = input.token.map(Zeroizing::new);
    admin(&state, &headers).await?;
    state.tmdb.configure(input.enabled, token)?;
    Ok(Json(status(&state.tmdb)))
}
#[derive(Debug, Clone)]
struct Source {
    id: i64,
    title: String,
    size: i64,
    extension: String,
    kind: String,
    local: bool,
    matched: bool,
}
async fn source(state: &AppState, id: i64) -> ApiResult<Source> {
    db(state,move|c|c.query_row("SELECT m.id,m.title,m.size,COALESCE(m.file_path,m.rel_path),l.kind,EXISTS(SELECT 1 FROM metadata md WHERE md.media_id=m.id),EXISTS(SELECT 1 FROM tmdb_matches t WHERE t.media_id=m.id AND t.source_title=m.title AND t.source_size=m.size) FROM media m JOIN libraries l ON m.library_id=l.id WHERE m.id=?1 AND m.present=1",[id],|r|{
        let p:String=r.get(3)?;
        Ok(Source{id:r.get(0)?,title:r.get(1)?,size:r.get(2)?,extension:media_mime(Path::new(&p)).unwrap_or("").to_owned(),kind:r.get(4)?,local:r.get(5)?,matched:r.get(6)?})
    }).optional()?.ok_or_else(ApiError::not_found)).await
}
fn eligible(s: &Source) -> bool {
    s.extension.starts_with("video/")
        && query_title(&s.title).is_some_and(|q| {
            if q.kind == "tv" {
                matches!(s.kind.as_str(), "tv" | "mixed")
            } else {
                matches!(s.kind.as_str(), "movies" | "mixed")
            }
        })
}
#[derive(Debug, Clone, Serialize)]
struct QueryTitle {
    title: String,
    year: Option<i64>,
    kind: &'static str,
    season: Option<i64>,
    episode: Option<i64>,
}
fn normalize(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
fn episode_id(token: &str) -> Option<(i64, i64)> {
    let token = token.to_ascii_lowercase();
    let (s, e) = token.strip_prefix('s')?.split_once('e')?;
    if !(1..=3).contains(&s.len())
        || !(1..=4).contains(&e.len())
        || !s.bytes().all(|b| b.is_ascii_digit())
        || !e.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let (s, e) = (s.parse::<i64>().ok()?, e.parse::<i64>().ok()?);
    ((0..=999).contains(&s) && (1..=9999).contains(&e)).then_some((s, e))
}
fn looks_episode(token: &str) -> bool {
    let t = token.to_ascii_lowercase();
    t.strip_prefix('s').is_some_and(|x| {
        x.as_bytes().first().is_some_and(|b| b.is_ascii_digit()) && x.contains('e')
    }) || t.split_once('x').is_some_and(|(s, e)| {
        !s.is_empty()
            && !e.is_empty()
            && s.bytes().all(|b| b.is_ascii_digit())
            && e.bytes().all(|b| b.is_ascii_digit())
    })
}
pub(crate) fn episode_group(stem: &str) -> Option<(String, Option<i64>, i64, i64)> {
    let q = query_title(stem)?;
    (q.kind == "tv").then_some((q.title, q.year, q.season?, q.episode?))
}
pub(crate) fn is_episode_title(stem: &str) -> bool {
    query_title(stem).is_some_and(|q| q.kind == "tv")
}
fn query_title(stem: &str) -> Option<QueryTitle> {
    let cleaned = normalize(stem);
    let tokens = cleaned.split_whitespace().collect::<Vec<_>>();
    let technical = |v: &str| {
        matches!(
            v.to_ascii_lowercase().as_str(),
            "1080p"
                | "720p"
                | "2160p"
                | "480p"
                | "4k"
                | "bluray"
                | "bdrip"
                | "webdl"
                | "webrip"
                | "x264"
                | "x265"
                | "h264"
                | "hevc"
                | "hdr"
                | "dvdrip"
                | "remux"
        )
    };
    let technical_end = tokens
        .iter()
        .position(|v| technical(v))
        .unwrap_or(tokens.len());
    let episode_tokens = tokens
        .iter()
        .enumerate()
        .filter(|(_, t)| looks_episode(t))
        .collect::<Vec<_>>();
    if episode_tokens.len() > 1 {
        return None;
    }
    let (kind, season, episode, end) = if let Some((i, t)) = episode_tokens.first() {
        let (s, e) = episode_id(t)?;
        if *i == 0 || *i >= technical_end {
            return None;
        }
        ("tv", Some(s), Some(e), *i)
    } else {
        ("movie", None, None, technical_end)
    };
    let year = tokens[..end].iter().enumerate().rev().find_map(|(i, v)| {
        let y = v.parse::<i64>().ok()?;
        (i > 0 && v.len() == 4 && (1880..=2100).contains(&y)).then_some((i, y))
    });
    let stop = year.map(|(i, _)| i).unwrap_or(end);
    let title = tokens[..stop].join(" ");
    if title.is_empty() || title.len() > 200 {
        return None;
    }
    Some(QueryTitle {
        title,
        year: year.map(|(_, y)| y),
        kind,
        season,
        episode,
    })
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Candidate {
    id: i64,
    title: String,
    #[serde(default)]
    year: Option<i64>,
    #[serde(default)]
    overview: String,
}
#[derive(Deserialize)]
struct RawCandidate {
    id: i64,
    #[serde(alias = "name")]
    title: String,
    #[serde(default, alias = "first_air_date")]
    release_date: String,
    #[serde(default)]
    overview: String,
    #[serde(default)]
    adult: bool,
}
#[derive(Deserialize)]
struct SearchResponse {
    results: Vec<RawCandidate>,
    total_pages: i64,
}
#[derive(Clone, Debug, Serialize)]
pub struct SearchResult {
    query: QueryTitle,
    title: String,
    year: Option<i64>,
    candidates: Vec<Candidate>,
    auto_candidate_id: Option<i64>,
}
fn year(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || b.iter()
            .enumerate()
            .any(|(i, x)| i != 4 && i != 7 && !x.is_ascii_digit())
    {
        return None;
    }
    let y = s.get(..4)?.parse::<i64>().ok()?;
    let m = s.get(5..7)?.parse::<u8>().ok()?;
    let d = s.get(8..10)?.parse::<u8>().ok()?;
    ((1880..=2200).contains(&y) && (1..=12).contains(&m) && (1..=31).contains(&d)).then_some(y)
}
fn clipped(s: &str, max: usize) -> String {
    let mut end = s.len().min(max);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}
fn exact(q: &QueryTitle, c: &Candidate) -> bool {
    q.year.is_some()
        && q.year == c.year
        && normalize(&q.title).to_lowercase() == normalize(&c.title).to_lowercase()
}
fn confident(q: &QueryTitle, candidates: &[Candidate], pages: i64) -> Option<i64> {
    if pages != 1 {
        return None;
    }
    let mut matched = candidates.iter().filter(|c| exact(q, c));
    let id = matched.next()?.id;
    matched.next().is_none().then_some(id)
}
fn network_error() -> ApiError {
    ApiError::new(
        StatusCode::BAD_GATEWAY,
        "TMDB request failed or exceeded limits",
    )
}
fn client() -> ApiResult<reqwest::Client> {
    reqwest::Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(8))
        .user_agent("HamboneMediaServer")
        .build()
        .map_err(|_| network_error())
}
async fn body(mut response: reqwest::Response, max: usize) -> ApiResult<Vec<u8>> {
    if !response.status().is_success() || response.content_length().is_some_and(|n| n > max as u64)
    {
        return Err(network_error());
    }
    let mut out = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| network_error())? {
        if out.len().saturating_add(chunk.len()) > max {
            return Err(network_error());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}
async fn json_response<T: serde::de::DeserializeOwned>(
    request: reqwest::RequestBuilder,
) -> ApiResult<T> {
    let resp = request.send().await.map_err(|_| network_error())?;
    if !resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(';').next() == Some("application/json"))
    {
        return Err(network_error());
    }
    serde_json::from_slice(&body(resp, MAX_JSON).await?).map_err(|_| network_error())
}
async fn search(state: &AppState, s: &Source) -> ApiResult<SearchResult> {
    if !eligible(s) {
        return Err(ApiError::bad(
            "Matching supports movies and strict SxxEyy episodes in matching or mixed libraries",
        ));
    }
    let q = query_title(&s.title)
        .ok_or_else(|| ApiError::bad("No safe movie title could be inferred from the filename"))?;
    let token = state.tmdb.token()?;
    #[cfg(test)]
    let fixture = state.tmdb.fixture;
    #[cfg(not(test))]
    let fixture = false;
    let raw: SearchResponse = if fixture {
        serde_json::from_value(serde_json::json!({"total_pages":1,"results":[{"id":17,"title":q.title,"release_date":format!("{}-01-01",q.year.unwrap_or(2001)),"overview":"Synthetic match","adult":false}]})).unwrap()
    } else {
        let request = client()?
            .get(if q.kind == "tv" {
                "https://api.themoviedb.org/3/search/tv"
            } else {
                "https://api.themoviedb.org/3/search/movie"
            })
            .bearer_auth(token.as_str())
            .query(&[
                ("query", q.title.as_str()),
                ("include_adult", "false"),
                ("language", "en-US"),
                ("page", "1"),
            ]);
        let request = if let Some(y) = q.year {
            request.query(&[(
                if q.kind == "tv" {
                    "first_air_date_year"
                } else {
                    "year"
                },
                y,
            )])
        } else {
            request
        };
        json_response(request).await?
    };
    let complete = raw.results.len() <= 20;
    let candidates = raw
        .results
        .into_iter()
        .filter(|c| c.id > 0 && !c.adult && !c.title.is_empty())
        .take(20)
        .map(|c| Candidate {
            id: c.id,
            title: clipped(&c.title, 200),
            year: year(&c.release_date),
            overview: clipped(&c.overview, 1024),
        })
        .collect::<Vec<_>>();
    // Require complete, non-truncated page before treating exact match as unique.
    let auto_candidate_id = confident(&q, &candidates, if complete { raw.total_pages } else { 2 });
    Ok(SearchResult {
        title: q.title.clone(),
        year: q.year,
        query: q,
        candidates,
        auto_candidate_id,
    })
}
#[derive(Deserialize, Default)]
struct Named {
    name: String,
}
#[derive(Deserialize, Default)]
struct Crew {
    name: String,
    job: String,
}
#[derive(Deserialize, Default)]
struct Credits {
    #[serde(default)]
    cast: Vec<Named>,
    #[serde(default)]
    crew: Vec<Crew>,
}
#[derive(Deserialize)]
struct Details {
    id: i64,
    #[serde(alias = "name")]
    title: String,
    #[serde(default)]
    adult: bool,
    #[serde(default, alias = "first_air_date")]
    release_date: String,
    #[serde(default)]
    overview: String,
    #[serde(default, alias = "original_name")]
    original_title: String,
    #[serde(default)]
    tagline: String,
    #[serde(default)]
    runtime: Option<i64>,
    #[serde(default)]
    genres: Vec<Named>,
    #[serde(default)]
    production_companies: Vec<Named>,
    #[serde(default)]
    credits: Credits,
    #[serde(default)]
    poster_path: Option<String>,
    #[serde(default)]
    backdrop_path: Option<String>,
}
#[derive(Deserialize)]
struct EpisodeDetails {
    id: i64,
    name: String,
    season_number: i64,
    episode_number: i64,
    #[serde(default)]
    air_date: String,
    #[serde(default)]
    overview: String,
    #[serde(default)]
    runtime: Option<i64>,
}
#[derive(Deserialize)]
struct Configuration {
    images: ImageConfig,
}
#[derive(Deserialize)]
struct ImageConfig {
    secure_base_url: String,
    poster_sizes: Vec<String>,
    backdrop_sizes: Vec<String>,
}
fn text_field(s: &str) -> Option<String> {
    let s = clipped(s.trim(), 4096);
    (!s.is_empty()).then_some(s)
}
fn image_path(path: &str) -> Option<&str> {
    let name = path.strip_prefix('/')?;
    if name.len() > 128 {
        return None;
    }
    let (stem, ext) = name.rsplit_once('.')?;
    (!stem.is_empty()
        && matches!(ext, "jpg" | "jpeg" | "png")
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
    .then_some(name)
}
async fn image(path: Option<String>, size: &str, fixture: bool) -> Option<(String, Vec<u8>)> {
    let path = path?;
    let name = image_path(&path)?;
    if !matches!(size, "w500" | "w780") {
        return None;
    }
    let (mime, bytes) = if fixture {
        (
            "image/jpeg".to_owned(),
            vec![0xff, 0xd8, 0xff, 0xc0, 0, 8, 8, 0, 1, 0, 1, 1],
        )
    } else {
        let response = client()
            .ok()?
            .get(format!("https://image.tmdb.org/t/p/{size}/{name}"))
            .send()
            .await
            .ok()?;
        let mime = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)?
            .to_str()
            .ok()?
            .split(';')
            .next()?
            .to_owned();
        if !matches!(mime.as_str(), "image/jpeg" | "image/png") {
            return None;
        }
        (mime, body(response, MAX_IMAGE).await.ok()?)
    };
    if sidecars::artwork_mime(Path::new(name), &bytes)? != mime {
        return None;
    }
    Some((mime, bytes))
}
async fn apply(state: &AppState, s: &Source, id: i64, method: &str) -> ApiResult<()> {
    let token = state.tmdb.token()?;
    #[cfg(test)]
    let fixture = state.tmdb.fixture;
    #[cfg(not(test))]
    let fixture = false;
    let q = query_title(&s.title).ok_or_else(|| ApiError::bad("Invalid movie title"))?;
    let details: Details = if fixture {
        serde_json::from_value(serde_json::json!({"id":id,"title":q.title,"release_date":format!("{}-01-01",q.year.unwrap_or(2001)),"overview":"Synthetic summary","poster_path":"/fixture.jpg","backdrop_path":"/fixture.jpg"})).unwrap()
    } else {
        json_response(
            client()?
                .get(format!("https://api.themoviedb.org/3/{}/{id}", q.kind))
                .bearer_auth(token.as_str())
                .query(&[("language", "en-US"), ("append_to_response", "credits")]),
        )
        .await?
    };
    if details.id != id || details.adult || details.title.trim().is_empty() {
        return Err(network_error());
    }
    if method == "auto"
        && !exact(
            &q,
            &Candidate {
                id: details.id,
                title: details.title.clone(),
                year: year(&details.release_date),
                overview: String::new(),
            },
        )
    {
        return Err(network_error());
    }
    let mut metadata = catalog::Metadata {
        title: text_field(&details.title),
        year: year(&details.release_date),
        summary: text_field(&details.overview),
        original_title: text_field(&details.original_title),
        tagline: text_field(&details.tagline),
        runtime_minutes: details.runtime.filter(|n| (1..=10080).contains(n)),
        genre: text_field(
            &details
                .genres
                .iter()
                .map(|n| n.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        ),
        studio: text_field(
            &details
                .production_companies
                .iter()
                .map(|n| n.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        ),
        director: text_field(
            &details
                .credits
                .crew
                .iter()
                .filter(|n| n.job == "Director")
                .map(|n| n.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        ),
        cast: text_field(
            &details
                .credits
                .cast
                .iter()
                .take(20)
                .map(|n| n.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        ),
        ..Default::default()
    };
    if q.kind == "tv" {
        let (season, episode) = (
            q.season.ok_or_else(ApiError::internal)?,
            q.episode.ok_or_else(ApiError::internal)?,
        );
        let info: EpisodeDetails = if fixture {
            serde_json::from_value(serde_json::json!({"id":111,"name":"Synthetic episode","season_number":season,"episode_number":episode,"air_date":"2020-02-02","overview":"Synthetic episode summary","runtime":45})).unwrap()
        } else {
            json_response(
                client()?
                    .get(format!(
                        "https://api.themoviedb.org/3/tv/{id}/season/{season}/episode/{episode}"
                    ))
                    .bearer_auth(token.as_str())
                    .query(&[("language", "en-US")]),
            )
            .await?
        };
        if info.id <= 0
            || info.season_number != season
            || info.episode_number != episode
            || info.name.trim().is_empty()
        {
            return Err(network_error());
        }
        metadata.series = text_field(&details.title);
        metadata.season = Some(season);
        metadata.episode = Some(episode);
        metadata.title = text_field(&info.name);
        metadata.summary = text_field(&info.overview);
        metadata.year = year(&info.air_date).or(metadata.year);
        metadata.runtime_minutes = info.runtime.filter(|n| (1..=10080).contains(n));
        metadata.original_title = None;
        metadata.tagline = None;
    }
    // Never infer/raise parental rating from provider popularity or uncertain certification.
    let config: Option<Configuration> = if fixture {
        Some(Configuration {
            images: ImageConfig {
                secure_base_url: "https://image.tmdb.org/t/p/".into(),
                poster_sizes: vec!["w500".into()],
                backdrop_sizes: vec!["w780".into()],
            },
        })
    } else {
        json_response(
            client()?
                .get("https://api.themoviedb.org/3/configuration")
                .bearer_auth(token.as_str()),
        )
        .await
        .ok()
    };
    let (mut poster, mut backdrop) = (None, None);
    if let Some(cfg) = config.filter(|c| c.images.secure_base_url == "https://image.tmdb.org/t/p/")
    {
        if cfg.images.poster_sizes.iter().any(|s| s == "w500") {
            poster = image(details.poster_path, "w500", fixture).await;
        }
        if cfg.images.backdrop_sizes.iter().any(|s| s == "w780") {
            backdrop = image(details.backdrop_path, "w780", fixture).await;
        }
    }
    let value = serde_json::to_string(&metadata).map_err(|_| ApiError::internal())?;
    let (pm, p) = poster
        .map(|(m, b)| (Some(m), Some(b)))
        .unwrap_or((None, None));
    let (bm, b) = backdrop
        .map(|(m, b)| (Some(m), Some(b)))
        .unwrap_or((None, None));
    let (media_id, source_title, source_size, method, kind) =
        (s.id, s.title.clone(), s.size, method.to_owned(), q.kind);
    db(state,move|c|{
        let tx=c.transaction()?;
        if tx.query_row("SELECT 1 FROM media WHERE id=?1 AND present=1 AND title=?2 AND size=?3",params![media_id,source_title,source_size],|r|r.get::<_,i64>(0)).optional()?.is_none(){return Err(ApiError::not_found());}
        tx.execute("INSERT INTO tmdb_matches(media_id,tmdb_id,source_title,source_size,value,method,matched_at,poster,poster_mime,backdrop,backdrop_mime,kind) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12) ON CONFLICT(media_id) DO UPDATE SET tmdb_id=excluded.tmdb_id,kind=excluded.kind,source_title=excluded.source_title,source_size=excluded.source_size,value=excluded.value,method=excluded.method,matched_at=excluded.matched_at,poster=excluded.poster,poster_mime=excluded.poster_mime,backdrop=excluded.backdrop,backdrop_mime=excluded.backdrop_mime",params![media_id,id,source_title,source_size,value,method,now(),p,pm,b,bm,kind])?;
        loop{
            let bytes:i64=tx.query_row("SELECT COALESCE(SUM(COALESCE(length(poster),0)+COALESCE(length(backdrop),0)),0) FROM tmdb_matches",[],|r|r.get(0))?;
            if bytes<=CACHE_LIMIT{break;}
            tx.execute("UPDATE tmdb_matches SET poster=NULL,poster_mime=NULL,backdrop=NULL,backdrop_mime=NULL WHERE media_id=(SELECT media_id FROM tmdb_matches WHERE poster IS NOT NULL OR backdrop IS NOT NULL ORDER BY matched_at,media_id LIMIT 1)",[])?;
        }
        tx.commit()?;Ok(())
    }).await
}
pub async fn search_item(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
) -> ApiResult<Json<SearchResult>> {
    admin(&state, &headers).await?;
    let _permit = state.tmdb.permit()?;
    Ok(Json(search(&state, &source(&state, id).await?).await?))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatchInput {
    tmdb_id: i64,
}
pub async fn match_item(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
    Json(input): Json<MatchInput>,
) -> ApiResult<StatusCode> {
    admin(&state, &headers).await?;
    let _permit = state.tmdb.permit()?;
    let s = source(&state, id).await?;
    let result = search(&state, &s).await?;
    if !result.candidates.iter().any(|c| c.id == input.tmdb_id) {
        return Err(ApiError::bad("Choose a returned TMDB candidate"));
    }
    apply(&state, &s, input.tmdb_id, "manual").await?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct AutoInput {
    media_ids: Option<Vec<i64>>,
    limit: Option<usize>,
}
pub async fn auto_match(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<AutoInput>,
) -> ApiResult<Json<serde_json::Value>> {
    admin(&state, &headers).await?;
    let _permit = state.tmdb.permit()?;
    state.tmdb.token()?;
    let limit = input.limit.unwrap_or_else(|| {
        input
            .media_ids
            .as_ref()
            .map(|v| v.len().max(1))
            .unwrap_or(5)
    });
    if !(1..=MAX_BATCH).contains(&limit)
        || input
            .media_ids
            .as_ref()
            .is_some_and(|ids| ids.len() > MAX_BATCH)
    {
        return Err(ApiError::bad("Match at most ten movies per batch"));
    }
    let default_batch = input.media_ids.is_none();
    let ids=match input.media_ids{Some(ids)=>ids,None=>db(&state,move|c|{
        let mut q=c.prepare("SELECT m.id FROM media m JOIN libraries l ON l.id=m.library_id WHERE m.present=1 AND l.kind IN('movies','tv','mixed') AND NOT EXISTS(SELECT 1 FROM metadata md WHERE md.media_id=m.id) AND NOT EXISTS(SELECT 1 FROM tmdb_matches t WHERE t.media_id=m.id AND t.source_title=m.title AND t.source_size=m.size) AND NOT EXISTS(SELECT 1 FROM tmdb_attempts a WHERE a.media_id=m.id AND a.source_title=m.title AND a.source_size=m.size AND a.attempted_at>?1) ORDER BY m.id LIMIT 200")?;
        let ids=q.query_map([now()-86400],|r|r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;Ok(ids)
    }).await?};
    let mut results = Vec::new();
    let mut attempts = 0;
    let mut skipped = 0;
    let mut provider_error = false;
    for id in ids {
        if attempts >= limit {
            break;
        }
        let item = match source(&state, id).await {
            Ok(s) => s,
            Err(_) => {
                if results.len() < MAX_BATCH {
                    results.push(serde_json::json!({"media_id":id,"status":"skipped"}));
                }
                continue;
            }
        };
        if !eligible(&item)
            || item.local
            || item.matched
            || query_title(&item.title).is_none_or(|q| q.year.is_none())
        {
            skipped += 1;
            if default_batch {
                record_attempt(&state, &item, "skipped").await?;
            }
            if results.len() < MAX_BATCH {
                results.push(serde_json::json!({"media_id":id,"status":"skipped"}));
            }
            continue;
        }
        attempts += 1;
        let search = match search(&state, &item).await {
            Ok(v) => v,
            Err(_) => {
                results.push(serde_json::json!({"media_id":id,"status":"provider_error"}));
                provider_error = true;
                break;
            }
        };
        if let Some(tmdb_id) = search.auto_candidate_id {
            if apply(&state, &item, tmdb_id, "auto").await.is_err() {
                results.push(serde_json::json!({"media_id":id,"status":"provider_error"}));
                provider_error = true;
                break;
            }
            results.push(serde_json::json!({"media_id":id,"status":"matched","tmdb_id":tmdb_id}));
        } else {
            let status = if search.candidates.is_empty() {
                "no_match"
            } else {
                "ambiguous"
            };
            record_attempt(&state, &item, status).await?;
            results.push(
                serde_json::json!({"media_id":id,"status":status,"candidates":search.candidates}),
            );
        }
    }
    let remaining = if default_batch {
        Some(db(&state,|c|Ok(c.query_row("SELECT count(*) FROM media m JOIN libraries l ON l.id=m.library_id WHERE m.present=1 AND l.kind IN('movies','tv','mixed') AND NOT EXISTS(SELECT 1 FROM metadata md WHERE md.media_id=m.id) AND NOT EXISTS(SELECT 1 FROM tmdb_matches t WHERE t.media_id=m.id AND t.source_title=m.title AND t.source_size=m.size) AND NOT EXISTS(SELECT 1 FROM tmdb_attempts a WHERE a.media_id=m.id AND a.source_title=m.title AND a.source_size=m.size AND a.attempted_at>?1)",[now()-86400],|r|r.get::<_,i64>(0))?)).await?)
    } else {
        None
    };
    Ok(Json(
        serde_json::json!({"results":results,"skipped_count":skipped,"attempted_count":attempts,"processed_count":attempts+skipped,"remaining":remaining,"has_more":remaining.is_some_and(|n|n>0),"provider_error":provider_error}),
    ))
}
async fn record_attempt(state: &AppState, item: &Source, status: &'static str) -> ApiResult<()> {
    let (id, title, size) = (item.id, item.title.clone(), item.size);
    db(state,move|c|{
        c.execute("INSERT INTO tmdb_attempts(media_id,source_title,source_size,status,attempted_at) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(media_id) DO UPDATE SET source_title=excluded.source_title,source_size=excluded.source_size,status=excluded.status,attempted_at=excluded.attempted_at",params![id,title,size,status,now()])?;
        Ok(())
    }).await
}
pub async fn cached_image(
    state: &AppState,
    uid: i64,
    id: i64,
    backdrop: bool,
) -> ApiResult<Response> {
    // Caller may have already checked local artwork: authorize again in DB before reading cached bytes.
    let image=db(state,move|c|{
        if !catalog::can_access(c,uid,id)?{return Err(ApiError::not_found());}
        let col=if backdrop{"t.backdrop,t.backdrop_mime"}else{"t.poster,t.poster_mime"};
        c.query_row(&format!("SELECT {col} FROM tmdb_matches t JOIN media m ON m.id=t.media_id WHERE m.id=?1 AND m.present=1 AND m.title=t.source_title AND m.size=t.source_size"),[id],|r|Ok((r.get::<_,Option<Vec<u8>>>(0)?,r.get::<_,Option<String>>(1)?))).optional()?.and_then(|(b,m)|Some((b?,m?))).ok_or_else(ApiError::not_found)
    }).await?;
    if !matches!(image.1.as_str(), "image/jpeg" | "image/png") || image.0.len() > MAX_IMAGE {
        return Err(ApiError::not_found());
    }
    Ok(([(header::CONTENT_TYPE, image.1)], image.0).into_response())
}
pub async fn logo() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "image/png")],
        include_bytes!("../web/vendor/tmdb-logo.png").as_slice(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalization_confidence_and_image_paths_are_strict() {
        let q = query_title("A.Movie.(2020).1080p.BluRay").unwrap();
        assert_eq!(q.title, "A Movie");
        assert_eq!(q.year, Some(2020));
        let c = Candidate {
            id: 1,
            title: "A Movie".into(),
            year: Some(2020),
            overview: String::new(),
        };
        assert_eq!(confident(&q, &[c.clone()], 1), Some(1));
        assert!(confident(&q, &[c.clone(), Candidate { id: 2, ..c.clone() }], 1).is_none());
        assert!(confident(&q, &[c.clone()], 2).is_none());
        assert!(confident(&query_title("A Movie").unwrap(), &[c], 1).is_none());
        let tv = query_title("Show.2020.S01E03.1080p").unwrap();
        assert_eq!(tv.kind, "tv");
        assert_eq!(tv.title, "Show");
        assert_eq!(tv.year, Some(2020));
        assert_eq!(tv.season, Some(1));
        assert_eq!(tv.episode, Some(3));
        assert!(query_title("Show.S01E03E04").is_none());
        assert!(query_title("Show.1x02").is_none());
        for bad in [
            "https://evil.invalid/a.jpg",
            "/../a.jpg",
            "/a/b.jpg",
            "/a%2fb.jpg",
            "/a.svg",
            "/a.jpg?x=1",
            "//a.jpg",
        ] {
            assert!(image_path(bad).is_none(), "{bad}");
        }
        assert_eq!(
            image_path("/official-image.jpg"),
            Some("official-image.jpg")
        );
    }
    async fn req(
        base: &str,
        method: reqwest::Method,
        path: &str,
        token: Option<&str>,
        json: Option<serde_json::Value>,
    ) -> (u16, Vec<u8>) {
        let mut request = reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .request(method, format!("{base}{path}"));
        if let Some(t) = token {
            request = request.bearer_auth(t);
        }
        if let Some(v) = json {
            request = request
                .header("Content-Type", "application/json")
                .body(v.to_string());
        }
        let r = request.send().await.unwrap();
        let status = r.status().as_u16();
        (status, r.bytes().await.unwrap().to_vec())
    }
    async fn login(base: &str, name: &str, password: &str) -> String {
        let (status, bytes) = req(
            base,
            reqwest::Method::POST,
            "/api/auth/login",
            None,
            Some(serde_json::json!({"username":name,"password":password})),
        )
        .await;
        assert_eq!(status, 200);
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string()
    }
    #[tokio::test]
    async fn real_http_mocked_provider_and_permission_boundaries() {
        use reqwest::Method;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("media");
        std::fs::create_dir(&root).unwrap();
        let data = temp.path().join("data");
        std::fs::write(root.join("Synthetic.Movie.2001.mp4"), b"fixture bytes").unwrap();
        std::fs::write(root.join("Local.2001.mp4"), b"local fixture").unwrap();
        std::fs::write(
            root.join("Local.2001.json"),
            br#"{"title":"Local priority","rating":"G"}"#,
        )
        .unwrap();
        std::fs::write(root.join("Ambiguous.mp4"), b"no year").unwrap();
        std::fs::write(root.join("Other.2002.mp4"), b"second exact").unwrap();
        std::fs::write(root.join("Series.2020.S01E02.mp4"), b"episode").unwrap();
        std::fs::write(root.join("NoYear.S02E04.mp4"), b"manual episode").unwrap();
        let mut conn = open_database(&data).unwrap();
        create_user(&mut conn, "admin", "fixture-admin-password", true).unwrap();
        create_user(&mut conn, "viewer", "fixture-viewer-password", false).unwrap();
        let mut state = crate::state(conn, root.canonicalize().unwrap()).unwrap();
        state.tmdb = Provider::load(&data).unwrap();
        state.tmdb.fixture = true;
        catalog::scan_all(&state).await.unwrap();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let base = format!("http://127.0.0.1:{port}");
        let policy =
            security::Security::new("127.0.0.1".parse().unwrap(), port, false, vec![]).unwrap();
        let app = crate::router_with_security(state.clone(), policy);
        let job = tokio::spawn(async move {
            axum::serve(
                listener,
                app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            )
            .await
            .unwrap();
        });
        let admin = login(&base, "admin", "fixture-admin-password").await;
        let viewer = login(&base, "viewer", "fixture-viewer-password").await;
        let cfg = "/api/admin/metadata/provider";
        let auto = "/api/admin/metadata/auto";
        assert_eq!(
            req(&base, Method::GET, cfg, Some(&viewer), None).await.0,
            403
        );
        assert_eq!(
            req(
                &base,
                Method::POST,
                auto,
                Some(&admin),
                Some(serde_json::json!({}))
            )
            .await
            .0,
            503
        );
        let (_, items) = req(&base, Method::GET, "/api/media", Some(&admin), None).await;
        let items: serde_json::Value = serde_json::from_slice(&items).unwrap();
        let id = items["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["title"] == "Synthetic.Movie.2001")
            .unwrap()["id"]
            .as_i64()
            .unwrap();
        let local = items["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["title"] == "Local priority")
            .unwrap()["id"]
            .as_i64()
            .unwrap();
        let ambiguous = items["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["title"] == "Ambiguous")
            .unwrap()["id"]
            .as_i64()
            .unwrap();
        let tv_id = items["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["title"] == "Series.2020.S01E02")
            .unwrap()["id"]
            .as_i64()
            .unwrap();
        let manual_tv_id = items["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["title"] == "NoYear.S02E04")
            .unwrap()["id"]
            .as_i64()
            .unwrap();
        let secret = "synthetic_fixture_token_never_real";
        let enable = serde_json::json!({"enabled":true,"token":secret});
        assert_eq!(
            req(&base, Method::PUT, cfg, Some(&viewer), Some(enable.clone()))
                .await
                .0,
            403
        );
        let (status, body) = req(&base, Method::PUT, cfg, Some(&admin), Some(enable)).await;
        assert_eq!(status, 200);
        assert!(!String::from_utf8_lossy(&body).contains(secret));
        assert_eq!(
            std::fs::read_to_string(data.join(TOKEN_FILE)).unwrap(),
            secret
        );
        let (status, body) = req(
            &base,
            Method::POST,
            auto,
            Some(&admin),
            Some(serde_json::json!({"media_ids":[id,local,ambiguous]})),
        )
        .await;
        assert_eq!(status, 200);
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["results"][0]["status"], "matched");
        assert_eq!(v["results"][1]["status"], "skipped");
        assert_eq!(v["results"][2]["status"], "skipped");
        let mut done = false;
        for _ in 0..6 {
            let (code, body) = req(
                &base,
                Method::POST,
                auto,
                Some(&admin),
                Some(serde_json::json!({"limit":1})),
            )
            .await;
            assert_eq!(code, 200);
            let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(value["provider_error"], false);
            if value["has_more"] == false {
                assert_eq!(value["remaining"], 0);
                done = true;
                break;
            }
            assert!(value["processed_count"].as_u64().unwrap() > 0);
        }
        assert!(done, "default batch progressed beyond no-year item");
        let (_, body) = req(
            &base,
            Method::GET,
            &format!("/api/media/{tv_id}"),
            Some(&admin),
            None,
        )
        .await;
        let tv: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(tv["tmdb_kind"], "tv");
        assert_eq!(tv["metadata"]["series"], "Series");
        assert_eq!(tv["metadata"]["season"], 1);
        assert_eq!(tv["metadata"]["episode"], 2);
        assert_eq!(tv["title"], "Synthetic episode");
        assert_eq!(tv["metadata"]["rating"], serde_json::Value::Null);
        let (_, body) = req(
            &base,
            Method::POST,
            &format!("/api/admin/media/{manual_tv_id}/metadata/search"),
            Some(&admin),
            None,
        )
        .await;
        let query: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(query["query"]["kind"], "tv");
        assert_eq!(query["query"]["season"], 2);
        assert_eq!(query["query"]["episode"], 4);
        assert_eq!(query["auto_candidate_id"], serde_json::Value::Null);
        assert_eq!(
            req(
                &base,
                Method::POST,
                &format!("/api/admin/media/{manual_tv_id}/metadata/match"),
                Some(&admin),
                Some(serde_json::json!({"tmdb_id":17}))
            )
            .await
            .0,
            204
        );
        let (_, body) = req(
            &base,
            Method::GET,
            &format!("/api/media/{manual_tv_id}"),
            Some(&admin),
            None,
        )
        .await;
        let tv: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(tv["metadata"]["episode"], 4);

        let path = format!("/api/media/{id}");
        let (_, body) = req(&base, Method::GET, &path, Some(&admin), None).await;
        let item: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(item["metadata_source"], "tmdb");
        assert_eq!(item["metadata"]["rating"], serde_json::Value::Null);
        for suffix in ["/artwork", "/backdrop"] {
            assert_eq!(
                req(
                    &base,
                    Method::GET,
                    &format!("{path}{suffix}"),
                    Some(&viewer),
                    None
                )
                .await
                .0,
                200
            );
        }
        let viewer_id = db(&state, |c| {
            Ok(
                c.query_row("SELECT id FROM users WHERE username='viewer'", [], |r| {
                    r.get::<_, i64>(0)
                })?,
            )
        })
        .await
        .unwrap();
        assert_eq!(
            req(
                &base,
                Method::PUT,
                &format!("/api/admin/users/{viewer_id}/access"),
                Some(&admin),
                Some(serde_json::json!({"restricted":true,"libraries":[1],"max_rating":4}))
            )
            .await
            .0,
            204
        );
        assert_eq!(
            req(
                &base,
                Method::GET,
                &format!("/api/media/{tv_id}/backdrop"),
                Some(&viewer),
                None
            )
            .await
            .0,
            404
        );
        for suffix in ["", "/artwork", "/backdrop"] {
            assert_eq!(
                req(
                    &base,
                    Method::GET,
                    &format!("{path}{suffix}"),
                    Some(&viewer),
                    None
                )
                .await
                .0,
                404
            );
        }
        // User-approved local metadata takes priority and is required to allow restricted users.
        assert_eq!(
            req(
                &base,
                Method::PUT,
                &format!("{path}/metadata"),
                Some(&admin),
                Some(serde_json::json!({"title":"Manual priority","rating":"G"}))
            )
            .await
            .0,
            204
        );
        assert_eq!(
            req(
                &base,
                Method::GET,
                &format!("{path}/artwork"),
                Some(&viewer),
                None
            )
            .await
            .0,
            200
        );
        let (_, body) = req(&base, Method::GET, &path, Some(&viewer), None).await;
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["metadata_source"], "manual");
        assert_eq!(v["title"], "Manual priority");
        let match_path = format!("/api/admin/media/{ambiguous}/metadata/match");
        assert_eq!(
            req(
                &base,
                Method::POST,
                &match_path,
                Some(&admin),
                Some(serde_json::json!({"tmdb_id":999}))
            )
            .await
            .0,
            400
        );
        assert_eq!(
            req(
                &base,
                Method::POST,
                &match_path,
                Some(&admin),
                Some(serde_json::json!({"tmdb_id":17}))
            )
            .await
            .0,
            204
        );
        assert_eq!(
            req(
                &base,
                Method::PUT,
                cfg,
                Some(&admin),
                Some(serde_json::json!({"enabled":false}))
            )
            .await
            .0,
            200
        );
        assert!(!data.join(TOKEN_FILE).exists());
        assert_eq!(
            req(
                &base,
                Method::POST,
                auto,
                Some(&admin),
                Some(serde_json::json!({}))
            )
            .await
            .0,
            503
        );
        job.abort();
    }
}
