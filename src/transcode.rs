//! Local, bounded FFmpeg process streaming. No bundled codecs or arbitrary client options.
use super::{authenticated, authorized_media_path, ApiError, ApiResult, AppState};
use axum::{
    body::{Body, Bytes},
    extract::{Path as AxPath, Query, State},
    http::{header, HeaderMap, Method, StatusCode},
    response::Response,
    Json,
};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    process::{Child, ChildStdout, Command},
    sync::{mpsc, oneshot, OwnedSemaphorePermit, Semaphore},
    time::{timeout, timeout_at, Instant},
};
use tokio_stream::wrappers::ReceiverStream;

const MAX_CONCURRENT: usize = 2;
const MAX_START_MS: u64 = 24 * 60 * 60 * 1000;
const MAX_DURATION: u64 = 2 * 60 * 60;
const MAX_BYTES: u64 = 5 * 1024 * 1024 * 1024;
const STARTUP_LIMIT: Duration = Duration::from_secs(30);
const IO_IDLE_LIMIT: Duration = Duration::from_secs(45);
const WALL_LIMIT: Duration = Duration::from_secs(MAX_DURATION + 600);
const CHUNK: usize = 64 * 1024;
const QUEUE_DEPTH: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Encoder {
    #[default]
    Cpu,
    Nvenc,
    Qsv,
    Amf,
}
impl Encoder {
    fn codec(self) -> &'static str {
        match self {
            Self::Cpu => "libx264",
            Self::Nvenc => "h264_nvenc",
            Self::Qsv => "h264_qsv",
            Self::Amf => "h264_amf",
        }
    }
    fn pixel_format(self) -> &'static str {
        match self {
            Self::Cpu => "yuv420p",
            _ => "nv12",
        }
    }
    fn settings(self) -> &'static [&'static str] {
        match self {
            Self::Cpu => &["-preset", "veryfast", "-crf", "23"],
            Self::Nvenc => &["-preset", "p4", "-rc", "vbr", "-b:v", "1800k"],
            Self::Qsv => &["-preset", "veryfast", "-b:v", "1800k"],
            Self::Amf => &["-quality", "balanced", "-b:v", "1800k"],
        }
    }
}
#[derive(Clone)]
pub(crate) struct Transcoder {
    executable: Option<Arc<PathBuf>>,
    gate: Arc<Semaphore>,
    encoder: Encoder,
}
impl Transcoder {
    pub(crate) fn disabled() -> Self {
        Self {
            executable: None,
            gate: Arc::new(Semaphore::new(MAX_CONCURRENT)),
            encoder: Encoder::Cpu,
        }
    }
    /// This path is supplied only by the local PC operator, never by an HTTP request.
    pub(crate) fn configured(path: PathBuf) -> anyhow::Result<Self> {
        if !path.is_absolute() {
            anyhow::bail!("--ffmpeg requires an absolute executable path")
        }
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if !name.eq_ignore_ascii_case("ffmpeg") && !name.eq_ignore_ascii_case("ffmpeg.exe") {
            anyhow::bail!("--ffmpeg must select a trusted ffmpeg executable")
        }
        let path = path.canonicalize()?;
        if !path.is_file() {
            anyhow::bail!("--ffmpeg target is not a file")
        }
        Ok(Self {
            executable: Some(Arc::new(path)),
            gate: Arc::new(Semaphore::new(MAX_CONCURRENT)),
            encoder: Encoder::Cpu,
        })
    }
    /// Validate the selected encoder with a tiny synthetic frame sequence at startup.
    /// This tests actual GPU access, not just whether an FFmpeg build lists the codec.
    pub(crate) async fn select_encoder(&mut self, encoder: Encoder) -> anyhow::Result<()> {
        if encoder == Encoder::Cpu {
            self.encoder = encoder;
            return Ok(());
        }
        let path = self
            .executable
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Hardware encoding requires --ffmpeg"))?;
        let mut cmd = Command::new(path.as_os_str());
        cmd.args([
            "-hide_banner",
            "-nostdin",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=128x128:r=5",
            "-frames:v",
            "3",
            "-an",
            "-c:v",
            encoder.codec(),
            "-pix_fmt",
            encoder.pixel_format(),
        ])
        .args(encoder.settings())
        .args(["-f", "null", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env_remove("FFREPORT")
        .kill_on_drop(true);
        let mut child = cmd
            .spawn()
            .map_err(|_| anyhow::anyhow!("Could not launch configured FFmpeg"))?;
        let good =
            matches!(timeout(Duration::from_secs(15),child.wait()).await,Ok(Ok(s)) if s.success());
        if !good {
            abort_child(&mut child).await;
            anyhow::bail!("Selected GPU encoder did not pass its local test. Check GPU/build/driver, or use --encoder cpu")
        }
        self.encoder = encoder;
        Ok(())
    }
    pub(crate) fn diagnostics(&self) -> (usize, usize, bool, Encoder) {
        (
            MAX_CONCURRENT.saturating_sub(self.gate.available_permits()),
            MAX_CONCURRENT,
            self.executable.is_some(),
            self.encoder,
        )
    }
    pub(crate) fn acquire_permit(&self) -> ApiResult<OwnedSemaphorePermit> {
        self.gate
            .clone()
            .try_acquire_owned()
            .map_err(|_| ApiError::busy())
    }
    pub(crate) fn executable(&self) -> ApiResult<Arc<PathBuf>> {
        self.executable.clone().ok_or_else(|| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "Transcoding not configured on this PC",
            )
        })
    }
}

#[derive(Serialize)]
pub(crate) struct Capabilities {
    configured: bool,
    profile: &'static str,
    heights: [u16; 2],
    max_stream_bytes: u64,
    requires_ffmpeg_encoders: &'static str,
    concurrent_limit: usize,
    max_duration_seconds: u64,
    max_start_ms: u64,
    seekable: bool,
    encoder: Encoder,
    video_codec: &'static str,
}
pub(crate) async fn capabilities(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<Capabilities>> {
    authenticated(&state, &headers).await?;
    Ok(Json(Capabilities {
        configured: state.transcoder.executable.is_some(),
        profile: "h264-aac-fragmented-mp4-720p",
        heights: [720, 1080],
        max_stream_bytes: MAX_BYTES,
        requires_ffmpeg_encoders: "selected H.264 encoder and AAC",
        encoder: state.transcoder.encoder,
        video_codec: state.transcoder.encoder.codec(),
        concurrent_limit: MAX_CONCURRENT,
        max_duration_seconds: MAX_DURATION,
        max_start_ms: MAX_START_MS,
        seekable: false,
    }))
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Options {
    start_ms: Option<u64>,
    height: Option<u16>,
    audio_stream: Option<u32>,
}
pub(crate) fn demuxer(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "m4v" | "mov" | "m4a" => Some("mov"),
        "mkv" | "webm" => Some("matroska"),
        "avi" => Some("avi"),
        "mp3" => Some("mp3"),
        "flac" => Some("flac"),
        "wav" => Some("wav"),
        "ogg" | "opus" => Some("ogg"),
        "aac" => Some("aac"),
        _ => None,
    }
}
fn offset_seconds(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}
#[cfg(test)]
fn arguments(path: &Path, start_ms: u64, encoder: Encoder) -> ApiResult<Vec<OsString>> {
    arguments_for_height(path, start_ms, encoder, 720, None)
}
fn arguments_for_height(
    path: &Path,
    start_ms: u64,
    encoder: Encoder,
    height: u16,
    audio_stream: Option<u32>,
) -> ApiResult<Vec<OsString>> {
    let (width, maxrate, bufsize) = match height {
        720 => (1280, "2500k", "5000k"),
        1080 => (1920, "5000k", "10000k"),
        _ => return Err(ApiError::bad("height must be 720 or 1080")),
    };
    if start_ms > MAX_START_MS {
        return Err(ApiError::bad("start_ms exceeds 24 hours"));
    }
    let format = demuxer(path).ok_or_else(|| {
        ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Unsupported transcoding input",
        )
    })?;
    // Explicit demuxers reject playlist/concat formats, even if renamed to .mp4.
    // FFmpeg network protocols cannot open; MOV external data references are disabled.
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
    args.extend(["-map", "0:V:0?", "-map"].into_iter().map(OsString::from));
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
            encoder.codec(),
            "-pix_fmt",
            encoder.pixel_format(),
        ]
        .into_iter()
        .map(OsString::from),
    );
    let settings = encoder.settings();
    for (i, setting) in settings.iter().enumerate() {
        let value = if height == 1080 && i > 0 && settings[i - 1] == "-b:v" {
            "4500k"
        } else {
            setting
        };
        args.push(OsString::from(value));
    }
    if height == 1080 {
        // 1080p30 fits H.264 level 4.0. Hardware encoder profiles/levels remain
        // encoder-selected; CPU x264 is explicitly constrained.
        args.extend(["-fpsmax", "30"].into_iter().map(OsString::from));
        if encoder == Encoder::Cpu {
            args.extend(
                ["-profile:v", "main", "-level:v", "4.0"]
                    .into_iter()
                    .map(OsString::from),
            );
        }
    }
    let filter = format!("scale=w='min({width},iw)':h='min({height},ih)':force_original_aspect_ratio=decrease:force_divisible_by=2");
    args.extend(
        [
            "-maxrate",
            maxrate,
            "-bufsize",
            bufsize,
            "-vf",
            &filter,
            "-force_key_frames",
            "expr:gte(t,n_forced*2)",
            "-c:a",
            "aac",
            "-b:a",
            "128k",
            "-ac",
            "2",
            "-movflags",
            "+frag_keyframe+empty_moov+default_base_moof",
            "-frag_duration",
            "2000000",
        ]
        .into_iter()
        .map(OsString::from),
    );
    args.extend([
        OsString::from("-t"),
        OsString::from(MAX_DURATION.to_string()),
        OsString::from("-f"),
        OsString::from("mp4"),
        OsString::from("pipe:1"),
    ]);
    Ok(args)
}
fn reply(body: Body) -> ApiResult<Response> {
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "video/mp4")
        .header(header::ACCEPT_RANGES, "none")
        .header(header::CACHE_CONTROL, "no-store")
        .body(body)
        .map_err(|_| ApiError::internal())
}
pub(crate) async fn stream(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    Query(options): Query<Options>,
    headers: HeaderMap,
    method: Method,
) -> ApiResult<Response> {
    let user = authenticated(&state, &headers).await?;
    let path = authorized_media_path(&state, user.id, id).await?;
    let start_ms = options.start_ms.unwrap_or(0);
    let executable = state.transcoder.executable()?;
    let args = arguments_for_height(
        &path,
        start_ms,
        state.transcoder.encoder,
        options.height.unwrap_or(720),
        options.audio_stream,
    )?;
    super::probe::validate_audio_stream(&state.probe, &path, options.audio_stream).await?;
    // HEAD does not reserve or launch an encoder.
    if method == Method::HEAD {
        return reply(Body::empty());
    }
    let (receiver, ready_rx) = start_encoder(&state.transcoder, &executable, args)?;
    // Process supervisor checks the first MP4 box before sending response headers.
    ready_rx.await.map_err(|_| ApiError::internal())??;
    reply(Body::from_stream(ReceiverStream::new(receiver)))
}
type Packet = Result<Bytes, io::Error>;
type Ready = oneshot::Receiver<ApiResult<()>>;
fn start_encoder(
    transcoder: &Transcoder,
    executable: &Path,
    args: Vec<OsString>,
) -> ApiResult<(mpsc::Receiver<Packet>, Ready)> {
    let permit = transcoder.acquire_permit()?;
    let mut child = Command::new(executable)
        .args(args)
        .env_remove("FFREPORT")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "Could not start configured FFmpeg",
            )
        })?;
    let stdout = child.stdout.take().ok_or_else(ApiError::internal)?;
    let (sender, receiver) = mpsc::channel(QUEUE_DEPTH);
    let (ready_tx, ready_rx) = oneshot::channel();
    tokio::spawn(supervise(child, stdout, permit, sender, ready_tx));
    Ok((receiver, ready_rx))
}
fn timeout_or_deadline(deadline: Instant, step: Duration) -> Instant {
    deadline.min(Instant::now() + step)
}
async fn abort_child(child: &mut Child) {
    let _ = child.start_kill();
    let _ = child.wait().await;
}
async fn signal_stream_error(sender: &mpsc::Sender<Packet>) {
    let _ = timeout(
        Duration::from_secs(1),
        sender.send(Err(io::Error::other(
            "Transcoding stopped before successful completion",
        ))),
    )
    .await;
}
async fn supervise(
    mut child: Child,
    mut stdout: ChildStdout,
    _permit: OwnedSemaphorePermit,
    sender: mpsc::Sender<Packet>,
    ready: oneshot::Sender<ApiResult<()>>,
) {
    let deadline = Instant::now() + WALL_LIMIT;
    let mut first = [0u8; 8];
    let initialized = tokio::select! {
        _ = sender.closed() => false,
        result = timeout_at(timeout_or_deadline(deadline, STARTUP_LIMIT),stdout.read_exact(&mut first)) => matches!(result, Ok(Ok(_)))
    };
    if !initialized
        || &first[4..8] != b"ftyp"
        || u32::from_be_bytes(first[..4].try_into().expect("four-byte box length")) < 8
    {
        let _ = ready.send(Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "FFmpeg did not produce a playable MP4 header",
        )));
        abort_child(&mut child).await;
        return;
    }
    if sender.try_send(Ok(Bytes::copy_from_slice(&first))).is_err() || ready.send(Ok(())).is_err() {
        abort_child(&mut child).await;
        return;
    }
    let mut bytes = 8u64;
    let mut buffer = vec![0u8; CHUNK];
    let success = loop {
        let read = tokio::select! {
            _ = sender.closed() => break false,
            result = timeout_at(timeout_or_deadline(deadline, IO_IDLE_LIMIT), stdout.read(&mut buffer)) => result
        };
        match read {
            Ok(Ok(0)) => {
                let status = tokio::select! {
                    _ = sender.closed() => break false,
                    result = timeout_at(timeout_or_deadline(deadline, IO_IDLE_LIMIT), child.wait()) => result
                };
                break matches!(status, Ok(Ok(s)) if s.success());
            }
            Ok(Ok(n)) => {
                bytes = bytes.saturating_add(n as u64);
                if bytes > MAX_BYTES {
                    break false;
                }
                if !matches!(
                    timeout_at(
                        timeout_or_deadline(deadline, IO_IDLE_LIMIT),
                        sender.send(Ok(Bytes::copy_from_slice(&buffer[..n])))
                    )
                    .await,
                    Ok(Ok(()))
                ) {
                    break false;
                }
            }
            _ => break false,
        }
    };
    if !success {
        abort_child(&mut child).await;
        signal_stream_error(&sender).await;
    }
    // Permit lives through encoder cleanup. Channel, pipes and child are dropped here.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_allowlisted_inputs_and_bounded_offsets() {
        assert_eq!(offset_seconds(12345), "12.345");
        assert!(arguments(Path::new("path/stream.m3u8"), 0, Encoder::Cpu).is_err());
        assert!(arguments(Path::new("movie.mp4"), MAX_START_MS + 1, Encoder::Cpu).is_err());
        let path = Path::new("some path/movie.mp4");
        let args = arguments(path, 0, Encoder::Cpu).unwrap();
        let args: Vec<String> = args
            .iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(args
            .windows(2)
            .any(|p| p[0] == "-protocol_whitelist" && p[1] == "file"));
        assert!(args.windows(2).any(|p| p[0] == "-f" && p[1] == "mov"));
        assert!(args
            .windows(2)
            .any(|p| p[0] == "-i" && p[1] == path.to_string_lossy()));
        assert!(args
            .windows(2)
            .any(|p| p[0] == "-enable_drefs" && p[1] == "0"));
        assert_eq!(args.last().unwrap(), "pipe:1");
        assert!(Transcoder::configured(PathBuf::from("ffmpeg")).is_err());
        assert!(matches!(
            Transcoder::disabled().executable(),
            Err(e) if e.status == StatusCode::SERVICE_UNAVAILABLE
        ));
    }

    #[test]
    fn fullhd_options_are_bounded() {
        assert!(arguments_for_height(Path::new("movie.mp4"), 0, Encoder::Cpu, 2160, None).is_err());
        let args =
            arguments_for_height(Path::new("movie.mp4"), 0, Encoder::Cpu, 1080, None).unwrap();
        assert!(args.windows(2).any(|p| p[0] == "-level:v" && p[1] == "4.0"));
        assert!(args.windows(2).any(|p| p[0] == "-fpsmax" && p[1] == "30"));
        assert!(args
            .windows(2)
            .any(|p| p[0] == "-maxrate" && p[1] == "5000k"));
        assert!(args
            .windows(2)
            .any(|p| p[0] == "-vf" && p[1].to_string_lossy().contains("min(1920,iw)")));
    }

    #[test]
    fn hardware_encoder_options_are_fixed() {
        for encoder in [Encoder::Cpu, Encoder::Nvenc, Encoder::Qsv, Encoder::Amf] {
            let args = arguments(Path::new("movie.mp4"), 0, encoder).unwrap();
            let codec = args.windows(2).find(|x| x[0] == "-c:v").unwrap();
            assert_eq!(codec[1], encoder.codec());
            assert_eq!(
                args.windows(2).any(|x| x[0] == "-crf"),
                encoder == Encoder::Cpu
            );
            assert_eq!(
                args.windows(2).find(|x| x[0] == "-pix_fmt").unwrap()[1],
                encoder.pixel_format()
            );
        }
    }
    #[tokio::test]
    async fn real_ffmpeg_playback_when_explicitly_configured() {
        // Optional integration test; unset means no encoder claim. Set HAMBONE_TEST_FFMPEG=/absolute/path/ffmpeg.
        let Some(path) = std::env::var_os("HAMBONE_TEST_FFMPEG").map(PathBuf::from) else {
            eprintln!("SKIP real FFmpeg fixture: HAMBONE_TEST_FFMPEG is unset");
            return;
        };
        let trans = Transcoder::configured(path).expect("configured test encoder");
        let executable = trans.executable().unwrap();
        let fixture = tempfile::tempdir().unwrap();
        let input = fixture.path().join("original-test.mkv");
        // Original synthetic test pattern plus silence; not borrowed media.
        let status = Command::new(executable.as_os_str())
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=24",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=44100:cl=stereo",
                "-t",
                "2",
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
            status.status.success(),
            "fixture generation failed: {}",
            String::from_utf8_lossy(&status.stderr)
        );
        let (mut receiver, ready) = start_encoder(
            &trans,
            &executable,
            arguments(&input, 0, Encoder::Cpu).unwrap(),
        )
        .unwrap();
        ready.await.unwrap().unwrap();
        let output = timeout(Duration::from_secs(30), async {
            let mut data = Vec::new();
            while let Some(chunk) = receiver.recv().await {
                let chunk = chunk.unwrap();
                assert!(data.len() + chunk.len() < 8 * 1024 * 1024);
                data.extend(chunk);
            }
            data
        })
        .await
        .expect("encoder completed within test time");
        assert_eq!(&output[4..8], b"ftyp");
        for box_name in [b"moov", b"moof", b"mdat"] {
            assert!(output.windows(4).any(|w| w == box_name), "missing MP4 box");
        }
        // A detached client closes the channel, triggers child cleanup, and returns the process slot.
        let (receiver, ready) = start_encoder(
            &trans,
            &executable,
            arguments(&input, 0, Encoder::Cpu).unwrap(),
        )
        .unwrap();
        ready.await.unwrap().unwrap();
        drop(receiver);
        let permit = timeout(
            Duration::from_secs(5),
            trans.gate.clone().acquire_many_owned(MAX_CONCURRENT as u32),
        )
        .await
        .expect("both process slots returned after disconnect")
        .unwrap();
        drop(permit);
    }
}
