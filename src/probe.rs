//! Bounded FFprobe inspection. Only known local media demuxers and selected technical fields.
use super::*;
use std::{ffi::OsString, process::Stdio, time::Duration};
#[derive(Clone)]
pub struct Probe {
    executable: Option<Arc<PathBuf>>,
    gate: Arc<Semaphore>,
}
impl Probe {
    pub fn disabled() -> Self {
        Self {
            executable: None,
            gate: Arc::new(Semaphore::new(2)),
        }
    }
    pub fn configured(p: PathBuf) -> anyhow::Result<Self> {
        if !p.is_absolute()
            || !p.file_name().and_then(|s| s.to_str()).is_some_and(|n| {
                n.eq_ignore_ascii_case("ffprobe") || n.eq_ignore_ascii_case("ffprobe.exe")
            })
        {
            bail!("--ffprobe requires absolute trusted ffprobe executable")
        }
        let p = p.canonicalize()?;
        if !p.is_file() {
            bail!("FFprobe executable is not a file")
        }
        Ok(Self {
            executable: Some(Arc::new(p)),
            gate: Arc::new(Semaphore::new(2)),
        })
    }
}
pub async fn inspect(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
) -> ApiResult<Json<serde_json::Value>> {
    let u = authenticated(&state, &headers).await?;
    let path = authorized_media_path(&state, u.id, id).await?;
    Ok(Json(inspect_file(&state.probe, &path).await?))
}
pub(crate) async fn inspect_file(probe: &Probe, path: &Path) -> ApiResult<serde_json::Value> {
    let exe = probe
        .executable
        .as_ref()
        .ok_or_else(|| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "FFprobe not configured"))?;
    let format = transcode::demuxer(path).ok_or_else(|| {
        ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Unsupported inspection input",
        )
    })?;
    let _permit = probe
        .gate
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError::busy())?;
    let mut args: Vec<OsString> = [
        "-v",
        "error",
        "-max_alloc",
        "268435456",
        "-protocol_whitelist",
        "file",
        "-f",
        format,
    ]
    .into_iter()
    .map(Into::into)
    .collect();
    if format == "mov" {
        args.extend(
            ["-enable_drefs", "0", "-use_absolute_path", "0"]
                .into_iter()
                .map(OsString::from),
        );
    }
    args.extend(["-show_entries","format=duration,bit_rate,format_name:stream=index,codec_type,codec_name,width,height,channels,sample_rate:stream_tags=language,title:chapter=id,start_time,end_time","-of","json","-i"].into_iter().map(OsString::from));
    args.push(path.as_os_str().to_owned());
    let mut child = tokio::process::Command::new(exe.as_ref())
        .args(args)
        .env_remove("FFREPORT")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "FFprobe launch failed"))?;
    let mut out = Vec::new();
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(ApiError::internal)?
        .take(262145);
    let result = tokio::time::timeout(Duration::from_secs(15), async {
        stdout.read_to_end(&mut out).await?;
        if out.len() > 262144 {
            let _ = child.start_kill();
            let _ = child.wait().await;
            return Ok::<_, std::io::Error>(false);
        }
        Ok(child.wait().await?.success())
    })
    .await;
    if !matches!(result, Ok(Ok(true))) {
        let _ = child.start_kill();
        let _ = child.wait().await;
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Inspection failed or exceeded limits",
        ));
    }
    let info = serde_json::from_slice(&out).map_err(|_| ApiError::internal())?;
    Ok(info)
}

/// Validate an explicit absolute stream index, not a client-controlled FFmpeg mapping.
/// Omission retains historical first-audio-if-present mapping and needs no FFprobe.
pub(crate) async fn validate_audio_stream(
    probe: &Probe,
    path: &Path,
    index: Option<u32>,
) -> ApiResult<()> {
    if let Some(index) = index {
        let info = inspect_file(probe, path).await?;
        if !is_audio_stream(&info, index) {
            return Err(ApiError::bad(
                "audio_stream must identify an existing audio stream",
            ));
        }
    }
    Ok(())
}
fn is_audio_stream(info: &serde_json::Value, index: u32) -> bool {
    info.get("streams")
        .and_then(|v| v.as_array())
        .is_some_and(|streams| {
            streams.iter().any(|s| {
                s.get("index").and_then(|v| v.as_u64()) == Some(u64::from(index))
                    && s.get("codec_type").and_then(|v| v.as_str()) == Some("audio")
            })
        })
}
pub(crate) fn audio_map(index: Option<u32>) -> OsString {
    match index {
        Some(i) => OsString::from(format!("0:{i}")),
        None => OsString::from("0:a:0?"),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn audio_stream_selection_is_type_checked() {
        let info = serde_json::json!({"streams":[{"index":0,"codec_type":"video"},{"index":2,"codec_type":"audio"},{"index":3,"codec_type":"subtitle"}]});
        assert!(is_audio_stream(&info, 2));
        for bad in [0, 1, 3, u32::MAX] {
            assert!(!is_audio_stream(&info, bad));
        }
        assert_eq!(audio_map(Some(2)), "0:2");
        assert_eq!(audio_map(None), "0:a:0?");
    }
}
