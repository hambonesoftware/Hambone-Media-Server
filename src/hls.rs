//! Authenticated, bounded, multi-variant HLS VOD preparation.
//! No user-supplied paths, encoder parameters, URLs, shell, or output filenames.
use super::{
    authenticated, authorized_media_path, new_token, transcode, ApiError, ApiResult, AppState,
};
use axum::{
    body::Body,
    extract::{Path as AxPath, State},
    http::{header, HeaderMap, Method, StatusCode},
    response::Response,
    Json,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
use tempfile::TempDir;
use tokio::{
    process::{Child, Command},
    sync::{watch, OwnedSemaphorePermit, Semaphore},
    time::Instant,
};
use tokio_stream::StreamExt;
use tokio_util::io::ReaderStream;

const MAX_JOBS: usize = 2;
const MAX_WINDOW_SECONDS: u64 = 7200;
const MAX_START_MS: u64 = 86_400_000;
const MAX_JOB_BYTES: u64 = 9 * 1024 * 1024 * 1024;
const MAX_FILES: usize = 6000;
const MAX_SEGMENTS: usize = 1801;
const MAX_PLAYLIST_BYTES: u64 = 1024 * 1024;
const MAX_WALL: Duration = Duration::from_secs(3600);
const READY_TTL: Duration = Duration::from_secs(15 * 60);
const FAILED_TTL: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub(crate) struct HlsManager {
    jobs: Arc<Mutex<HashMap<String, Arc<Job>>>>,
    slots: Arc<Semaphore>,
}
impl HlsManager {
    pub(crate) fn new() -> Self {
        Self {
            jobs: Arc::new(Mutex::new(HashMap::new())),
            slots: Arc::new(Semaphore::new(MAX_JOBS)),
        }
    }
    pub(crate) fn diagnostics(&self) -> ApiResult<(usize, usize, usize)> {
        // Never hold the manager lock while acquiring an individual job lock.
        let jobs: Vec<_> = self
            .jobs
            .lock()
            .map_err(|_| ApiError::internal())?
            .values()
            .cloned()
            .collect();
        let (mut preparing, mut ready, mut failed) = (0usize, 0usize, 0usize);
        for job in jobs {
            let state = job.progress.lock().map_err(|_| ApiError::internal())?;
            match &state.phase {
                Phase::Ready(_) | Phase::Incremental(_, _, true) => ready += 1,
                Phase::Failed(_) => failed += 1,
                _ => preparing += 1,
            }
        }
        Ok((preparing, ready, failed))
    }
    fn lookup(&self, id: &str, user_id: i64) -> ApiResult<Arc<Job>> {
        // Job identifiers are random URL-safe IDs, not session credentials.
        if id.len() != 43
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(missing());
        }
        self.jobs
            .lock()
            .map_err(|_| ApiError::internal())?
            .get(id)
            .filter(|job| job.owner == user_id)
            .cloned()
            .ok_or_else(missing)
    }
    fn remove(&self, job: &Arc<Job>) {
        if let Ok(mut jobs) = self.jobs.lock() {
            if jobs.get(&job.id).is_some_and(|j| Arc::ptr_eq(j, job)) {
                jobs.remove(&job.id);
            }
        }
        job.cancel.send_replace(true);
    }
}
fn missing() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "HLS job or asset not found")
}
fn not_ready() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "HLS variants are not ready")
}
fn failed() -> ApiError {
    ApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "HLS encoding or output validation failed",
    )
}
fn limit() -> ApiError {
    ApiError::new(StatusCode::INSUFFICIENT_STORAGE, "HLS cache limit exceeded")
}
fn cancelled() -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "HLS job cancelled")
}
#[derive(Clone, Copy, Debug)]
enum Profile {
    Low,
    High,
    FullHd,
}
impl Profile {
    fn name(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::High => "high",
            Self::FullHd => "fullhd",
        }
    }
    fn resolution(self) -> (u32, u32) {
        match self {
            Self::Low => (640, 360),
            Self::High => (1280, 720),
            Self::FullHd => (1920, 1080),
        }
    }
    fn bitrates(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Low => ("700k", "900k", "1800k"),
            Self::High => ("2200k", "2500k", "5000k"),
            Self::FullHd => ("4500k", "5000k", "10000k"),
        }
    }
    fn floor_bandwidth(self) -> u64 {
        match self {
            Self::Low => 1_150_000,
            Self::High => 2_950_000,
            Self::FullHd => 5_750_000,
        }
    }
    fn level(self) -> &'static str {
        match self {
            Self::Low | Self::High => "3.1",
            Self::FullHd => "4.0",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        match s {
            "low" => Some(Self::Low),
            "high" => Some(Self::High),
            "fullhd" => Some(Self::FullHd),
            _ => None,
        }
    }
}
const PROFILES: [Profile; 3] = [Profile::Low, Profile::High, Profile::FullHd];
struct Variant {
    playlist: String,
    segments: HashSet<String>,
    segment_identity: HashMap<String, (u64, SystemTime)>,
    durations: Vec<f64>,
    bandwidth: u64,
}
struct Manifest {
    master: String,
    low: Variant,
    high: Variant,
    fullhd: Variant,
}
impl Manifest {
    fn variant(&self, p: Profile) -> &Variant {
        match p {
            Profile::Low => &self.low,
            Profile::High => &self.high,
            Profile::FullHd => &self.fullhd,
        }
    }
}
enum Phase {
    EncodingLow,
    EncodingHigh,
    EncodingFullHd,
    Ready(Manifest),
    Incremental(Profile, Variant, bool),
    Failed(&'static str),
}
struct JobState {
    phase: Phase,
    last_access: Instant,
}
struct Job {
    id: String,
    owner: i64,
    media_id: i64,
    start_ms: u64,
    audio_stream: Option<u32>,
    source: Option<SourceIdentity>,
    mode: Option<Profile>,
    directory: TempDir,
    progress: Mutex<JobState>,
    cancel: watch::Sender<bool>,
    _slot: OwnedSemaphorePermit,
}
#[derive(Serialize)]
pub(crate) struct JobView {
    job_id: String,
    media_id: i64,
    start_ms: u64,
    audio_stream: Option<u32>,
    state: &'static str,
    master_url: Option<String>,
    mode: &'static str,
    profile: Option<&'static str>,
    error: Option<&'static str>,
}
impl Job {
    fn view(&self) -> ApiResult<JobView> {
        let mut state = self.progress.lock().map_err(|_| ApiError::internal())?;
        state.last_access = Instant::now();
        let (label, url, error) = match &state.phase {
            Phase::EncodingLow => ("encoding_low", None, None),
            Phase::EncodingHigh => ("encoding_high", None, None),
            Phase::EncodingFullHd => ("encoding_fullhd", None, None),
            Phase::Ready(_) => (
                "ready",
                Some(format!("/api/hls/{}/master.m3u8", self.id)),
                None,
            ),
            Phase::Incremental(_, _, complete) => (
                if *complete { "ready" } else { "streaming" },
                Some(format!("/api/hls/{}/master.m3u8", self.id)),
                None,
            ),
            Phase::Failed(message) => ("failed", None, Some(*message)),
        };
        Ok(JobView {
            job_id: self.id.clone(),
            media_id: self.media_id,
            start_ms: self.start_ms,
            audio_stream: self.audio_stream,
            state: label,
            master_url: url,
            mode: if self.mode.is_some() {
                "incremental"
            } else {
                "prepared-vod"
            },
            profile: self.mode.map(Profile::name),
            error,
        })
    }
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StartOptions {
    start_ms: Option<u64>,
    audio_stream: Option<u32>,
    mode: Option<String>,
    profile: Option<String>,
}
#[derive(Serialize)]
pub(crate) struct HlsCapabilities {
    configured: bool,
    profiles: [&'static str; 3],
    mode: &'static str,
    modes: [&'static str; 2],
    max_jobs: usize,
    max_window_seconds: u64,
    max_job_bytes: u64,
    ready_idle_seconds: u64,
}
pub(crate) async fn capabilities(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<HlsCapabilities>> {
    authenticated(&state, &headers).await?;
    Ok(Json(HlsCapabilities {
        configured: state.transcoder.executable().is_ok(),
        profiles: [
            "640x360-h264-aac",
            "1280x720-h264-aac",
            "1920x1080-h264-aac",
        ],
        mode: "prepared-vod",
        modes: ["prepared-vod", "incremental"],
        max_jobs: MAX_JOBS,
        max_window_seconds: MAX_WINDOW_SECONDS,
        max_job_bytes: MAX_JOB_BYTES,
        ready_idle_seconds: READY_TTL.as_secs(),
    }))
}
pub(crate) async fn start(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
    Json(options): Json<StartOptions>,
) -> ApiResult<(StatusCode, Json<JobView>)> {
    let user = authenticated(&state, &headers).await?;
    let path = authorized_media_path(&state, user.id, id).await?;
    let offset = options.start_ms.unwrap_or(0);
    if offset > MAX_START_MS {
        return Err(ApiError::bad("start_ms exceeds 24 hours"));
    }
    video_demuxer(&path)?;
    super::probe::validate_audio_stream(&state.probe, &path, options.audio_stream).await?;
    let mode = match options.mode.as_deref().unwrap_or("prepared-vod") {
        "prepared-vod" if options.profile.is_none() => None,
        "incremental" => Some(
            Profile::parse(options.profile.as_deref().unwrap_or("low"))
                .ok_or_else(|| ApiError::bad("Unknown HLS profile"))?,
        ),
        _ => return Err(ApiError::bad("Invalid HLS mode or profile")),
    };
    let source = SourceIdentity::read(&path)?;
    let executable = state.transcoder.executable()?;
    let slot = state
        .hls
        .slots
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError::busy())?;
    // Shared with the progressive fMP4 transcoder. One encoder process per job.
    let encoder = state.transcoder.acquire_permit()?;
    let (job, rx) = make_job_with_mode(
        &state.hls,
        user.id,
        id,
        offset,
        options.audio_stream,
        slot,
        mode,
        Some(source),
    )?;
    let view = job.view()?;
    tokio::spawn(generate(
        state.clone(),
        job.clone(),
        rx,
        executable,
        path,
        encoder,
    ));
    tokio::spawn(expire(state, job));
    Ok((StatusCode::ACCEPTED, Json(view)))
}
#[cfg(test)]
fn make_job(
    manager: &HlsManager,
    owner: i64,
    media_id: i64,
    start_ms: u64,
    audio_stream: Option<u32>,
    slot: OwnedSemaphorePermit,
) -> ApiResult<(Arc<Job>, watch::Receiver<bool>)> {
    make_job_with_mode(
        manager,
        owner,
        media_id,
        start_ms,
        audio_stream,
        slot,
        None,
        None,
    )
}
#[derive(Clone, PartialEq, Eq)]
struct SourceIdentity {
    path: PathBuf,
    length: u64,
    modified: SystemTime,
}
impl SourceIdentity {
    fn read(path: &Path) -> ApiResult<Self> {
        let path = std::fs::canonicalize(path).map_err(|_| missing())?;
        let m = std::fs::metadata(&path).map_err(|_| missing())?;
        if !m.is_file() {
            return Err(missing());
        }
        Ok(Self {
            path,
            length: m.len(),
            modified: m.modified().map_err(|_| missing())?,
        })
    }
}
#[allow(clippy::too_many_arguments)]
fn make_job_with_mode(
    manager: &HlsManager,
    owner: i64,
    media_id: i64,
    start_ms: u64,
    audio_stream: Option<u32>,
    slot: OwnedSemaphorePermit,
    mode: Option<Profile>,
    source: Option<SourceIdentity>,
) -> ApiResult<(Arc<Job>, watch::Receiver<bool>)> {
    // System temporary directories are unique and not publicly served. Keep the TempDir guard
    // alive until both the worker and all active asset response streams have released the job.
    let directory = tempfile::Builder::new()
        .prefix("hambone-hls-")
        .tempdir()
        .map_err(|_| ApiError::internal())?;
    let (cancel, rx) = watch::channel(false);
    let job = Arc::new(Job {
        id: new_token(),
        owner,
        media_id,
        start_ms,
        audio_stream,
        source,
        mode,
        directory,
        progress: Mutex::new(JobState {
            phase: match mode {
                Some(Profile::High) => Phase::EncodingHigh,
                Some(Profile::FullHd) => Phase::EncodingFullHd,
                _ => Phase::EncodingLow,
            },
            last_access: Instant::now(),
        }),
        cancel,
        _slot: slot,
    });
    let mut jobs = manager.jobs.lock().map_err(|_| ApiError::internal())?;
    if jobs.contains_key(&job.id) {
        return Err(ApiError::internal());
    }
    jobs.insert(job.id.clone(), job.clone());
    Ok((job, rx))
}
async fn checked_job(state: &AppState, headers: &HeaderMap, id: &str) -> ApiResult<Arc<Job>> {
    let user = authenticated(state, headers).await?;
    let job = state.hls.lookup(id, user.id)?;
    // Re-check current library membership/ACL and present source, not merely the original job owner.
    let path = match authorized_media_path(state, user.id, job.media_id).await {
        Ok(path) => path,
        Err(e) => {
            state.hls.remove(&job);
            return Err(e);
        }
    };
    if !source_matches(&job, &path) {
        state.hls.remove(&job);
        return Err(missing());
    }
    if *job.cancel.borrow() {
        return Err(missing());
    }
    Ok(job)
}
pub(crate) async fn status(
    State(state): State<AppState>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
) -> ApiResult<Json<JobView>> {
    Ok(Json(checked_job(&state, &headers, &id).await?.view()?))
}
pub(crate) async fn cancel(
    State(state): State<AppState>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    let user = authenticated(&state, &headers).await?;
    // The owner can cancel a job even if the source or ACL has since been removed.
    let job = state.hls.lookup(&id, user.id)?;
    state.hls.remove(&job);
    Ok(StatusCode::NO_CONTENT)
}
async fn expire(app: AppState, job: Arc<Job>) {
    let manager = app.hls.clone();
    let mut cancel = job.cancel.subscribe();
    loop {
        if *cancel.borrow() {
            manager.remove(&job);
            return;
        }
        tokio::select! {
            _=tokio::time::sleep(Duration::from_secs(10))=>{},
            _=cancel.changed()=>{manager.remove(&job);return;},
        }
        if *cancel.borrow() {
            return;
        }
        if !current_source(&app, &job).await {
            manager.remove(&job);
            return;
        }
        let state = match job.progress.lock() {
            Ok(s) => s,
            Err(_) => {
                manager.remove(&job);
                return;
            }
        };
        let expired = match &state.phase {
            Phase::Ready(_) | Phase::Incremental(_, _, true) => {
                state.last_access.elapsed() >= READY_TTL
            }
            Phase::Failed(_) => state.last_access.elapsed() >= FAILED_TTL,
            _ => state.last_access.elapsed() >= READY_TTL,
        };
        drop(state);
        if expired {
            manager.remove(&job);
            return;
        }
    }
}
fn response(content_type: &str, body: Body, length: u64) -> ApiResult<Response> {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_LENGTH, length.to_string())
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::ACCEPT_RANGES, "none")
        .body(body)
        .map_err(|_| ApiError::internal())
}
pub(crate) async fn master(
    State(state): State<AppState>,
    AxPath(id): AxPath<String>,
    headers: HeaderMap,
    method: Method,
) -> ApiResult<Response> {
    let job = checked_job(&state, &headers, &id).await?;
    let text = {
        let mut st = job.progress.lock().map_err(|_| ApiError::internal())?;
        st.last_access = Instant::now();
        match &st.phase {
            Phase::Ready(m) => m.master.clone(),
            Phase::Incremental(p, _, _) => incremental_master(*p),
            _ => return Err(not_ready()),
        }
    };
    let length = text.len() as u64;
    response(
        "application/vnd.apple.mpegurl",
        if method == Method::HEAD {
            Body::empty()
        } else {
            Body::from(text)
        },
        length,
    )
}
fn safe_segment(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 12
        && b.starts_with(b"seg_")
        && b.ends_with(b".ts")
        && b[4..9].iter().all(u8::is_ascii_digit)
}
pub(crate) async fn asset(
    State(state): State<AppState>,
    AxPath((id, profile, file)): AxPath<(String, String, String)>,
    headers: HeaderMap,
    method: Method,
) -> ApiResult<Response> {
    let job = checked_job(&state, &headers, &id).await?;
    let p = Profile::parse(&profile).ok_or_else(missing)?;
    let (playlist, identity) = {
        let mut st = job.progress.lock().map_err(|_| ApiError::internal())?;
        st.last_access = Instant::now();
        let variant = match &st.phase {
            Phase::Ready(m) => m.variant(p),
            Phase::Incremental(q, v, _) if q.name() == p.name() => v,
            Phase::Incremental(_, _, _) => return Err(missing()),
            _ => return Err(not_ready()),
        };
        if file == "index.m3u8" {
            (Some(variant.playlist.clone()), None)
        } else if safe_segment(&file) && variant.segments.contains(&file) {
            (None, variant.segment_identity.get(&file).copied())
        } else {
            return Err(missing());
        }
    };
    if let Some(text) = playlist {
        let length = text.len() as u64;
        return response(
            "application/vnd.apple.mpegurl",
            if method == Method::HEAD {
                Body::empty()
            } else {
                Body::from(text)
            },
            length,
        );
    }
    let variant_dir = job.directory.path().join(p.name());
    let base = tokio::fs::canonicalize(&variant_dir)
        .await
        .map_err(|_| missing())?;
    let path = tokio::fs::canonicalize(variant_dir.join(&file))
        .await
        .map_err(|_| missing())?;
    if !path.starts_with(&base) {
        return Err(missing());
    }
    let data = tokio::fs::File::open(path).await.map_err(|_| missing())?;
    let meta = data.metadata().await.map_err(|_| missing())?;
    if !meta.is_file()
        || identity
            .is_some_and(|(len, mtime)| meta.len() != len || meta.modified().ok() != Some(mtime))
    {
        return Err(missing());
    }
    let size = meta.len();
    // Hold an Arc lease through the response so deleting/expiring a job does not unlink a file
    // still being sent (especially on Windows). Subsequent HTTP requests require authorization again.
    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        Body::from_stream(ReaderStream::new(data).map(move |packet| {
            let _lease = &job;
            packet
        }))
    };
    response("video/mp2t", body, size)
}
fn video_demuxer(path: &Path) -> ApiResult<&'static str> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !["mp4", "m4v", "mov", "mkv", "webm", "avi"].contains(&ext.as_str()) {
        return Err(ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "HLS requires a supported video file",
        ));
    }
    transcode::demuxer(path).ok_or_else(failed)
}
fn offset_seconds(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}
#[cfg(test)]
fn arguments(path: &Path, start_ms: u64, p: Profile) -> ApiResult<Vec<OsString>> {
    arguments_with_audio(path, start_ms, p, None)
}
fn arguments_with_audio(
    path: &Path,
    start_ms: u64,
    p: Profile,
    audio_stream: Option<u32>,
) -> ApiResult<Vec<OsString>> {
    if start_ms > MAX_START_MS {
        return Err(ApiError::bad("start_ms exceeds 24 hours"));
    }
    let format = video_demuxer(path)?;
    let (w, h) = p.resolution();
    let (bitrate, maxrate, bufsize) = p.bitrates();
    let filter=format!("scale={w}:{h}:force_original_aspect_ratio=decrease:force_divisible_by=2,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1");
    let mut args: Vec<OsString> = [
        "-hide_banner",
        "-nostdin",
        "-loglevel",
        "error",
        "-max_alloc",
        "268435456",
        "-max_pixels",
        "16777216",
        "-filter_threads",
        "1",
        "-threads",
        "2",
        "-protocol_whitelist",
        "file",
        "-f",
        format,
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    if format == "mov" {
        args.extend(
            ["-enable_drefs", "0", "-use_absolute_path", "0"]
                .into_iter()
                .map(OsString::from),
        );
    }
    args.extend([
        OsString::from("-ss"),
        OsString::from(offset_seconds(start_ms)),
        OsString::from("-i"),
        path.as_os_str().to_owned(),
    ]);
    args.extend(["-map", "0:V:0", "-map"].into_iter().map(OsString::from));
    args.push(super::probe::audio_map(audio_stream));
    args.extend(
        [
            "-sn",
            "-dn",
            "-map_metadata",
            "-1",
            "-map_chapters",
            "-1",
            "-threads",
            "2",
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-pix_fmt",
            "yuv420p",
            "-profile:v",
            "main",
            "-level:v",
            p.level(),
            "-b:v",
            bitrate,
            "-maxrate",
            maxrate,
            "-bufsize",
            bufsize,
            "-r",
            "30",
            "-g",
            "120",
            "-keyint_min",
            "120",
            "-sc_threshold",
            "0",
            "-flags",
            "+cgop",
            "-force_key_frames",
            "expr:gte(t,n_forced*4)",
            "-vf",
        ]
        .into_iter()
        .map(OsString::from),
    );
    args.push(OsString::from(filter));
    args.extend(
        [
            "-c:a", "aac", "-b:a", "128k", "-ar", "48000", "-ac", "2", "-t",
        ]
        .into_iter()
        .map(OsString::from),
    );
    args.push(OsString::from(MAX_WINDOW_SECONDS.to_string()));
    args.extend(
        [
            "-f",
            "hls",
            "-hls_time",
            "4",
            "-hls_playlist_type",
            "vod",
            "-hls_flags",
            "independent_segments",
            "-hls_segment_type",
            "mpegts",
            "-hls_segment_filename",
            "seg_%05d.ts",
            "index.m3u8",
        ]
        .into_iter()
        .map(OsString::from),
    );
    Ok(args)
}
fn check_storage(root: &Path) -> ApiResult<()> {
    let mut size = 0u64;
    for (i, entry) in walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .enumerate()
    {
        if i >= MAX_FILES {
            return Err(limit());
        }
        let entry = entry.map_err(|_| ApiError::internal())?;
        if entry.file_type().is_symlink() {
            return Err(failed());
        }
        if entry.file_type().is_file() {
            size = size
                .checked_add(entry.metadata().map_err(|_| ApiError::internal())?.len())
                .ok_or_else(limit)?;
            if size > MAX_JOB_BYTES {
                return Err(limit());
            }
        }
    }
    Ok(())
}
async fn storage(root: PathBuf) -> ApiResult<()> {
    tokio::task::spawn_blocking(move || check_storage(&root))
        .await
        .map_err(|_| ApiError::internal())?
}
async fn terminate(child: &mut Child) {
    let _ = child.start_kill();
    let _ = child.wait().await;
}
async fn encode(
    root: &Path,
    executable: &Path,
    input: &Path,
    start_ms: u64,
    p: Profile,
    audio_stream: Option<u32>,
    cancel: &mut watch::Receiver<bool>,
    deadline: Instant,
) -> ApiResult<()> {
    if *cancel.borrow() {
        return Err(cancelled());
    }
    if Instant::now() >= deadline {
        return Err(failed());
    }
    let dir = root.join(p.name());
    tokio::fs::create_dir(&dir)
        .await
        .map_err(|_| ApiError::internal())?;
    let args = arguments_with_audio(input, start_ms, p, audio_stream)?;
    let mut child = Command::new(executable)
        .args(args)
        .current_dir(dir)
        .env_remove("FFREPORT")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "FFmpeg launch failed"))?;
    let result = loop {
        tokio::select! {
            changed=cancel.changed()=>{let _=changed;break Err(cancelled())},
            done=child.wait()=>{break match done{Ok(s) if s.success()=>Ok(()),_=>Err(failed())}},
            _=tokio::time::sleep_until(deadline)=>{break Err(failed())},
            _=tokio::time::sleep(POLL)=>{
                // Soft quota: bounds observed bytes and file count; a currently-writing segment
                // may overshoot before the poll. Use OS disk quotas for a hard storage ceiling.
                if let Err(err)=storage(root.to_owned()).await{break Err(err)}
            }
        }
    };
    if result.is_err() {
        terminate(&mut child).await;
    }
    result?;
    storage(root.to_owned()).await
}
fn parse_variant(root: &Path, p: Profile) -> ApiResult<Variant> {
    parse_snapshot(root, p, false).map(|(v, _)| v)
}
fn parse_snapshot(root: &Path, p: Profile, event: bool) -> ApiResult<(Variant, bool)> {
    let dir = root.join(p.name());
    let path = dir.join("index.m3u8");
    let meta = std::fs::symlink_metadata(&path).map_err(|_| failed())?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err(failed());
    }
    let size = meta.len();
    if size == 0 || size > MAX_PLAYLIST_BYTES {
        return Err(failed());
    }
    let text = std::fs::read_to_string(&path).map_err(|_| failed())?;
    if text.len() as u64 > MAX_PLAYLIST_BYTES {
        return Err(failed());
    }
    let mut lines = text.lines();
    if lines.next() != Some("#EXTM3U") {
        return Err(failed());
    }
    let mut segments = HashSet::new();
    let mut segment_identity = HashMap::new();
    let mut target = false;
    let mut sequence = false;
    let mut version = false;
    let mut durations = Vec::new();
    let mut pending: Option<f64> = None;
    let mut independent = false;
    let mut vod = false;
    let mut ended = false;
    let mut bandwidth = p.floor_bandwidth();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if ended {
            return Err(failed());
        }
        if let Some(value) = line.strip_prefix("#EXTINF:") {
            if pending.is_some() {
                return Err(failed());
            }
            let (duration, title) = value.split_once(',').ok_or_else(failed)?;
            let d: f64 = duration.parse().map_err(|_| failed())?;
            if !title.is_empty() || !d.is_finite() || d <= 0.0 || d > 8.0 {
                return Err(failed());
            }
            pending = Some(d);
        } else if line == "#EXT-X-INDEPENDENT-SEGMENTS" {
            independent = true
        } else if line
            == if event {
                "#EXT-X-PLAYLIST-TYPE:EVENT"
            } else {
                "#EXT-X-PLAYLIST-TYPE:VOD"
            }
        {
            vod = true
        } else if line == "#EXT-X-ENDLIST" {
            if pending.is_some() {
                return Err(failed());
            }
            ended = true
        } else if line == "#EXT-X-MEDIA-SEQUENCE:0" {
            if event && sequence {
                return Err(failed());
            }
            sequence = true;
        } else if let Some(n) = line.strip_prefix("#EXT-X-VERSION:") {
            if n.parse::<u32>().is_err() || (event && version) {
                return Err(failed());
            }
            version = true;
        } else if let Some(n) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            if !n.parse::<u32>().is_ok_and(|v| (1..=8).contains(&v)) || (event && target) {
                return Err(failed());
            }
            target = true;
        } else {
            // No URI-bearing tags, network/file URLs, query strings, path separators, or unexpected tags.
            if !safe_segment(line)
                || line != format!("seg_{:05}.ts", durations.len())
                || durations.len() >= MAX_SEGMENTS
            {
                return Err(failed());
            }
            let duration = pending.take().ok_or_else(failed)?;
            let segment = dir.join(line);
            let meta = std::fs::symlink_metadata(&segment).map_err(|_| failed())?;
            if !meta.is_file() || meta.file_type().is_symlink() || meta.len() == 0 {
                return Err(failed());
            }
            if event {
                use std::io::Read;
                let mut sync = [0u8; 1];
                if meta.len() < 188
                    || meta.len() % 188 != 0
                    || std::fs::File::open(&segment)
                        .and_then(|mut f| f.read_exact(&mut sync))
                        .is_err()
                    || sync[0] != 0x47
                {
                    return Err(failed());
                }
            }
            if event {
                segment_identity.insert(
                    line.to_owned(),
                    (meta.len(), meta.modified().map_err(|_| failed())?),
                );
            }
            bandwidth = bandwidth.max((meta.len() as f64 * 8.0 / duration * 1.1).ceil() as u64);
            durations.push(duration);
            segments.insert(line.to_owned());
        }
    }
    if pending.is_some()
        || !independent
        || !vod
        || (!event && !ended)
        || (event && !(target && sequence && version))
        || segments.is_empty()
        || durations.iter().sum::<f64>() > MAX_WINDOW_SECONDS as f64 + 2.0
    {
        return Err(failed());
    }
    let text = if event {
        text.replacen(
            "#EXTM3U\n",
            "#EXTM3U\n#EXT-X-START:TIME-OFFSET=0,PRECISE=YES\n",
            1,
        )
    } else {
        text
    };
    Ok((
        Variant {
            playlist: text,
            segments,
            segment_identity,
            durations,
            bandwidth,
        },
        ended,
    ))
}
fn manifest(root: &Path) -> ApiResult<Manifest> {
    check_storage(root)?;
    let low = parse_variant(root, Profile::Low)?;
    let high = parse_variant(root, Profile::High)?;
    let fullhd = parse_variant(root, Profile::FullHd)?;
    // All renditions use identical 30-fps timing and closed four-second GOPs.
    for candidate in [&high, &fullhd] {
        if low.durations.len() != candidate.durations.len()
            || low
                .durations
                .iter()
                .zip(&candidate.durations)
                .any(|(a, b)| (a - b).abs() > 0.1)
        {
            return Err(failed());
        }
    }
    let mut result = Manifest {
        master: String::from("#EXTM3U\n#EXT-X-VERSION:6\n#EXT-X-INDEPENDENT-SEGMENTS\n"),
        low,
        high,
        fullhd,
    };
    for p in PROFILES {
        let (w, h) = p.resolution();
        let bandwidth = result.variant(p).bandwidth;
        result.master.push_str(&format!(
            "#EXT-X-STREAM-INF:BANDWIDTH={bandwidth},RESOLUTION={w}x{h},FRAME-RATE=30.000\n{}/index.m3u8\n",
            p.name()
        ));
    }
    Ok(result)
}
async fn prepare(
    job: &Arc<Job>,
    mut cancel: watch::Receiver<bool>,
    executable: &Path,
    input: &Path,
) -> ApiResult<Manifest> {
    let deadline = Instant::now() + MAX_WALL;
    for p in PROFILES {
        if *cancel.borrow() {
            return Err(cancelled());
        }
        {
            let mut st = job.progress.lock().map_err(|_| ApiError::internal())?;
            st.phase = match p {
                Profile::Low => Phase::EncodingLow,
                Profile::High => Phase::EncodingHigh,
                Profile::FullHd => Phase::EncodingFullHd,
            };
        }
        encode(
            job.directory.path(),
            executable,
            input,
            job.start_ms,
            p,
            job.audio_stream,
            &mut cancel,
            deadline,
        )
        .await?;
    }
    if *cancel.borrow() {
        return Err(cancelled());
    }
    let root = job.directory.path().to_owned();
    tokio::task::spawn_blocking(move || manifest(&root))
        .await
        .map_err(|_| ApiError::internal())?
}
fn source_matches(job: &Job, path: &Path) -> bool {
    job.source
        .as_ref()
        .is_none_or(|expected| SourceIdentity::read(path).is_ok_and(|actual| &actual == expected))
}
async fn current_source(state: &AppState, job: &Job) -> bool {
    authorized_media_path(state, job.owner, job.media_id)
        .await
        .is_ok_and(|path| source_matches(job, &path))
}
fn incremental_master(p: Profile) -> String {
    let (w, h) = p.resolution();
    // Conservative fixed codec/rate envelope, not a fabricated adaptive ladder.
    format!("#EXTM3U\n#EXT-X-VERSION:6\n#EXT-X-INDEPENDENT-SEGMENTS\n#EXT-X-STREAM-INF:BANDWIDTH={},RESOLUTION={}x{},FRAME-RATE=30.000\n{}/index.m3u8\n",p.floor_bandwidth()*2,w,h,p.name())
}
async fn publish_snapshot(job: &Arc<Job>, p: Profile, complete: bool) -> ApiResult<()> {
    let root = job.directory.path().to_owned();
    let (variant, ended) = tokio::task::spawn_blocking(move || {
        check_storage(&root)?;
        parse_snapshot(&root, p, true)
    })
    .await
    .map_err(|_| ApiError::internal())??;
    if complete && !ended {
        return Err(failed());
    }
    let mut st = job.progress.lock().map_err(|_| ApiError::internal())?;
    if *job.cancel.borrow() {
        return Err(cancelled());
    }
    if let Phase::Incremental(_, previous, _) = &st.phase {
        // Event sequence cannot be rewritten: exact prefix durations and listed segment names.
        if variant.durations.len() < previous.durations.len()
            || !previous
                .durations
                .iter()
                .zip(&variant.durations)
                .all(|(a, b)| a == b)
            || !previous.segments.is_subset(&variant.segments)
            || previous
                .segment_identity
                .iter()
                .any(|(name, identity)| variant.segment_identity.get(name) != Some(identity))
        {
            return Err(failed());
        }
    }
    // Do not publish ENDLIST before the encoder has exited successfully.
    if !complete && ended {
        return Ok(());
    }
    st.phase = Phase::Incremental(p, variant, complete);
    Ok(())
}
async fn prepare_incremental(
    state: &AppState,
    job: &Arc<Job>,
    mut cancel: watch::Receiver<bool>,
    executable: &Path,
    input: &Path,
    p: Profile,
) -> ApiResult<()> {
    if *cancel.borrow() || !current_source(state, job).await {
        return Err(cancelled());
    }
    let root = job.directory.path();
    let dir = root.join(p.name());
    tokio::fs::create_dir(&dir)
        .await
        .map_err(|_| ApiError::internal())?;
    let mut args = arguments_with_audio(input, job.start_ms, p, job.audio_stream)?;
    for arg in &mut args {
        if arg == "vod" {
            *arg = OsString::from("event");
        } else if arg == "independent_segments" {
            *arg = OsString::from("independent_segments+temp_file");
        }
    }
    let mut child = Command::new(executable)
        .args(args)
        .current_dir(&dir)
        .env_remove("FFREPORT")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "FFmpeg launch failed"))?;
    let deadline = Instant::now() + MAX_WALL;
    let mut interval = tokio::time::interval(Duration::from_millis(350));
    let result = loop {
        tokio::select! {
            _=cancel.changed()=>break Err(cancelled()),
            _=tokio::time::sleep_until(deadline)=>break Err(failed()),
            done=child.wait()=>{
                break match done {Ok(s) if s.success() && current_source(state,job).await => publish_snapshot(job,p,true).await,_=>Err(failed())};
            }
            _=interval.tick()=>{
                if !current_source(state,job).await {break Err(cancelled());}
                if let Err(err)=storage(root.to_owned()).await {break Err(err);}
                // Before the first finalized segment FFmpeg hasn't published an index.
                // During a Windows atomic rename there may briefly be no index. Keep the last
                // validated immutable snapshot; never serve unchecked new bytes.
                if dir.join("index.m3u8").is_file() {
                    if let Err(err)=publish_snapshot(job,p,false).await {
                        if dir.join("index.m3u8").exists() {break Err(err);}
                    }
                }
            }
        }
    };
    if result.is_err() {
        terminate(&mut child).await;
    }
    result
}

async fn generate(
    state: AppState,
    job: Arc<Job>,
    cancel: watch::Receiver<bool>,
    executable: Arc<PathBuf>,
    input: PathBuf,
    _encoder: OwnedSemaphorePermit,
) {
    if let Some(profile) = job.mode {
        let result = prepare_incremental(&state, &job, cancel, &executable, &input, profile).await;
        if let Err(e) = result {
            if let Ok(mut st) = job.progress.lock() {
                st.phase = Phase::Failed(e.message);
                st.last_access = Instant::now();
            }
        }
        // TempDir lease remains valid for in-flight responses, including cancellation.
        return;
    }
    let result = prepare(&job, cancel, &executable, &input).await;
    let result = if *job.cancel.borrow() {
        Err(cancelled())
    } else {
        result
    };
    if result.is_err() {
        // This directory was uniquely created by this job; no client-supplied paths.
        let _ = tokio::fs::remove_dir_all(job.directory.path()).await;
    }
    if let Ok(mut st) = job.progress.lock() {
        st.phase = match result {
            Ok(m) => Phase::Ready(m),
            Err(e) => Phase::Failed(e.message),
        };
        st.last_access = Instant::now();
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inputs_and_output_names_are_strict() {
        assert!(safe_segment("seg_00000.ts"));
        for bad in [
            "../seg_00000.ts",
            "seg_1.ts",
            "https://host/seg_00000.ts",
            "seg_00000.ts?q=x",
            "seg_00000.m3u8",
            "/seg_00000.ts",
        ] {
            assert!(!safe_segment(bad));
        }
        assert!(arguments(Path::new("payload.m3u8"), 0, Profile::Low).is_err());
        assert!(arguments(Path::new("audio.mp3"), 0, Profile::Low).is_err());
        assert!(arguments(Path::new("movie.mp4"), MAX_START_MS + 1, Profile::High).is_err());
        let a = arguments(Path::new("movie name.mp4"), 12345, Profile::Low).unwrap();
        let a: Vec<_> = a.iter().map(|s| s.to_string_lossy().into_owned()).collect();
        assert!(a
            .windows(2)
            .any(|p| p[0] == "-protocol_whitelist" && p[1] == "file"));
        assert!(a.windows(2).any(|p| p[0] == "-ss" && p[1] == "12.345"));
        assert!(a
            .windows(2)
            .any(|p| p[0] == "-hls_segment_filename" && p[1] == "seg_%05d.ts"));
    }
    #[test]
    fn manifest_rejects_external_uris_and_hides_unlisted_files() {
        let root = tempfile::tempdir().unwrap();
        let low = root.path().join("low");
        std::fs::create_dir(&low).unwrap();
        let prefix="#EXTM3U\n#EXT-X-VERSION:6\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-INDEPENDENT-SEGMENTS\n#EXTINF:4.000000,\n";
        std::fs::write(
            low.join("index.m3u8"),
            format!("{prefix}https://example.invalid/seg_00000.ts\n#EXT-X-ENDLIST\n"),
        )
        .unwrap();
        assert!(parse_variant(root.path(), Profile::Low).is_err());
        std::fs::write(
            low.join("seg_00000.ts"),
            b"fake segment for manifest parser test only",
        )
        .unwrap();
        std::fs::write(
            low.join("index.m3u8"),
            format!("{prefix}seg_00000.ts\n#EXT-X-ENDLIST\n"),
        )
        .unwrap();
        let variant = parse_variant(root.path(), Profile::Low).unwrap();
        assert!(variant.segments.contains("seg_00000.ts"));
        assert!(!variant.segments.contains("seg_00001.ts"));
    }
    #[test]
    fn incremental_snapshot_requires_finalized_sequential_segments() {
        let root = tempfile::tempdir().unwrap();
        let low = root.path().join("low");
        std::fs::create_dir(&low).unwrap();
        let event="#EXTM3U\n#EXT-X-VERSION:6\n#EXT-X-TARGETDURATION:4\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-PLAYLIST-TYPE:EVENT\n#EXT-X-INDEPENDENT-SEGMENTS\n#EXTINF:4.000000,\n";
        let mut ts = [0; 188];
        ts[0] = 0x47;
        std::fs::write(low.join("seg_00000.ts.tmp"), ts).unwrap();
        let write =
            |s: &str| std::fs::write(low.join("index.m3u8"), format!("{event}{s}")).unwrap();
        write("seg_00000.ts\n");
        assert!(parse_snapshot(root.path(), Profile::Low, true).is_err());
        std::fs::rename(low.join("seg_00000.ts.tmp"), low.join("seg_00000.ts")).unwrap();
        let (v, complete) = parse_snapshot(root.path(), Profile::Low, true).unwrap();
        assert!(!complete && v.segments.len() == 1);
        assert!(v
            .playlist
            .contains("#EXT-X-START:TIME-OFFSET=0,PRECISE=YES"));
        for bad in [
            "https://example.invalid/a.ts\n",
            "../seg_00000.ts\n",
            "seg_00000.ts.tmp\n",
            "seg_00001.ts\n",
            "#EXT-X-KEY:METHOD=AES-128,URI=\"https://bad\"\nseg_00000.ts\n",
        ] {
            write(bad);
            assert!(parse_snapshot(root.path(), Profile::Low, true).is_err());
        }
        write("seg_00000.ts\n#EXT-X-ENDLIST\n");
        assert!(parse_snapshot(root.path(), Profile::Low, true).unwrap().1);
        std::fs::write(low.join("seg_00000.ts"), b"partial").unwrap();
        assert!(parse_snapshot(root.path(), Profile::Low, true).is_err());
    }
    #[tokio::test]
    async fn owner_slots_and_cancellation() {
        let manager = HlsManager::new();
        let (one, one_rx) = make_job(
            &manager,
            1,
            55,
            0,
            None,
            manager.slots.clone().try_acquire_owned().unwrap(),
        )
        .unwrap();
        let (two, _) = make_job(
            &manager,
            2,
            56,
            0,
            None,
            manager.slots.clone().try_acquire_owned().unwrap(),
        )
        .unwrap();
        assert!(manager.lookup(&one.id, 2).is_err());
        assert!(manager.lookup(&one.id, 1).is_ok());
        assert!(manager.slots.clone().try_acquire_owned().is_err());
        manager.remove(&one);
        assert!(*one_rx.borrow());
        assert!(manager.lookup(&one.id, 1).is_err());
        let dir = one.directory.path().to_owned();
        assert!(dir.exists());
        drop(one);
        assert!(!dir.exists());
        assert!(manager.slots.clone().try_acquire_owned().is_ok());
        manager.remove(&two);
        // No watch receiver remains after encoding, but cancellation persists.
        assert!(*two.cancel.borrow());
    }
    #[tokio::test]
    async fn real_hls_fixture_when_ffmpeg_configured() {
        let Some(exe) = std::env::var_os("HAMBONE_TEST_FFMPEG").map(PathBuf::from) else {
            eprintln!("SKIP real HLS fixture: set HAMBONE_TEST_FFMPEG");
            return;
        };
        let fixture = tempfile::tempdir().unwrap();
        let input = fixture.path().join("original.mkv");
        let generated = Command::new(&exe)
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=30",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=48000:cl=stereo",
                "-t",
                "9",
                "-c:v",
                "mpeg4",
                "-c:a",
                "pcm_s16le",
            ])
            .arg(&input)
            .stdin(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .output()
            .await
            .unwrap();
        assert!(
            generated.status.success(),
            "synthetic fixture failed: {}",
            String::from_utf8_lossy(&generated.stderr)
        );
        let manager = HlsManager::new();
        let (job, rx) = make_job(
            &manager,
            1,
            1,
            0,
            None,
            manager.slots.clone().try_acquire_owned().unwrap(),
        )
        .unwrap();
        let data = tokio::time::timeout_at(
            Instant::now() + Duration::from_secs(180),
            prepare(&job, rx, &exe, &input),
        )
        .await
        .expect("fixture completed")
        .unwrap();
        assert!(data.master.contains("low/index.m3u8") && data.master.contains("high/index.m3u8"));
        assert!(data.master.contains("fullhd/index.m3u8"));
        assert!(data.master.contains("RESOLUTION=1920x1080"));
        assert!(data.low.segments.len() >= 2);
        assert_eq!(data.low.segments.len(), data.high.segments.len());
        assert_eq!(data.low.segments.len(), data.fullhd.segments.len());
        for p in PROFILES {
            let first = job.directory.path().join(p.name()).join("seg_00000.ts");
            let bytes = std::fs::read(first).unwrap();
            assert_eq!(bytes[0], 0x47, "MPEG transport stream sync byte");
            // Decode the generated variant via FFmpeg, not merely inspect filenames.
            let result = Command::new(&exe)
                .args([
                    "-nostdin",
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-protocol_whitelist",
                    "file,crypto",
                    "-i",
                ])
                .arg(job.directory.path().join(p.name()).join("index.m3u8"))
                .args(["-f", "null", "-"])
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .output()
                .await
                .unwrap();
            assert!(
                result.status.success(),
                "variant failed decode: {}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
        manager.remove(&job);
    }
}
