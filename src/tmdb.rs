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
const CACHE_LIMIT: i64 = 1024 * 1024 * 1024;
const TOKEN_FILE: &str = "tmdb-read-token";
const MAX_BATCH: usize = 10;
/// Titles TMDB could not settle are left alone this long unless the administrator tries again.
const RETRY_AFTER: i64 = 7 * 86400;
const KEY_REJECTED: &str =
    "TMDB did not accept that key. Copy the API Read Access Token again from your TMDB API settings.";
const UNREACHABLE: &str =
    "TMDB could not be reached. Check this computer's internet connection, then try again.";
const NOT_IDENTIFIED: &str =
    "The file name does not say which movie or single episode this is. Rename it, or search for the title.";
#[derive(Clone)]
pub struct Provider {
    file: Option<PathBuf>,
    token: Arc<Mutex<Option<Zeroizing<String>>>>,
    gate: Arc<Semaphore>,
    job: Arc<Mutex<Job>>,
    /// Recent TMDB answers, so the episodes of one series do not repeat the same requests.
    recent: Arc<Mutex<std::collections::VecDeque<(String, Vec<u8>)>>>,
    #[cfg(test)]
    fixture: bool,
}
/// The background download, as shown on the artwork screen.
#[derive(Clone, Default, Serialize)]
struct Job {
    running: bool,
    stopping: bool,
    total: usize,
    checked: usize,
    matched: usize,
    current: Option<String>,
    error: Option<&'static str>,
    last_finished: Option<i64>,
}
impl Provider {
    pub fn disabled() -> Self {
        Self {
            file: None,
            token: Arc::new(Mutex::new(None)),
            gate: Arc::new(Semaphore::new(1)),
            job: Arc::default(),
            recent: Arc::default(),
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
    /// One lookup at a time. Waits for the title being downloaded instead of failing at once.
    async fn permit(&self) -> ApiResult<tokio::sync::OwnedSemaphorePermit> {
        tokio::time::timeout(Duration::from_secs(45), self.gate.clone().acquire_owned())
            .await
            .map_err(|_| ApiError::busy())?
            .map_err(|_| ApiError::busy())
    }
    fn is_fixture(&self) -> bool {
        #[cfg(test)]
        return self.fixture;
        #[cfg(not(test))]
        false
    }
    fn job(&self) -> Job {
        self.job.lock().map(|j| j.clone()).unwrap_or_default()
    }
    fn update(&self, change: impl FnOnce(&mut Job)) {
        if let Ok(mut job) = self.job.lock() {
            change(&mut job);
        }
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
    async fn configure(&self, enabled: bool, token: Option<Zeroizing<String>>) -> ApiResult<()> {
        if !enabled {
            self.update(|job| job.stopping = job.running);
        }
        let _permit = self.permit().await?;
        let path = self.file.as_ref().ok_or_else(ApiError::internal)?;
        if enabled {
            let value = match token {
                Some(t) if valid_token(&t) => t,
                Some(_) => return Err(ApiError::bad("Use a valid TMDB API Read Access Token")),
                None => self.token()?,
            };
            // Find out now, not halfway through a library, whether TMDB accepts the key.
            if !self.is_fixture() {
                fetch(
                    &value,
                    "/3/configuration",
                    &[],
                    "application/json",
                    MAX_JSON,
                )
                .await?;
            }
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
    // Earlier matching skipped most files without a year. Look at those titles again, once.
    if c.execute(
        "INSERT OR IGNORE INTO settings(key,value) VALUES('tmdb_matcher','2')",
        [],
    )? > 0
    {
        c.execute("DELETE FROM tmdb_attempts", [])?;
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
    state.tmdb.configure(input.enabled, token).await?;
    if input.enabled {
        after_scan(&state);
    }
    Ok(Json(status(&state.tmdb)))
}
#[derive(Debug, Clone)]
struct Source {
    id: i64,
    title: String,
    size: i64,
    matched: bool,
    /// What to look for, or nothing when the name does not identify one title.
    query: Option<QueryTitle>,
}
/// Local videos in libraries that hold movies or shows.
const CANDIDATES: &str = "FROM media m JOIN libraries l ON l.id=m.library_id LEFT JOIN metadata md ON md.media_id=m.id LEFT JOIN tmdb_matches t ON t.media_id=m.id AND t.source_title=m.title AND t.source_size=m.size LEFT JOIN tmdb_attempts a ON a.media_id=m.id AND a.source_title=m.title AND a.source_size=m.size WHERE m.present=1 AND l.kind IN('movies','tv','mixed')";
fn is_video(path: &str) -> bool {
    media_mime(Path::new(path)).is_some_and(|m| m.starts_with("video/"))
}
async fn source(state: &AppState, id: i64) -> ApiResult<Source> {
    db(state,move|c|c.query_row("SELECT m.id,m.title,m.size,COALESCE(m.file_path,m.rel_path),l.kind,md.value,EXISTS(SELECT 1 FROM tmdb_matches t WHERE t.media_id=m.id AND t.source_title=m.title AND t.source_size=m.size) FROM media m JOIN libraries l ON m.library_id=l.id LEFT JOIN metadata md ON md.media_id=m.id WHERE m.id=?1 AND m.present=1",[id],|r|{
        let path:String=r.get(3)?;let title:String=r.get(1)?;let library:String=r.get(4)?;
        let local=r.get::<_,Option<String>>(5)?.and_then(|v|serde_json::from_str::<catalog::Metadata>(&v).ok());
        let query=if is_video(&path){identify(&title,&path,local.as_ref())}else{None};
        let query=query.filter(|q|if q.kind=="tv"{matches!(library.as_str(),"tv"|"mixed")}else{matches!(library.as_str(),"movies"|"mixed")});
        Ok(Source{id:r.get(0)?,title,size:r.get(2)?,matched:r.get(6)?,query})
    }).optional()?.ok_or_else(ApiError::not_found)).await
}
/// Works out the title from the file name, then the folder around it, then any local details.
fn identify(stem: &str, path: &str, local: Option<&catalog::Metadata>) -> Option<QueryTitle> {
    let normal = path.replace('\\', "/");
    let mut folders = normal.rsplit('/').skip(1).filter(|f| !f.is_empty());
    let mut q = query_title(stem);
    if q.as_ref().is_some_and(|q| q.kind == "movie") {
        if let Some(folder) = folders
            .next()
            .and_then(query_title)
            .filter(|f| f.kind == "movie" && f.year.is_some())
        {
            let q = q.as_mut()?;
            let extra = normalize(stem).to_lowercase().split(' ').any(|t| {
                matches!(
                    t,
                    "trailer" | "teaser" | "sample" | "featurette" | "extras" | "deleted"
                )
            });
            let generic = matches!(title_key(&q.title).as_str(), "movie" | "video" | "film");
            if q.year.is_none()
                && !extra
                && (generic || title_key(&q.title).starts_with(&title_key(&folder.title)))
            {
                (q.title, q.year, q.whole) = (folder.title, folder.year, None);
            }
        }
    } else if let Some((season, episode)) = normalize(stem).split(' ').next().and_then(episode_id) {
        // Show Name (2020)/Season 1/S01E02.mkv
        let show = folders.find(|f| {
            let f = normalize(f).to_lowercase();
            !f.strip_prefix("season")
                .or_else(|| f.strip_prefix("series"))
                .is_some_and(|n| n.trim().bytes().all(|b| b.is_ascii_digit()))
                && f != "specials"
        })?;
        if normalize(stem).split(' ').skip(1).any(looks_episode) {
            return None;
        }
        let show = query_title(show).filter(|f| f.kind == "movie")?;
        q = Some(QueryTitle {
            kind: "tv",
            season: Some(season),
            episode: Some(episode),
            whole: None,
            ..show
        });
    }
    if let Some(m) = local {
        let name = if q.as_ref().is_some_and(|q| q.kind == "tv") {
            m.series.as_ref()
        } else {
            m.title.as_ref()
        };
        if let (Some(q), Some(name)) = (q.as_mut(), name) {
            q.title = clipped(name, 200);
            q.whole = None;
            if q.kind == "movie" {
                q.year = m.year.or(q.year);
            }
        }
    }
    q
}
#[derive(Debug, Clone, Serialize)]
struct QueryTitle {
    title: String,
    year: Option<i64>,
    kind: &'static str,
    season: Option<i64>,
    episode: Option<i64>,
    /// The name with its trailing number kept, for titles such as Wonder Woman 1984.
    #[serde(skip)]
    whole: Option<String>,
}
/// Letters and digits only, so punctuation, accents and spacing cannot hide a match.
fn title_key(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        match c {
            '&' => out.push_str("and"),
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' => out.push('a'),
            'ç' | 'ć' | 'č' => out.push('c'),
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ę' => out.push('e'),
            'ì' | 'í' | 'î' | 'ï' | 'ī' => out.push('i'),
            'ñ' | 'ń' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' => out.push('o'),
            'ù' | 'ú' | 'û' | 'ü' | 'ū' => out.push('u'),
            'š' | 'ś' => out.push('s'),
            'ž' | 'ź' | 'ż' => out.push('z'),
            'æ' => out.push_str("ae"),
            'œ' => out.push_str("oe"),
            'ß' => out.push_str("ss"),
            c if c.is_alphanumeric() => out.push(c),
            _ => {}
        }
    }
    out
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
                | "brrip"
                | "hdrip"
                | "hdtv"
                | "xvid"
                | "divx"
                | "uhd"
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
    let this_year = 1970 + now() / 31_556_952;
    let year = tokens[..end].iter().enumerate().rev().find_map(|(i, v)| {
        let y = v.parse::<i64>().ok()?;
        (i > 0 && v.len() == 4 && (1880..=this_year + 2).contains(&y)).then_some((i, y))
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
        whole: year
            .filter(|(i, _)| kind == "movie" && i + 1 == end)
            .map(|_| tokens[..end].join(" ")),
    })
}
/// TMDB sends null for some empty text fields.
fn text_or_null<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Candidate {
    id: i64,
    title: String,
    #[serde(default)]
    year: Option<i64>,
    #[serde(default)]
    overview: String,
    #[serde(skip)]
    original: String,
    #[serde(skip)]
    votes: i64,
}
#[derive(Deserialize)]
struct RawCandidate {
    id: i64,
    #[serde(alias = "name")]
    title: String,
    #[serde(default, alias = "first_air_date", deserialize_with = "text_or_null")]
    release_date: String,
    #[serde(default, deserialize_with = "text_or_null")]
    overview: String,
    #[serde(default)]
    adult: bool,
    #[serde(default, alias = "original_name", deserialize_with = "text_or_null")]
    original_title: String,
    #[serde(default)]
    vote_count: i64,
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
fn same_title(q: &QueryTitle, c: &Candidate) -> bool {
    let key = title_key(&q.title);
    !key.is_empty() && (key == title_key(&c.title) || key == title_key(&c.original))
}
/// The only candidate, or one so much better known than its namesakes that it is clearly meant.
fn clear_winner(mut found: Vec<&Candidate>) -> Option<&Candidate> {
    found.sort_by_key(|c| -c.votes);
    match found.as_slice() {
        [only] => Some(only),
        [top, next, ..] if top.votes >= 50 && top.votes >= next.votes * 10 => Some(top),
        _ => None,
    }
}
fn confident(q: &QueryTitle, candidates: &[Candidate], pages: i64) -> Option<i64> {
    let named = candidates.iter().filter(|c| same_title(q, c));
    if let Some(year) = q.year {
        // Release years often differ by one between countries and festivals.
        for distance in [0, 1] {
            let found = named
                .clone()
                .filter(|c| c.year.is_some_and(|y| (y - year).abs() == distance))
                .collect::<Vec<_>>();
            if !found.is_empty() {
                return clear_winner(found).map(|c| c.id);
            }
        }
        // Episode names often carry the year of the season, not of the series.
        if q.kind != "tv" {
            return None;
        }
    }
    clear_winner(named.collect())
        .filter(|c| pages == 1 || c.votes >= 50)
        .map(|c| c.id)
}
fn network_error() -> ApiError {
    ApiError::new(StatusCode::BAD_GATEWAY, UNREACHABLE)
}
/// A problem with one title. The next title is still worth trying.
fn title_error() -> ApiError {
    ApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "TMDB has no usable details for this title.",
    )
}
fn only_this_title(e: &ApiError) -> bool {
    matches!(
        e.status,
        StatusCode::UNPROCESSABLE_ENTITY | StatusCode::NOT_FOUND | StatusCode::BAD_REQUEST
    )
}
/// Debug builds can be pointed at a loopback stand-in so tests never call TMDB.
fn origin(official: &'static str) -> String {
    #[cfg(debug_assertions)]
    if let Ok(port) = std::env::var("HAMBONE_TMDB_TEST_PORT") {
        if let Ok(port) = port.parse::<u16>() {
            return format!("http://127.0.0.1:{port}");
        }
    }
    official.to_owned()
}
fn client() -> ApiResult<reqwest::Client> {
    static CLIENT: std::sync::OnceLock<Option<reqwest::Client>> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .https_only(!origin("https").starts_with("http://"))
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(8))
                .timeout(Duration::from_secs(20))
                .user_agent("HamboneMediaServer")
                .build()
                .ok()
        })
        .clone()
        .ok_or_else(network_error)
}
/// TMDB's older 32-character API key goes in the query; its Read Access Token in a header.
fn authorize(request: reqwest::RequestBuilder, token: &str) -> reqwest::RequestBuilder {
    if token.len() == 32 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        request.query(&[("api_key", token)])
    } else {
        request.bearer_auth(token)
    }
}
/// One API request, retried briefly when TMDB is busy or the connection drops.
async fn fetch(
    token: &str,
    path: &str,
    params: &[(&str, String)],
    mime: &str,
    max: usize,
) -> ApiResult<Vec<u8>> {
    let mut last = network_error();
    for attempt in 0..3u64 {
        let request = authorize(
            client()?.get(format!("{}{path}", origin("https://api.themoviedb.org"))),
            token,
        );
        let response = match request.query(params).send().await {
            Ok(r) => r,
            Err(_) => {
                tokio::time::sleep(Duration::from_secs(attempt + 1)).await;
                continue;
            }
        };
        let status = response.status();
        if status.as_u16() == 429 || status.is_server_error() {
            let wait = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
                .unwrap_or(attempt + 1);
            last = ApiError::new(
                StatusCode::BAD_GATEWAY,
                "TMDB is busy right now. Hambone will carry on after the next scan.",
            );
            tokio::time::sleep(Duration::from_secs(wait.min(10))).await;
            continue;
        }
        if matches!(status.as_u16(), 401 | 403) {
            return Err(ApiError::new(StatusCode::BAD_GATEWAY, KEY_REJECTED));
        }
        if !status.is_success() {
            return Err(title_error());
        }
        if response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_none_or(|v| v.split(';').next() != Some(mime))
        {
            return Err(network_error());
        }
        return body(response, max).await;
    }
    Err(last)
}
async fn api<T: serde::de::DeserializeOwned>(
    state: &AppState,
    path: &str,
    params: &[(&str, String)],
) -> ApiResult<T> {
    let key = format!("{path} {params:?}");
    let known = state.tmdb.recent.lock().ok().and_then(|recent| {
        recent
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.clone())
    });
    let bytes = match known {
        Some(bytes) => bytes,
        None => {
            let token = state.tmdb.token()?;
            let bytes = fetch(&token, path, params, "application/json", MAX_JSON).await?;
            remember(state, key, &bytes);
            bytes
        }
    };
    serde_json::from_slice(&bytes).map_err(|_| title_error())
}
fn remember(state: &AppState, key: String, bytes: &[u8]) {
    if let Ok(mut recent) = state.tmdb.recent.lock() {
        recent.push_back((key, bytes.to_vec()));
        while recent.len() > 8 {
            recent.pop_front();
        }
    }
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
async fn search(state: &AppState, q: &QueryTitle, by_year: bool) -> ApiResult<SearchResult> {
    let raw: SearchResponse = if state.tmdb.is_fixture() {
        serde_json::from_value(serde_json::json!({"total_pages":1,"results":[{"id":17,"title":q.title,"release_date":format!("{}-01-01",q.year.unwrap_or(2001)),"overview":"Synthetic match","adult":false}]})).unwrap()
    } else {
        let mut params = vec![
            ("query", q.title.clone()),
            ("include_adult", "false".into()),
            ("language", "en-US".into()),
            ("page", "1".into()),
        ];
        if let Some(y) = q.year.filter(|_| by_year) {
            let name = if q.kind == "tv" {
                "first_air_date_year"
            } else {
                "year"
            };
            params.push((name, y.to_string()));
        }
        api(state, &format!("/3/search/{}", q.kind), &params).await?
    };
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
            original: clipped(&c.original_title, 200),
            votes: c.vote_count.max(0),
        })
        .collect::<Vec<_>>();
    let auto_candidate_id = confident(q, &candidates, raw.total_pages);
    Ok(SearchResult {
        title: q.title.clone(),
        year: q.year,
        query: q.clone(),
        candidates,
        auto_candidate_id,
    })
}
/// Search the year given first, then without it, then with a number that belongs to the title.
async fn find(state: &AppState, q: &QueryTitle) -> ApiResult<SearchResult> {
    let mut best = search(state, q, true).await?;
    if best.auto_candidate_id.is_none() && q.year.is_some() {
        let wider = search(state, q, false).await?;
        if wider.auto_candidate_id.is_some() || best.candidates.is_empty() {
            best = wider;
        }
    }
    if let (None, Some(whole)) = (best.auto_candidate_id, &q.whole) {
        let q = QueryTitle {
            title: whole.clone(),
            year: None,
            whole: None,
            ..q.clone()
        };
        let other = search(state, &q, false).await?;
        if other.auto_candidate_id.is_some() || best.candidates.is_empty() {
            best = other;
        }
    }
    Ok(best)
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
    #[serde(default, alias = "first_air_date", deserialize_with = "text_or_null")]
    release_date: String,
    #[serde(default, deserialize_with = "text_or_null")]
    overview: String,
    #[serde(default, alias = "original_name", deserialize_with = "text_or_null")]
    original_title: String,
    #[serde(default, deserialize_with = "text_or_null")]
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
    #[serde(default, deserialize_with = "text_or_null")]
    air_date: String,
    #[serde(default, deserialize_with = "text_or_null")]
    overview: String,
    #[serde(default)]
    runtime: Option<i64>,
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
/// A picture that TMDB does not have is fine; one that failed to arrive is an error, so the
/// title is tried again later instead of staying without a poster.
async fn image(
    state: &AppState,
    path: Option<String>,
    size: &str,
) -> ApiResult<Option<(String, Vec<u8>)>> {
    let Some(name) = path.as_deref().and_then(image_path) else {
        return Ok(None);
    };
    let checked = |bytes: Vec<u8>| {
        let mime = sidecars::artwork_mime(Path::new(name), &bytes)?;
        Some((mime.to_owned(), bytes))
    };
    if state.tmdb.is_fixture() {
        return Ok(checked(vec![
            0xff, 0xd8, 0xff, 0xc0, 0, 8, 8, 0, 1, 0, 1, 1,
        ]));
    }
    let key = format!("image {size}/{name}");
    let known = state.tmdb.recent.lock().ok().and_then(|recent| {
        recent
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.clone())
    });
    if let Some(bytes) = known {
        return Ok(checked(bytes));
    }
    for attempt in 0..3u64 {
        let url = format!("{}/t/p/{size}/{name}", origin("https://image.tmdb.org"));
        if let Ok(response) = client()?.get(url).send().await {
            let status = response.status();
            if status.is_success() {
                if response
                    .content_length()
                    .is_some_and(|n| n > MAX_IMAGE as u64)
                {
                    return Ok(None);
                }
                if let Ok(bytes) = body(response, MAX_IMAGE).await {
                    remember(state, key, &bytes);
                    return Ok(checked(bytes));
                }
            } else if status.is_client_error() && status.as_u16() != 429 {
                return Ok(None);
            }
        }
        tokio::time::sleep(Duration::from_secs(attempt + 1)).await;
    }
    Err(ApiError::new(
        StatusCode::BAD_GATEWAY,
        "TMDB answered, but its picture server could not be reached. Check your internet connection or firewall, then try again.",
    ))
}
async fn apply(
    state: &AppState,
    s: &Source,
    q: &QueryTitle,
    id: i64,
    method: &str,
) -> ApiResult<()> {
    let fixture = state.tmdb.is_fixture();
    let details: Details = if fixture {
        serde_json::from_value(serde_json::json!({"id":id,"title":q.title,"release_date":format!("{}-01-01",q.year.unwrap_or(2001)),"overview":"Synthetic summary","poster_path":"/fixture.jpg","backdrop_path":"/fixture.jpg"})).unwrap()
    } else {
        api(
            state,
            &format!("/3/{}/{id}", q.kind),
            &[
                ("language", "en-US".into()),
                ("append_to_response", "credits".into()),
            ],
        )
        .await?
    };
    if details.id != id || details.adult || details.title.trim().is_empty() {
        return Err(title_error());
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
            api(
                state,
                &format!("/3/tv/{id}/season/{season}/episode/{episode}"),
                &[("language", "en-US".into())],
            )
            .await?
        };
        if info.id <= 0
            || info.season_number != season
            || info.episode_number != episode
            || info.name.trim().is_empty()
        {
            return Err(title_error());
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
    let poster = image(state, details.poster_path, "w500").await?;
    let backdrop = image(state, details.backdrop_path, "w780").await?;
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
/// A title typed by the administrator when the file name does not help.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Wanted {
    title: Option<String>,
    year: Option<i64>,
}
fn wanted(s: &Source, title: Option<String>, year: Option<i64>) -> ApiResult<QueryTitle> {
    let Some(title) = title.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()) else {
        return s.query.clone().ok_or_else(|| ApiError::bad(NOT_IDENTIFIED));
    };
    if title.len() > 200 || year.is_some_and(|y| !(1880..=2200).contains(&y)) {
        return Err(ApiError::bad("Enter a shorter title and a four-digit year"));
    }
    let known = s.query.as_ref();
    Ok(QueryTitle {
        title,
        year,
        kind: known.map_or("movie", |q| q.kind),
        season: known.and_then(|q| q.season),
        episode: known.and_then(|q| q.episode),
        whole: None,
    })
}
pub async fn search_item(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
    body: Option<Json<Wanted>>,
) -> ApiResult<Json<SearchResult>> {
    admin(&state, &headers).await?;
    let input = body.map(|b| b.0).unwrap_or_default();
    state.tmdb.token()?;
    let _permit = state.tmdb.permit().await?;
    let q = wanted(&source(&state, id).await?, input.title, input.year)?;
    Ok(Json(find(&state, &q).await?))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatchInput {
    tmdb_id: i64,
    title: Option<String>,
    year: Option<i64>,
}
pub async fn match_item(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
    Json(input): Json<MatchInput>,
) -> ApiResult<StatusCode> {
    admin(&state, &headers).await?;
    let _permit = state.tmdb.permit().await?;
    let s = source(&state, id).await?;
    let q = wanted(&s, input.title, input.year)?;
    let result = find(&state, &q).await?;
    if !result.candidates.iter().any(|c| c.id == input.tmdb_id) {
        return Err(ApiError::bad("Choose a returned TMDB candidate"));
    }
    apply(&state, &s, &q, input.tmdb_id, "manual").await?;
    Ok(StatusCode::NO_CONTENT)
}
/// Look up one title and keep the result. An error means that trying more titles is pointless.
async fn process(state: &AppState, item: &Source) -> ApiResult<(&'static str, SearchResult)> {
    let empty = |q: Option<&QueryTitle>| SearchResult {
        title: item.title.clone(),
        year: None,
        query: q.cloned().unwrap_or(QueryTitle {
            title: item.title.clone(),
            year: None,
            kind: "movie",
            season: None,
            episode: None,
            whole: None,
        }),
        candidates: vec![],
        auto_candidate_id: None,
    };
    let Some(q) = &item.query else {
        record_attempt(state, item, "skipped").await?;
        return Ok(("skipped", empty(None)));
    };
    let found = match find(state, q).await {
        Ok(found) => found,
        Err(e) if only_this_title(&e) => {
            record_attempt(state, item, "failed").await?;
            return Ok(("failed", empty(Some(q))));
        }
        Err(e) => return Err(e),
    };
    let status = match found.auto_candidate_id {
        Some(id) => match apply(state, item, q, id, "auto").await {
            Ok(()) => "matched",
            Err(e) if only_this_title(&e) => "failed",
            Err(e) => return Err(e),
        },
        None if found.candidates.is_empty() => "no_match",
        None => "ambiguous",
    };
    if status != "matched" {
        record_attempt(state, item, status).await?;
    }
    Ok((status, found))
}
/// Videos still to look up, movies and newest arrivals first.
async fn pending(state: &AppState) -> ApiResult<Vec<i64>> {
    db(state, |c| {
        let mut q = c.prepare(&format!("SELECT m.id,COALESCE(m.file_path,m.rel_path) {CANDIDATES} AND t.media_id IS NULL AND (a.media_id IS NULL OR a.attempted_at<=?1) ORDER BY hambone_kind(COALESCE(m.file_path,m.rel_path),l.kind,'{{}}',''),m.added_at DESC,m.id"))?;
        let rows = q
            .query_map([now() - RETRY_AFTER], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .filter(|(_, path)| is_video(path))
            .map(|(id, _)| id)
            .collect())
    })
    .await
}
/// Called when a scan ends or a key is saved. Does nothing until the administrator adds a key.
pub fn after_scan(state: &AppState) {
    if state.tmdb.enabled() && !state.tmdb.is_fixture() {
        start(state);
    }
}
fn start(state: &AppState) {
    {
        let Ok(mut job) = state.tmdb.job.lock() else {
            return;
        };
        if job.running {
            job.stopping = false;
            return;
        }
        *job = Job {
            running: true,
            last_finished: job.last_finished,
            ..Default::default()
        };
    }
    let state = state.clone();
    tokio::spawn(async move {
        let result = download(&state).await;
        state.tmdb.update(|job| {
            job.running = false;
            job.stopping = false;
            job.current = None;
            job.last_finished = Some(now());
            job.error = result.err().map(|e| e.message);
        });
        if let Ok(mut recent) = state.tmdb.recent.lock() {
            recent.clear();
        }
    });
}
async fn download(state: &AppState) -> ApiResult<()> {
    loop {
        let ids = pending(state).await?;
        if ids.is_empty() {
            return Ok(());
        }
        state.tmdb.update(|job| job.total = job.checked + ids.len());
        for id in ids {
            let _permit = state.tmdb.permit().await?;
            if state.tmdb.job().stopping {
                return Ok(());
            }
            // A title can disappear or be matched by hand while it waits.
            if let Ok(item) = source(state, id).await {
                if !item.matched {
                    let name = item
                        .query
                        .as_ref()
                        .map_or(&item.title, |q| &q.title)
                        .clone();
                    state.tmdb.update(|job| job.current = Some(name));
                    let (status, _) = process(state, &item).await?;
                    if status == "matched" {
                        state.tmdb.update(|job| job.matched += 1);
                    }
                }
            }
            state.tmdb.update(|job| job.checked += 1);
        }
    }
}
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct JobInput {
    /// Look again at titles that found no match before.
    #[serde(default)]
    retry: bool,
}
pub async fn job_start(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Option<Json<JobInput>>,
) -> ApiResult<Json<serde_json::Value>> {
    admin(&state, &headers).await?;
    state.tmdb.token()?;
    if body.is_some_and(|b| b.retry) {
        db(&state, |c| {
            c.execute("DELETE FROM tmdb_attempts", [])?;
            Ok(())
        })
        .await?;
    }
    start(&state);
    Ok(Json(progress(&state).await?))
}
pub async fn job_stop(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<serde_json::Value>> {
    admin(&state, &headers).await?;
    state.tmdb.update(|job| job.stopping = job.running);
    Ok(Json(progress(&state).await?))
}
pub async fn job_status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<serde_json::Value>> {
    admin(&state, &headers).await?;
    Ok(Json(progress(&state).await?))
}
#[derive(Default, Serialize)]
struct Tally {
    total: usize,
    done: usize,
    attention: usize,
    waiting: usize,
}
async fn progress(state: &AppState) -> ApiResult<serde_json::Value> {
    let kind = catalog::KIND;
    let rows = db(state, move |c| {
        let mut q = c.prepare(&format!("SELECT m.id,m.title,COALESCE(m.file_path,m.rel_path),{kind},t.media_id IS NOT NULL,md.media_id IS NOT NULL,CASE WHEN a.attempted_at>?1 THEN a.status END {CANDIDATES} ORDER BY m.title COLLATE NOCASE,m.id"))?;
        let rows = q
            .query_map([now() - RETRY_AFTER], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, bool>(4)?,
                    r.get::<_, bool>(5)?,
                    r.get::<_, Option<String>>(6)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    })
    .await?;
    let (mut movies, mut shows) = (Tally::default(), Tally::default());
    let mut attention = Vec::new();
    for (id, title, path, kind, matched, local, attempt) in rows {
        if !is_video(&path) {
            continue;
        }
        let tally = if kind == "show" {
            &mut shows
        } else {
            &mut movies
        };
        tally.total += 1;
        match attempt {
            _ if matched => tally.done += 1,
            None => tally.waiting += 1,
            // Details that came with the file are enough, even when TMDB has none.
            Some(_) if local => tally.done += 1,
            Some(status) => {
                tally.attention += 1;
                if attention.len() < 200 {
                    let reason = match status.as_str() {
                        "ambiguous" => "Several titles fit. Choose the right one.",
                        "no_match" => "TMDB has nothing under this name.",
                        "failed" => "TMDB found the title but has no usable details for it.",
                        _ => NOT_IDENTIFIED,
                    };
                    attention.push(serde_json::json!({"id":id,"title":title,"reason":reason}));
                }
            }
        }
    }
    Ok(
        serde_json::json!({"enabled":state.tmdb.enabled(),"job":state.tmdb.job(),"movies":movies,"shows":shows,"attention":attention}),
    )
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
    state.tmdb.token()?;
    let _permit = state.tmdb.permit().await?;
    let limit = input
        .limit
        .unwrap_or_else(|| input.media_ids.as_ref().map_or(5, |v| v.len().max(1)));
    if !(1..=MAX_BATCH).contains(&limit)
        || input
            .media_ids
            .as_ref()
            .is_some_and(|ids| ids.len() > MAX_BATCH)
    {
        return Err(ApiError::bad("Match at most ten movies per batch"));
    }
    let default_batch = input.media_ids.is_none();
    let ids = match input.media_ids {
        Some(ids) => ids,
        None => pending(&state).await?,
    };
    let (mut results, mut attempts, mut skipped) = (Vec::new(), 0, 0);
    let mut provider_error = false;
    for id in ids {
        if attempts >= limit || results.len() >= MAX_BATCH {
            break;
        }
        let item = match source(&state, id).await {
            Ok(s) if !s.matched => s,
            _ => {
                skipped += 1;
                results.push(serde_json::json!({"media_id":id,"status":"skipped"}));
                continue;
            }
        };
        match process(&state, &item).await {
            Ok((status, found)) => {
                if status == "skipped" {
                    skipped += 1;
                } else {
                    attempts += 1;
                }
                results.push(serde_json::json!({"media_id":id,"title":item.title,"status":status,"tmdb_id":found.auto_candidate_id,"candidates":found.candidates}));
            }
            Err(_) => {
                results.push(serde_json::json!({"media_id":id,"status":"provider_error"}));
                provider_error = true;
                break;
            }
        }
    }
    let remaining = if default_batch {
        Some(pending(&state).await?.len())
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
            original: String::new(),
            votes: 0,
        };
        let with = |id, title: &str, year, votes| Candidate {
            id,
            title: title.into(),
            year: Some(year),
            votes,
            ..c.clone()
        };
        assert_eq!(confident(&q, &[c.clone()], 1), Some(1));
        assert_eq!(confident(&q, &[c.clone()], 4), Some(1));
        assert!(confident(&q, &[c.clone(), Candidate { id: 2, ..c.clone() }], 1).is_none());
        // The exact year wins, then one year either side, and never further for a movie.
        let near = [with(3, "A Movie", 2021, 9), with(4, "A Movie", 2005, 900)];
        assert_eq!(confident(&q, &near, 1), Some(3));
        assert!(confident(&q, &near[1..], 1).is_none());
        assert!(confident(&q, &[with(5, "Another Movie", 2020, 900)], 1).is_none());
        // Without a year only an obvious title is taken.
        let bare = query_title("A Movie").unwrap();
        assert_eq!(confident(&bare, &[c.clone()], 1), Some(1));
        assert!(confident(&bare, &[c.clone()], 2).is_none());
        assert_eq!(
            confident(&bare, &[with(6, "A Movie", 1990, 4000), c.clone()], 3),
            Some(6)
        );
        assert!(confident(
            &bare,
            &[
                with(6, "A Movie", 1990, 4000),
                with(7, "A Movie", 2020, 3000)
            ],
            1
        )
        .is_none());
        for (file, title) in [
            ("Amelie", "Amélie"),
            ("Spider-Man", "Spider Man"),
            ("Oceans Eleven", "Ocean's Eleven"),
            ("Fast and Furious", "Fast & Furious"),
        ] {
            assert_eq!(title_key(file), title_key(title));
        }
        let ww = query_title("Wonder Woman 1984").unwrap();
        assert_eq!(ww.whole.as_deref(), Some("Wonder Woman 1984"));
        assert_eq!(
            query_title("Blade Runner 2049").unwrap().title,
            "Blade Runner 2049"
        );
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
    #[test]
    fn folders_and_local_details_identify_titles() {
        let q = identify("heat.dvdrip", "Movies/Heat (1995)/heat.dvdrip.mkv", None).unwrap();
        assert_eq!((q.title.as_str(), q.year), ("Heat", Some(1995)));
        let q = identify("movie", "D:\\Films\\Heat (1995)\\movie.mkv", None).unwrap();
        assert_eq!((q.title.as_str(), q.year), ("Heat", Some(1995)));
        let q = identify("Heat trailer", "Heat (1995)/Heat trailer.mkv", None).unwrap();
        assert_eq!(q.year, None);
        let q = identify("Dune", "Films 2020/Dune.mkv", None).unwrap();
        assert_eq!(q.year, None);
        let q = identify(
            "S01E02 - Pilot",
            "TV/Show (2020)/Season 1/S01E02 - Pilot.mkv",
            None,
        )
        .unwrap();
        assert_eq!(
            (q.title.as_str(), q.year, q.kind),
            ("Show", Some(2020), "tv")
        );
        assert_eq!((q.season, q.episode), (Some(1), Some(2)));
        assert!(identify("S01E02", "S01E02.mkv", None).is_none());
        assert!(identify("S01E02 S01E03", "Show/S01E02 S01E03.mkv", None).is_none());
        let local = catalog::Metadata {
            title: Some("Heat".into()),
            year: Some(1995),
            ..Default::default()
        };
        let q = identify("ht95", "ht95.mkv", Some(&local)).unwrap();
        assert_eq!((q.title.as_str(), q.year), ("Heat", Some(1995)));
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
        // Local details stay in charge; TMDB only adds the artwork they lack.
        assert_eq!(v["results"][1]["status"], "matched");
        assert_eq!(v["results"][2]["status"], "matched");
        let (_, body) = req(
            &base,
            Method::GET,
            &format!("/api/media/{local}"),
            Some(&admin),
            None,
        )
        .await;
        let kept: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(kept["metadata_source"], "local");
        assert_eq!(kept["title"], "Local priority");
        for (method, path) in [
            (Method::GET, "status"),
            (Method::POST, "start"),
            (Method::POST, "stop"),
        ] {
            let path = format!("/api/admin/metadata/{path}");
            assert_eq!(req(&base, method, &path, Some(&viewer), None).await.0, 403);
        }
        let (_, body) = req(
            &base,
            Method::GET,
            "/api/admin/metadata/status",
            Some(&admin),
            None,
        )
        .await;
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            (v["movies"]["done"].as_u64(), v["movies"]["total"].as_u64()),
            (Some(3), Some(4))
        );
        assert_eq!(
            (v["shows"]["done"].as_u64(), v["shows"]["total"].as_u64()),
            (Some(0), Some(2))
        );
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
        assert_eq!(query["auto_candidate_id"], 17);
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
