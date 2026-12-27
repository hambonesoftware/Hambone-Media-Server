use anyhow::{anyhow, bail, Context};
use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use axum::{
    body::Body,
    extract::{DefaultBodyLimit, Path as AxPath, Query, Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use clap::{Parser, Subcommand};
use rand::{rngs::OsRng, RngCore};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt},
    sync::Semaphore,
};
use tokio_util::io::ReaderStream;
use walkdir::WalkDir;
use zeroize::Zeroizing;

const SESSION_SECONDS: i64 = 7 * 24 * 60 * 60;
const MAX_SCAN_ENTRIES: usize = 250_000;

#[derive(Parser)]
#[command(
    name = "hambone-media-server",
    about = "Original LAN-first media server (loopback MVP)"
)]
struct Cli {
    #[arg(long, global = true, default_value = ".hambone-data")]
    data_dir: PathBuf,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Create a local account; password is prompted, never accepted on the command line.
    CreateUser {
        #[arg(long)]
        username: String,
        #[arg(long)]
        admin: bool,
    },
    /// Serve on IPv4 loopback, never all interfaces. Choose an explicit media directory.
    Serve {
        #[arg(long)]
        media_root: PathBuf,
        #[arg(long, default_value_t = 8096)]
        port: u16,
    },
}

#[derive(Clone)]
struct AppState {
    db: Arc<Mutex<Connection>>,
    root: Arc<PathBuf>,
    dummy_hash: Arc<String>,
    hash_gate: Arc<Semaphore>,
    scan_gate: Arc<Semaphore>,
}

#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    message: &'static str,
}
type ApiResult<T> = Result<T, ApiError>;
impl ApiError {
    fn new(status: StatusCode, message: &'static str) -> Self {
        Self { status, message }
    }
    fn internal() -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "Operation failed")
    }
    fn unauthorized() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "Invalid credentials or session")
    }
    fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "Media not found")
    }
    fn bad(message: &'static str) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }
    fn busy() -> Self {
        Self::new(
            StatusCode::TOO_MANY_REQUESTS,
            "Operation busy; try again later",
        )
    }
}
impl From<rusqlite::Error> for ApiError {
    fn from(_: rusqlite::Error) -> Self {
        Self::internal()
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(serde_json::json!({"error":self.message}))).into_response()
    }
}

#[derive(Clone, Debug, Serialize)]
struct User {
    id: i64,
    username: String,
    admin: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LoginInput {
    username: String,
    password: String,
}
#[derive(Serialize)]
struct LoginOutput {
    token: String,
    expires_at: i64,
    user: User,
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
fn normalize_username(s: &str) -> Option<String> {
    if s.is_empty()
        || s.len() > 64
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        None
    } else {
        Some(s.to_ascii_lowercase())
    }
}
fn hash_password(password: &str) -> anyhow::Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|p| p.to_string())
        .map_err(|_| anyhow!("Password hashing failed"))
}
fn verify_password(password: &str, encoded: &str) -> bool {
    PasswordHash::new(encoded)
        .map(|p| {
            Argon2::default()
                .verify_password(password.as_bytes(), &p)
                .is_ok()
        })
        .unwrap_or(false)
}
fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}
fn new_token() -> String {
    let mut b = [0u8; 32];
    OsRng.fill_bytes(&mut b);
    URL_SAFE_NO_PAD.encode(b)
}
const COOKIE_NAME: &str = "hambone_local_session";

fn cookie_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .find_map(|part| {
            let (key, value) = part.trim().split_once('=')?;
            if key == COOKIE_NAME {
                Some(value)
            } else {
                None
            }
        })
}
fn bearer(headers: &HeaderMap) -> ApiResult<&str> {
    let token = if let Some(auth) = headers.get(header::AUTHORIZATION) {
        auth.to_str().ok().and_then(|h| h.strip_prefix("Bearer "))
    } else {
        cookie_token(headers)
    }
    .ok_or_else(ApiError::unauthorized)?;
    if token.len() != 43
        || !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(ApiError::unauthorized());
    }
    Ok(token)
}

fn open_database(path: &Path) -> anyhow::Result<Connection> {
    std::fs::create_dir_all(path).context("Create data directory")?;
    let conn = Connection::open(path.join("hambone.sqlite3"))?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL;
        CREATE TABLE IF NOT EXISTS users(id INTEGER PRIMARY KEY, username TEXT NOT NULL UNIQUE, password_hash TEXT NOT NULL, admin INTEGER NOT NULL CHECK(admin IN(0,1)));
        CREATE TABLE IF NOT EXISTS sessions(token_hash BLOB PRIMARY KEY, user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE, expires_at INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS media(id INTEGER PRIMARY KEY, rel_path TEXT NOT NULL UNIQUE, title TEXT NOT NULL, size INTEGER NOT NULL CHECK(size>=0), present INTEGER NOT NULL CHECK(present IN(0,1)));
        CREATE TABLE IF NOT EXISTS progress(user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE, media_id INTEGER NOT NULL REFERENCES media(id) ON DELETE CASCADE, position_ms INTEGER NOT NULL CHECK(position_ms>=0), duration_ms INTEGER, completed INTEGER NOT NULL CHECK(completed IN(0,1)), PRIMARY KEY(user_id,media_id));
        CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY,value TEXT NOT NULL);")?;
    Ok(conn)
}
fn create_user(
    conn: &mut Connection,
    username: &str,
    password: &str,
    admin: bool,
) -> anyhow::Result<()> {
    let username = normalize_username(username).ok_or_else(|| {
        anyhow!("Username must be 1-64 ASCII letters, numbers, underscores or dashes")
    })?;
    if password.len() < 12 || password.len() > 1024 {
        bail!("Password must be 12-1024 bytes")
    }
    let hash = hash_password(password)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let count: i64 = tx.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))?;
    if count == 0 && !admin {
        bail!("First account must be created with --admin")
    }
    tx.execute(
        "INSERT INTO users(username,password_hash,admin) VALUES(?1,?2,?3)",
        params![username, hash, admin],
    )?;
    tx.commit()?;
    Ok(())
}
fn pin_root(conn: &Connection, root: &Path) -> anyhow::Result<()> {
    let value = root
        .to_str()
        .ok_or_else(|| anyhow!("Media directory must have a Unicode path"))?;
    // Atomic first pin; changing roots later requires an explicit migration, not silent remapping of IDs.
    conn.execute(
        "INSERT OR IGNORE INTO settings(key,value) VALUES('media_root',?1)",
        [value],
    )?;
    let saved: String = conn.query_row(
        "SELECT value FROM settings WHERE key='media_root'",
        [],
        |r| r.get(0),
    )?;
    if saved != value {
        bail!("Database already belongs to another media root. Use a distinct data directory.")
    }
    Ok(())
}
async fn db<T, F>(state: &AppState, operation: F) -> ApiResult<T>
where
    T: Send + 'static,
    F: FnOnce(&mut Connection) -> ApiResult<T> + Send + 'static,
{
    let shared = state.db.clone();
    tokio::task::spawn_blocking(move || {
        let mut conn = shared.lock().map_err(|_| ApiError::internal())?;
        operation(&mut conn)
    })
    .await
    .map_err(|_| ApiError::internal())?
}
async fn authenticated(state: &AppState, headers: &HeaderMap) -> ApiResult<User> {
    let hash = token_hash(bearer(headers)?);
    db(state,move|c|{
        c.query_row("SELECT u.id,u.username,u.admin FROM users u JOIN sessions s ON s.user_id=u.id WHERE s.token_hash=?1 AND s.expires_at>?2",params![hash,now()],|r| Ok(User{id:r.get(0)?,username:r.get(1)?,admin:r.get(2)?})).optional()?.ok_or_else(ApiError::unauthorized)
    }).await
}
async fn login(
    State(state): State<AppState>,
    Json(input): Json<LoginInput>,
) -> ApiResult<Response> {
    let password = Zeroizing::new(input.password);
    if password.is_empty() || password.len() > 1024 {
        return Err(ApiError::unauthorized());
    }
    let username = normalize_username(&input.username).unwrap_or_default();
    let found = db(&state, move |c| {
        Ok(c.query_row(
            "SELECT id,username,admin,password_hash FROM users WHERE username=?1",
            [username],
            |r| {
                Ok((
                    User {
                        id: r.get(0)?,
                        username: r.get(1)?,
                        admin: r.get(2)?,
                    },
                    r.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?)
    })
    .await?;
    let encoded = found
        .as_ref()
        .map(|(_, h)| h.clone())
        .unwrap_or_else(|| state.dummy_hash.as_ref().clone());
    let permit = state
        .hash_gate
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError::busy())?;
    let valid = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        verify_password(&password, &encoded)
    })
    .await
    .map_err(|_| ApiError::internal())?;
    let (user, _) = found.filter(|_| valid).ok_or_else(ApiError::unauthorized)?;
    let token = new_token();
    let hash = token_hash(&token);
    let expires_at = now() + SESSION_SECONDS;
    let uid = user.id;
    db(&state, move |c| {
        c.execute("DELETE FROM sessions WHERE expires_at<=?1", [now()])?;
        c.execute(
            "INSERT INTO sessions(token_hash,user_id,expires_at) VALUES(?1,?2,?3)",
            params![hash, uid, expires_at],
        )?;
        Ok(())
    })
    .await?;
    let cookie = format!(
        "{COOKIE_NAME}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={SESSION_SECONDS}"
    );
    let mut response = Json(LoginOutput {
        token,
        expires_at,
        user,
    })
    .into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&cookie).map_err(|_| ApiError::internal())?,
    );
    Ok(response)
}
async fn me(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<User>> {
    Ok(Json(authenticated(&state, &headers).await?))
}
async fn logout(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Response> {
    authenticated(&state, &headers).await?;
    let hash = token_hash(bearer(&headers)?);
    db(&state, move |c| {
        c.execute("DELETE FROM sessions WHERE token_hash=?1", [hash])?;
        Ok(())
    })
    .await?;
    let mut response = StatusCode::NO_CONTENT.into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_static(
            "hambone_local_session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0",
        ),
    );
    Ok(response)
}
fn media_mime(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "m4v" => Some("video/mp4"),
        "webm" => Some("video/webm"),
        "mkv" => Some("video/x-matroska"),
        "mov" => Some("video/quicktime"),
        "avi" => Some("video/x-msvideo"),
        "mp3" => Some("audio/mpeg"),
        "m4a" => Some("audio/mp4"),
        "flac" => Some("audio/flac"),
        "wav" => Some("audio/wav"),
        "ogg" => Some("audio/ogg"),
        "opus" => Some("audio/ogg"),
        "aac" => Some("audio/aac"),
        _ => None,
    }
}
#[derive(Debug)]
struct ScanEntry {
    rel: String,
    title: String,
    size: i64,
}
fn collect_media(root: &Path) -> ApiResult<Vec<ScanEntry>> {
    let mut entries = Vec::new();
    // No recursive symlink traversal, network fetches, path submitted by HTTP, or file modifications.
    for (index, item) in WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .enumerate()
    {
        if index >= MAX_SCAN_ENTRIES {
            return Err(ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "Scan traversal limit exceeded; no catalog changes applied",
            ));
        }
        let item = item.map_err(|_| ApiError::internal())?;
        if !item.file_type().is_file() || media_mime(item.path()).is_none() {
            continue;
        }
        let canonical = item
            .path()
            .canonicalize()
            .map_err(|_| ApiError::internal())?;
        if !canonical.starts_with(root) {
            continue;
        }
        let rel = item
            .path()
            .strip_prefix(root)
            .map_err(|_| ApiError::internal())?
            .to_str()
            .ok_or_else(ApiError::internal)?
            .to_owned();
        let title = item
            .path()
            .file_stem()
            .and_then(|n| n.to_str())
            .ok_or_else(ApiError::internal)?
            .to_owned();
        let size = i64::try_from(item.metadata().map_err(|_| ApiError::internal())?.len())
            .map_err(|_| ApiError::internal())?;
        entries.push(ScanEntry { rel, title, size });
    }
    Ok(entries)
}
#[derive(Serialize)]
struct ScanOutput {
    media_count: usize,
}
async fn scan(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<ScanOutput>> {
    if !authenticated(&state, &headers).await?.admin {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Administrator required",
        ));
    }
    let permit = state
        .scan_gate
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError::busy())?;
    let root = state.root.clone();
    let entries = tokio::task::spawn_blocking(move || collect_media(&root))
        .await
        .map_err(|_| ApiError::internal())??;
    let count = entries.len();
    db(&state,move|c|{
        let _permit=permit;
        let tx=c.transaction()?;
        tx.execute("UPDATE media SET present=0",[])?;
        {let mut insert=tx.prepare("INSERT INTO media(rel_path,title,size,present) VALUES(?1,?2,?3,1) ON CONFLICT(rel_path) DO UPDATE SET title=excluded.title,size=excluded.size,present=1")?;
        for row in entries {insert.execute(params![row.rel,row.title,row.size])?;}}
        tx.commit()?;Ok(())
    }).await?;
    Ok(Json(ScanOutput { media_count: count }))
}
#[derive(Debug, Serialize)]
struct Media {
    id: i64,
    title: String,
    size: i64,
    content_type: String,
}
#[derive(Deserialize)]
struct Page {
    limit: Option<i64>,
    offset: Option<i64>,
}
#[derive(Serialize)]
struct MediaPage {
    items: Vec<Media>,
    limit: i64,
    offset: i64,
    total: i64,
}
async fn list_media(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(page): Query<Page>,
) -> ApiResult<Json<MediaPage>> {
    authenticated(&state, &headers).await?;
    let limit = page.limit.unwrap_or(50);
    let offset = page.offset.unwrap_or(0);
    if !(1..=200).contains(&limit) || offset < 0 {
        return Err(ApiError::bad("limit must be 1-200 and offset nonnegative"));
    }
    Ok(Json(db(&state,move|c|{
        let total=c.query_row("SELECT COUNT(*) FROM media WHERE present=1",[],|r|r.get(0))?;
        let mut stmt=c.prepare("SELECT id,title,size,rel_path FROM media WHERE present=1 ORDER BY id LIMIT ?1 OFFSET ?2")?;
        let rows=stmt.query_map(params![limit,offset],|r| {
            let path:String=r.get(3)?;
            Ok(Media{id:r.get(0)?,title:r.get(1)?,size:r.get(2)?,content_type:media_mime(Path::new(&path)).unwrap_or("application/octet-stream").into()})
        })?;
        let items=rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(MediaPage{items,limit,offset,total})
    }).await?))
}
async fn relative_media_path(state: &AppState, id: i64) -> ApiResult<String> {
    db(state, move |c| {
        c.query_row(
            "SELECT rel_path FROM media WHERE id=?1 AND present=1",
            [id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(ApiError::not_found)
    })
    .await
}
fn relative_path_is_safe(p: &Path) -> bool {
    !p.as_os_str().is_empty()
        && p.components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}
fn parse_range(value: &str, len: u64) -> Result<(u64, u64), ()> {
    // Single inclusive byte range; multiple ranges are intentionally unsupported.
    fn number(s: &str) -> Result<u64, ()> {
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            return Err(());
        }
        s.parse().map_err(|_| ())
    }
    if len == 0 {
        return Err(());
    }
    let range = value.strip_prefix("bytes=").ok_or(())?;
    let (left, right) = range.split_once('-').ok_or(())?;
    if left.is_empty() {
        let count = number(right)?;
        if count == 0 {
            return Err(());
        }
        return Ok((len.saturating_sub(count), len - 1));
    }
    let start = number(left)?;
    if start >= len {
        return Err(());
    }
    let end = if right.is_empty() {
        len - 1
    } else {
        number(right)?.min(len - 1)
    };
    if end < start {
        return Err(());
    }
    Ok((start, end))
}
fn invalid_range(len: u64) -> Response {
    Response::builder()
        .status(StatusCode::RANGE_NOT_SATISFIABLE)
        .header(header::CONTENT_RANGE, format!("bytes */{len}"))
        .header(header::ACCEPT_RANGES, "bytes")
        .body(Body::empty())
        .expect("static response headers")
}
async fn stream(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
    method: Method,
) -> ApiResult<Response> {
    authenticated(&state, &headers).await?;
    let rel = relative_media_path(&state, id).await?;
    let rel = Path::new(&rel);
    if !relative_path_is_safe(rel) {
        return Err(ApiError::not_found());
    }
    let mime = media_mime(rel).ok_or_else(ApiError::not_found)?;
    let path = tokio::fs::canonicalize(state.root.join(rel))
        .await
        .map_err(|_| ApiError::not_found())?;
    if !path.starts_with(state.root.as_path()) {
        return Err(ApiError::not_found());
    }
    let mut file = tokio::fs::File::open(&path)
        .await
        .map_err(|_| ApiError::not_found())?;
    let metadata = file.metadata().await.map_err(|_| ApiError::not_found())?;
    if !metadata.is_file() {
        return Err(ApiError::not_found());
    }
    let len = metadata.len();
    let mut response = Response::builder()
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes");
    let (start, count) = if let Some(value) = headers.get(header::RANGE) {
        let (start, end) = match value.to_str().ok().and_then(|s| parse_range(s, len).ok()) {
            Some(r) => r,
            None => return Ok(invalid_range(len)),
        };
        response = response
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"));
        (start, end - start + 1)
    } else {
        response = response.status(StatusCode::OK);
        (0, len)
    };
    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        file.seek(std::io::SeekFrom::Start(start))
            .await
            .map_err(|_| ApiError::internal())?;
        Body::from_stream(ReaderStream::new(file.take(count)))
    };
    response
        .header(header::CONTENT_LENGTH, count.to_string())
        .body(body)
        .map_err(|_| ApiError::internal())
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Progress {
    position_ms: i64,
    duration_ms: Option<i64>,
    completed: bool,
}
fn validate_progress(p: &Progress) -> ApiResult<()> {
    if p.position_ms < 0 || p.duration_ms.is_some_and(|d| d < 0 || p.position_ms > d) {
        return Err(ApiError::bad(
            "Progress must be nonnegative and not exceed duration",
        ));
    }
    Ok(())
}
async fn get_progress(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
) -> ApiResult<Json<Progress>> {
    let u = authenticated(&state, &headers).await?;
    Ok(Json(db(&state,move|c|{
        if c.query_row("SELECT 1 FROM media WHERE id=?1 AND present=1",[id],|r|r.get::<_,i64>(0)).optional()?.is_none(){return Err(ApiError::not_found())}
        Ok(c.query_row("SELECT position_ms,duration_ms,completed FROM progress WHERE user_id=?1 AND media_id=?2",params![u.id,id],|r|Ok(Progress{position_ms:r.get(0)?,duration_ms:r.get(1)?,completed:r.get(2)?})).optional()?.unwrap_or(Progress{position_ms:0,duration_ms:None,completed:false}))
    }).await?))
}
async fn set_progress(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
    Json(progress): Json<Progress>,
) -> ApiResult<Json<Progress>> {
    let u = authenticated(&state, &headers).await?;
    validate_progress(&progress)?;
    let row = progress.clone();
    db(&state,move|c|{
        if c.query_row("SELECT 1 FROM media WHERE id=?1 AND present=1",[id],|r|r.get::<_,i64>(0)).optional()?.is_none(){return Err(ApiError::not_found())}
        c.execute("INSERT INTO progress(user_id,media_id,position_ms,duration_ms,completed) VALUES(?1,?2,?3,?4,?5) ON CONFLICT(user_id,media_id) DO UPDATE SET position_ms=excluded.position_ms,duration_ms=excluded.duration_ms,completed=excluded.completed",params![u.id,id,row.position_ms,row.duration_ms,row.completed])?;Ok(())
    }).await?;
    Ok(Json(progress))
}
fn local_host(host: &str) -> bool {
    let Ok(authority) = host.parse::<axum::http::uri::Authority>() else {
        return false;
    };
    matches!(authority.host(), "127.0.0.1" | "localhost")
        && !host.contains('@')
        && authority.port().map_or(true, |p| p.as_u16() != 0)
}
async fn headers_middleware(request: Request, next: Next) -> Response {
    let h = request.headers();
    let host = h.get(header::HOST).and_then(|v| v.to_str().ok());
    // Loopback-only dev server: reject DNS rebinding and unexpected origins.
    if h.contains_key(header::HOST) && !host.is_some_and(local_host) {
        return ApiError::new(StatusCode::FORBIDDEN, "Loopback host required").into_response();
    }
    let origin = h.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    let same_origin = host
        .zip(origin)
        .is_some_and(|(host, origin)| origin == format!("http://{host}"));
    let unsafe_method = !matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );
    if h.contains_key(header::ORIGIN) && !same_origin
        || (unsafe_method
            && cookie_token(h).is_some()
            && !h.contains_key(header::AUTHORIZATION)
            && !same_origin)
    {
        return ApiError::new(StatusCode::FORBIDDEN, "Same-origin request required")
            .into_response();
    }
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response.headers_mut().insert(header::CONTENT_SECURITY_POLICY,HeaderValue::from_static("default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self'; media-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'"));
    response.headers_mut().insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    response
}
async fn admin_page() -> impl IntoResponse {
    axum::response::Html(include_str!("../web/index.html"))
}
async fn admin_js() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../web/app.js"),
    )
}
async fn admin_css() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("../web/style.css"),
    )
}
fn router(state: AppState) -> Router {
    Router::new().route("/",get(admin_page)).route("/app.js",get(admin_js)).route("/style.css",get(admin_css))
        .route("/api/health",get(||async{Json(serde_json::json!({"name":"Hambone Media Server","version":env!("CARGO_PKG_VERSION"),"api":1}))}))
        .route("/api/auth/login",post(login)).route("/api/auth/me",get(me)).route("/api/auth/logout",post(logout))
        .route("/api/admin/scan",post(scan)).route("/api/media",get(list_media))
        .route("/api/media/{id}/stream",get(stream).head(stream))
        .route("/api/media/{id}/progress",get(get_progress).put(set_progress))
        .layer(DefaultBodyLimit::max(8192)).layer(middleware::from_fn(headers_middleware)).with_state(state)
}
fn state(conn: Connection, root: PathBuf) -> anyhow::Result<AppState> {
    pin_root(&conn, &root)?;
    Ok(AppState {
        db: Arc::new(Mutex::new(conn)),
        root: Arc::new(root),
        dummy_hash: Arc::new(hash_password("dummy-hash-only-no-user")?),
        hash_gate: Arc::new(Semaphore::new(2)),
        scan_gate: Arc::new(Semaphore::new(1)),
    })
}
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let mut conn = open_database(&cli.data_dir)?;
    match cli.command {
        Command::CreateUser { username, admin } => {
            let password = Zeroizing::new(rpassword::prompt_password(
                "Local password (minimum 12 bytes): ",
            )?);
            let confirm = Zeroizing::new(rpassword::prompt_password("Confirm password: ")?);
            if *password != *confirm {
                bail!("Passwords do not match")
            }
            create_user(&mut conn, &username, &password, admin)?;
            println!("Local user created.");
            Ok(())
        }
        Command::Serve { media_root, port } => {
            if port == 0 {
                bail!("Choose a nonzero port")
            }
            let root = media_root
                .canonicalize()
                .context("Media root must be an existing local directory")?;
            if !root.is_dir() {
                bail!("Media root must be a directory")
            }
            let admins: i64 =
                conn.query_row("SELECT COUNT(*) FROM users WHERE admin=1", [], |r| r.get(0))?;
            if admins == 0 {
                bail!(
                    "Create a local administrator first with create-user --username admin --admin"
                )
            }
            let app = router(state(conn, root)?);
            let listener =
                tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
            println!(
                "Hambone Media Server at http://127.0.0.1:{port} (loopback only); Ctrl+C to stop."
            );
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    let _ = tokio::signal::ctrl_c().await;
                })
                .await?;
            Ok(())
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use tower::ServiceExt;
    #[test]
    fn single_byte_ranges() {
        assert_eq!(parse_range("bytes=1-3", 10), Ok((1, 3)));
        assert_eq!(parse_range("bytes=8-99", 10), Ok((8, 9)));
        assert_eq!(parse_range("bytes=5-", 10), Ok((5, 9)));
        assert_eq!(parse_range("bytes=-3", 10), Ok((7, 9)));
        assert_eq!(parse_range("bytes=-100", 10), Ok((0, 9)));
        for bad in [
            "bytes=10-",
            "bytes=4-1",
            "bytes=-0",
            "bytes=1-2,3-4",
            "bytes=+1-2",
            "items=0-1",
            "bytes= -2",
        ] {
            assert!(parse_range(bad, 10).is_err(), "{bad}")
        }
        assert!(parse_range("bytes=0-", 0).is_err());
    }
    #[test]
    fn paths_and_passwords() {
        assert!(relative_path_is_safe(Path::new("folder/media.mp4")));
        for bad in ["", "../outside.mp4", "/absolute.mp4", "a/../b.mp4"] {
            assert!(!relative_path_is_safe(Path::new(bad)), "{bad}");
        }
        assert_eq!(normalize_username("Admin-1"), Some("admin-1".into()));
        assert!(normalize_username("../admin").is_none());
        let hash = hash_password("test-passphrase-not-secret").unwrap();
        assert!(verify_password("test-passphrase-not-secret", &hash));
        assert!(!verify_password("wrong", &hash));
        let token = new_token();
        assert_eq!(token.len(), 43);
        assert_ne!(token.as_bytes(), token_hash(&token).as_slice());
    }
    async fn call(
        app: &Router,
        method: Method,
        uri: &str,
        token: Option<&str>,
        json: Option<serde_json::Value>,
        range: Option<&str>,
    ) -> (StatusCode, HeaderMap, axum::body::Bytes) {
        let mut builder = axum::http::Request::builder().method(method).uri(uri);
        if let Some(t) = token {
            builder = builder.header(header::AUTHORIZATION, format!("Bearer {t}"));
        }
        if let Some(r) = range {
            builder = builder.header(header::RANGE, r);
        }
        let body = if let Some(p) = json {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(p.to_string())
        } else {
            Body::empty()
        };
        let response = app
            .clone()
            .oneshot(builder.body(body).unwrap())
            .await
            .unwrap();
        let (meta, body) = response.into_parts();
        let bytes = to_bytes(body, 1024 * 1024).await.unwrap();
        (meta.status, meta.headers, bytes)
    }
    async fn get_token(app: &Router, username: &str, password: &str) -> String {
        let (status, headers, body) = call(
            app,
            Method::POST,
            "/api/auth/login",
            None,
            Some(serde_json::json!({"username":username,"password":password})),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()["token"]
            .as_str()
            .unwrap()
            .to_string()
    }
    #[tokio::test]
    async fn local_browser_session_and_origin_guards() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("media");
        std::fs::create_dir(&root).unwrap();
        let mut conn = open_database(&temp.path().join("db")).unwrap();
        create_user(&mut conn, "admin", "test-password-123", true).unwrap();
        let app = router(state(conn, root.canonicalize().unwrap()).unwrap());
        let origin = "http://127.0.0.1:8096";
        let login = axum::http::Request::builder()
            .method(Method::POST)
            .uri("/api/auth/login")
            .header(header::HOST, "127.0.0.1:8096")
            .header(header::ORIGIN, origin)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                r#"{"username":"admin","password":"test-password-123"}"#,
            ))
            .unwrap();
        let response = app.clone().oneshot(login).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
        assert!(cookie.contains("HttpOnly"));
        assert!(cookie.contains("SameSite=Strict"));
        let cookie = cookie.split(';').next().unwrap().to_owned();
        for (host, request_origin, expected) in [
            ("evil.example", None, StatusCode::FORBIDDEN),
            (
                "127.0.0.1:8096",
                Some("http://evil.example"),
                StatusCode::FORBIDDEN,
            ),
            ("127.0.0.1:8096", None, StatusCode::FORBIDDEN),
            ("127.0.0.1:8096", Some(origin), StatusCode::OK),
        ] {
            let mut req = axum::http::Request::builder()
                .uri("/api/admin/scan")
                .method(Method::POST)
                .header(header::HOST, host)
                .header(header::COOKIE, &cookie);
            if let Some(o) = request_origin {
                req = req.header(header::ORIGIN, o);
            }
            let response = app
                .clone()
                .oneshot(req.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), expected);
        }
        let req = axum::http::Request::builder()
            .uri("/api/auth/me")
            .header(header::HOST, "127.0.0.1:8096")
            .header(header::COOKIE, &cookie)
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(req).await.unwrap().status(),
            StatusCode::OK
        );
        let req = axum::http::Request::builder()
            .uri("/api/auth/logout")
            .method(Method::POST)
            .header(header::HOST, "127.0.0.1:8096")
            .header(header::ORIGIN, origin)
            .header(header::COOKIE, &cookie)
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(req).await.unwrap().status(),
            StatusCode::NO_CONTENT
        );
        let req = axum::http::Request::builder()
            .uri("/api/auth/me")
            .header(header::HOST, "127.0.0.1:8096")
            .header(header::COOKIE, &cookie)
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.oneshot(req).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
    }
    #[tokio::test]
    async fn original_server_end_to_end() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("media");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("sample.mp4"), b"0123456789").unwrap();
        std::fs::write(root.join("not-media.txt"), b"private").unwrap();
        let root = root.canonicalize().unwrap();
        let mut conn = open_database(&temp.path().join("db")).unwrap();
        assert!(create_user(&mut conn, "viewer", "viewer-password-123", false).is_err());
        create_user(&mut conn, "admin", "admin-password-123", true).unwrap();
        create_user(&mut conn, "viewer", "viewer-password-123", false).unwrap();
        let s = state(conn, root.clone()).unwrap();
        let app = router(s.clone());
        let (status, _, _) = call(&app, Method::GET, "/api/media", None, None, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, _, _) = call(
            &app,
            Method::POST,
            "/api/auth/login",
            None,
            Some(serde_json::json!({"username":"admin","password":"wrong"})),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let admin = get_token(&app, "admin", "admin-password-123").await;
        let viewer = get_token(&app, "viewer", "viewer-password-123").await;
        let (status, _, _) = call(
            &app,
            Method::POST,
            "/api/admin/scan",
            Some(&viewer),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _, body) = call(
            &app,
            Method::POST,
            "/api/admin/scan",
            Some(&admin),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["media_count"],
            1
        );
        let (status, _, body) =
            call(&app, Method::GET, "/api/media", Some(&viewer), None, None).await;
        assert_eq!(status, StatusCode::OK);
        let page: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let id = page["items"][0]["id"].as_i64().unwrap();
        assert_eq!(page["total"], 1);
        assert!(page["items"][0].get("rel_path").is_none());
        let stream_path = format!("/api/media/{id}/stream");
        let progress_path = format!("/api/media/{id}/progress");
        let (status, _, _) = call(&app, Method::GET, &stream_path, None, None, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, headers, body) = call(
            &app,
            Method::GET,
            &stream_path,
            Some(&viewer),
            None,
            Some("bytes=2-5"),
        )
        .await;
        assert_eq!(status, StatusCode::PARTIAL_CONTENT);
        assert_eq!(headers[header::CONTENT_RANGE], "bytes 2-5/10");
        assert_eq!(headers[header::CONTENT_LENGTH], "4");
        assert_eq!(body.as_ref(), b"2345");
        let (status, headers, body) = call(
            &app,
            Method::GET,
            &stream_path,
            Some(&viewer),
            None,
            Some("bytes=99-"),
        )
        .await;
        assert_eq!(status, StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(headers[header::CONTENT_RANGE], "bytes */10");
        assert!(body.is_empty());
        let (status, headers, body) =
            call(&app, Method::HEAD, &stream_path, Some(&viewer), None, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CONTENT_LENGTH], "10");
        assert!(body.is_empty());
        let (status, _, body) =
            call(&app, Method::GET, &stream_path, Some(&viewer), None, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body.as_ref(), b"0123456789");
        let (status, _, _) = call(
            &app,
            Method::PUT,
            &progress_path,
            Some(&viewer),
            Some(serde_json::json!({"position_ms":500,"duration_ms":1000,"completed":false})),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (_, _, body) = call(&app, Method::GET, &progress_path, Some(&viewer), None, None).await;
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["position_ms"],
            500
        );
        let (_, _, body) = call(&app, Method::GET, &progress_path, Some(&admin), None, None).await;
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()["position_ms"],
            0
        );
        let (status, _, _) = call(
            &app,
            Method::PUT,
            &progress_path,
            Some(&viewer),
            Some(serde_json::json!({"position_ms":1001,"duration_ms":1000,"completed":false})),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let outside_id = {
            let c = s.db.lock().unwrap();
            c.execute("INSERT INTO media(rel_path,title,size,present) VALUES('../private.mp4','unsafe',10,1)",[]).unwrap();
            c.last_insert_rowid()
        };
        std::fs::write(temp.path().join("private.mp4"), b"PRIVATE").unwrap();
        let (status, _, _) = call(
            &app,
            Method::GET,
            &format!("/api/media/{outside_id}/stream"),
            Some(&viewer),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        std::fs::remove_file(root.join("sample.mp4")).unwrap();
        assert_eq!(
            call(
                &app,
                Method::POST,
                "/api/admin/scan",
                Some(&admin),
                None,
                None
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(
            call(&app, Method::GET, &stream_path, Some(&viewer), None, None)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            call(
                &app,
                Method::POST,
                "/api/auth/logout",
                Some(&viewer),
                None,
                None
            )
            .await
            .0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            call(&app, Method::GET, "/api/auth/me", Some(&viewer), None, None)
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
        {
            let c = s.db.lock().unwrap();
            c.execute("UPDATE sessions SET expires_at=0", []).unwrap();
        }
        assert_eq!(
            call(&app, Method::GET, "/api/auth/me", Some(&admin), None, None)
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
    }
}
