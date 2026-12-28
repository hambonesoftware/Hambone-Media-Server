//! Explicit OS-level download only. Protected media is never cached by our application.
use super::*;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io,
    time::{Duration, Instant, SystemTime},
};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt},
    sync::mpsc,
};
use tokio_stream::wrappers::ReceiverStream;

const MAX_FILE: u64 = 8 * 1024 * 1024 * 1024;
const GLOBAL_ACTIVE: usize = 2;
const ACCOUNT_ACTIVE: usize = 1;
const STARTS: usize = 12;
const MAX_ACCOUNTS: usize = 1024;
const WINDOW: Duration = Duration::from_secs(60);
const RECHECK: Duration = Duration::from_secs(2);
const MAX_TRANSFER: Duration = Duration::from_secs(2 * 3600);
const CHUNK: usize = 128 * 1024;
const POLICY_KEY: &str = "offline_downloads_enabled";

#[derive(Clone, Default)]
pub(crate) struct Manager(Arc<Mutex<Limits>>);
#[derive(Default)]
struct Limits {
    active: HashSet<i64>,
    starts: HashMap<i64, VecDeque<Instant>>,
}
struct Lease {
    manager: Manager,
    account: i64,
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Ok(mut state) = self.manager.0.lock() {
            state.active.remove(&self.account);
        }
    }
}
impl Manager {
    pub(crate) fn diagnostics(&self) -> ApiResult<(usize, usize)> {
        Ok((
            self.0
                .lock()
                .map_err(|_| ApiError::internal())?
                .active
                .len(),
            GLOBAL_ACTIVE,
        ))
    }
    fn acquire(&self, account: i64) -> ApiResult<Lease> {
        let mut state = self.0.lock().map_err(|_| ApiError::internal())?;
        let now = Instant::now();
        state.starts.retain(|_, times| {
            while times
                .front()
                .is_some_and(|t| now.duration_since(*t) >= WINDOW)
            {
                times.pop_front();
            }
            !times.is_empty()
        });
        if state.active.len() >= GLOBAL_ACTIVE
            || state.active.contains(&account)
            || (!state.starts.contains_key(&account) && state.starts.len() >= MAX_ACCOUNTS)
        {
            return Err(ApiError::busy());
        }
        let attempts = state.starts.entry(account).or_default();
        if attempts.len() >= STARTS {
            return Err(ApiError::busy());
        }
        attempts.push_back(now);
        state.active.insert(account);
        Ok(Lease {
            manager: self.clone(),
            account,
        })
    }
}
#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Policy {
    enabled: bool,
}
#[derive(Serialize)]
pub(crate) struct Capabilities {
    enabled: bool,
    eligible: bool,
    restricted: bool,
    max_file_bytes: u64,
    active_limit: usize,
    account_active_limit: usize,
    starts_per_minute: usize,
}
async fn account_policy(state: &AppState, account: i64) -> ApiResult<(bool, bool)> {
    db(state,move|c|Ok(c.query_row(
        "SELECT EXISTS(SELECT 1 FROM settings WHERE key=?1 AND value='1'), EXISTS(SELECT 1 FROM restrictions WHERE user_id=?2) OR EXISTS(SELECT 1 FROM rating_limits WHERE user_id=?2)",
        params![POLICY_KEY,account],|r|Ok((r.get(0)?,r.get(1)?)))?)).await
}
async fn eligible(state: &AppState, account: i64) -> ApiResult<()> {
    let (enabled, restricted) = account_policy(state, account).await?;
    if !enabled || restricted {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Offline downloads are not allowed for this account",
        ));
    }
    Ok(())
}
pub(crate) async fn capabilities(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<Capabilities>> {
    let user = authenticated(&state, &headers).await?;
    let (enabled, restricted) = account_policy(&state, user.id).await?;
    Ok(Json(Capabilities {
        enabled,
        eligible: enabled && !restricted,
        restricted,
        max_file_bytes: MAX_FILE,
        active_limit: GLOBAL_ACTIVE,
        account_active_limit: ACCOUNT_ACTIVE,
        starts_per_minute: STARTS,
    }))
}
async fn require_admin(state: &AppState, headers: &HeaderMap) -> ApiResult<User> {
    let user = authenticated(state, headers).await?;
    if !user.admin {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Administrator required",
        ));
    }
    Ok(user)
}
pub(crate) async fn get_policy(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<Policy>> {
    let user = require_admin(&state, &headers).await?;
    let (enabled, _) = account_policy(&state, user.id).await?;
    Ok(Json(Policy { enabled }))
}
pub(crate) async fn set_policy(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(policy): Json<Policy>,
) -> ApiResult<Json<Policy>> {
    require_admin(&state, &headers).await?;
    db(&state,move|c|{
        c.execute("INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![POLICY_KEY,if policy.enabled {"1"} else {"0"}])?;
        Ok(())
    }).await?;
    Ok(Json(policy))
}
fn attachment_name(path: &Path, id: i64) -> String {
    // Original extension only from the allowlisted media path; ASCII sanitized stem,
    // never directories or header metacharacters. Prefix avoids reserved Windows names.
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("media");
    let safe: String = stem
        .chars()
        .take(96)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' ' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let safe = safe.trim_matches(|c| c == ' ' || c == '.' || c == '_');
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("bin")
        .to_ascii_lowercase();
    format!(
        "Hambone-{id}-{}.{}",
        if safe.is_empty() { "media" } else { safe },
        ext
    )
}
#[derive(Clone, PartialEq, Eq)]
struct Identity {
    path: PathBuf,
    bytes: u64,
    modified: SystemTime,
}
impl Identity {
    async fn read(path: &Path) -> ApiResult<Self> {
        let path = tokio::fs::canonicalize(path)
            .await
            .map_err(|_| ApiError::not_found())?;
        let meta = tokio::fs::metadata(&path)
            .await
            .map_err(|_| ApiError::not_found())?;
        if !meta.is_file() {
            return Err(ApiError::not_found());
        }
        Ok(Self {
            path,
            bytes: meta.len(),
            modified: meta.modified().map_err(|_| ApiError::not_found())?,
        })
    }
}
async fn current(
    state: &AppState,
    headers: &HeaderMap,
    uid: i64,
    id: i64,
    identity: &Identity,
) -> ApiResult<()> {
    let user = authenticated(state, headers).await?;
    if user.id != uid {
        return Err(ApiError::unauthorized());
    }
    eligible(state, uid).await?;
    let path = authorized_media_path(state, uid, id).await?;
    if Identity::read(&path).await? != *identity {
        return Err(ApiError::not_found());
    }
    Ok(())
}
fn same_origin_download(headers: &HeaderMap) -> ApiResult<()> {
    // Browsers advertise the initiating context. Avoid automatic cross-origin/same-site
    // navigations even where a SameSite cookie could apply. Non-browser clients omit it.
    if let Some(value) = headers.get("sec-fetch-site") {
        if !matches!(value.to_str().ok(), Some("same-origin" | "none")) {
            return Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "Same-origin download required",
            ));
        }
    }
    Ok(())
}
pub(crate) async fn download(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
    method: Method,
) -> ApiResult<Response> {
    same_origin_download(&headers)?;
    let user = authenticated(&state, &headers).await?;
    eligible(&state, user.id).await?;
    let path = authorized_media_path(&state, user.id, id).await?;
    let mime = media_mime(&path).ok_or_else(ApiError::not_found)?;
    let identity = Identity::read(&path).await?;
    if !(1..=MAX_FILE).contains(&identity.bytes) {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Offline download file exceeds allowed size",
        ));
    }
    let len = identity.bytes;
    let mut file = tokio::fs::File::open(&identity.path)
        .await
        .map_err(|_| ApiError::not_found())?;
    let meta = file.metadata().await.map_err(|_| ApiError::not_found())?;
    if !meta.is_file() || meta.len() != len || meta.modified().ok() != Some(identity.modified) {
        return Err(ApiError::not_found());
    }
    let fname = attachment_name(&path, id);
    let mut builder = Response::builder()
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{fname}\""),
        );
    let (start, count) = if let Some(range) = headers.get(header::RANGE) {
        if headers.get_all(header::RANGE).iter().count() != 1 {
            return Ok(invalid_range(len));
        }
        let (start, end) = match range.to_str().ok().and_then(|r| parse_range(r, len).ok()) {
            Some(value) => value,
            None => return Ok(invalid_range(len)),
        };
        builder = builder
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{len}"));
        (start, end - start + 1)
    } else {
        builder = builder.status(StatusCode::OK);
        (0, len)
    };
    current(&state, &headers, user.id, id, &identity).await?;
    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        let lease = state.downloads.acquire(user.id)?;
        file.seek(io::SeekFrom::Start(start))
            .await
            .map_err(|_| ApiError::internal())?;
        // At most one queued chunk, plus network buffers. Never cache or collect the body.
        // Recheck policy, session, ACL and source during a long transfer. Errors truncate the
        // HTTP response; any bytes already received cannot be recalled.
        let (tx, rx) = mpsc::channel::<Result<Vec<u8>, io::Error>>(1);
        tokio::spawn(async move {
            let _lease = lease;
            let deadline = tokio::time::Instant::now() + MAX_TRANSFER;
            let transfer = async {
                let mut last = Instant::now();
                let mut remain = count;
                let mut buf = vec![0u8; CHUNK];
                while remain > 0 {
                    if last.elapsed() >= RECHECK {
                        current(&state, &headers, user.id, id, &identity)
                            .await
                            .map_err(|_| io::Error::other("Download access changed"))?;
                        last = Instant::now();
                    }
                    // Wait for receiver capacity with a periodic permission check, even if slow.
                    let permit = loop {
                        tokio::select! {
                            result=tx.reserve()=>break result.map_err(|_|io::Error::other("Download closed"))?,
                            _=tokio::time::sleep(RECHECK)=>{
                                current(&state,&headers,user.id,id,&identity).await.map_err(|_|io::Error::other("Download access changed"))?;
                                last=Instant::now();
                            }
                        }
                    };
                    let n = remain.min(CHUNK as u64) as usize;
                    file.read_exact(&mut buf[..n]).await?;
                    permit.send(Ok(buf[..n].to_vec()));
                    remain -= n as u64;
                }
                Ok::<(), io::Error>(())
            };
            let result = tokio::time::timeout_at(deadline, transfer).await;
            if !matches!(result, Ok(Ok(()))) {
                // Error or close signals incomplete Content-Length, not a successful full save.
                let _ = tx.try_send(Err(io::Error::other("Download interrupted")));
            }
        });
        Body::from_stream(ReceiverStream::new(rx))
    };
    builder
        .header(header::CONTENT_LENGTH, count.to_string())
        .body(body)
        .map_err(|_| ApiError::internal())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filename_and_limits() {
        assert_eq!(
            attachment_name(Path::new("CON.mp4"), 7),
            "Hambone-7-CON.mp4"
        );
        let name = attachment_name(Path::new("bad\"header;\n.mp4"), 8);
        assert!(!name.contains(['"', ';', '\n', '\r', '/', '\\']));
        let m = Manager::default();
        let a = m.acquire(1).unwrap();
        assert!(m.acquire(1).is_err());
        let b = m.acquire(2).unwrap();
        assert!(m.acquire(3).is_err());
        drop(a);
        drop(b);
        for _ in 1..STARTS {
            drop(m.acquire(1).unwrap());
        }
        assert!(m.acquire(1).is_err());
    }
}
