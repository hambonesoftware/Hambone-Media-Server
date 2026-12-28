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
    pub(crate) fn is_configured(&self) -> bool {
        self.executable.is_some()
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
    let mut info = inspect_file(&state.probe, &path).await?;
    info["playback"]["tone_mapping_supported"] = serde_json::json!(
        state.transcoder.tone_mapping_supported() && transcode::tone_source(&info).is_some()
    );
    Ok(Json(info))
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
    args.extend(["-show_entries","format=duration,bit_rate,format_name:stream=index,codec_type,codec_name,width,height,channels,sample_rate,pix_fmt,color_transfer,color_range,color_space,color_primaries:stream_disposition=attached_pic:stream_tags=language,title:chapter=start_time,end_time:chapter_tags=title","-of","json","-i"].into_iter().map(OsString::from));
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
    let mut info: serde_json::Value =
        serde_json::from_slice(&out).map_err(|_| ApiError::internal())?;
    let chapters = normalized_chapters(&info);
    let playback = playback_metadata(&info);
    let obj = info.as_object_mut().ok_or_else(ApiError::internal)?;
    // Never publish raw chapter tags, arbitrary IDs or malformed timestamps.
    obj.insert(
        "chapters".into(),
        serde_json::to_value(chapters).map_err(|_| ApiError::internal())?,
    );
    obj.insert("playback".into(), playback);
    Ok(info)
}

const MAX_CHAPTERS: usize = 256;
const MAX_CHAPTER_MS: u64 = 86_400_000;
const TITLE_CHARS: usize = 160;

#[derive(Debug, Serialize, PartialEq, Eq)]
struct Chapter {
    title: String,
    start_ms: u64,
    end_ms: u64,
}
fn time_ms(v: &serde_json::Value) -> Option<u64> {
    let seconds = v
        .as_str()
        .and_then(|s| s.parse::<f64>().ok())
        .or_else(|| v.as_f64())?;
    if !seconds.is_finite() || seconds < 0.0 || seconds > MAX_CHAPTER_MS as f64 / 1000.0 {
        return None;
    }
    Some((seconds * 1000.0).round() as u64)
}
fn title_text(value: &serde_json::Value, index: usize) -> String {
    let title=value.as_str().unwrap_or_default().chars()
        .filter(|c|!c.is_control() && !matches!(*c,'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(TITLE_CHARS).collect::<String>();
    let title = title.trim();
    if title.is_empty() {
        format!("Chapter {}", index + 1)
    } else {
        title.to_owned()
    }
}
fn normalized_chapters(info: &serde_json::Value) -> Vec<Chapter> {
    let Some(chapters) = info.get("chapters").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    if chapters.len() > MAX_CHAPTERS {
        return Vec::new();
    }
    // Duration is optional in FFprobe. The absolute source-time ceiling still applies.
    let duration = time_ms(&info["format"]["duration"]);
    let mut output = Vec::with_capacity(chapters.len());
    let mut last_end = 0;
    for (index, chapter) in chapters.iter().enumerate() {
        let Some(start) = time_ms(&chapter["start_time"]) else {
            return Vec::new();
        };
        let Some(mut end) = time_ms(&chapter["end_time"]) else {
            return Vec::new();
        };
        if let Some(duration) = duration {
            // Small container rounding discrepancy may be clamped, never permit seeking beyond it.
            if end > duration.saturating_add(250) {
                return Vec::new();
            }
            end = end.min(duration);
        }
        // Return no chapter navigation on corrupt overlapping/reversed/nonpositive intervals.
        // Do not discard legitimate streams/audio inspection because chapters are malformed.
        if start < last_end || end <= start {
            return Vec::new();
        }
        output.push(Chapter {
            title: title_text(&chapter["tags"]["title"], index),
            start_ms: start,
            end_ms: end,
        });
        last_end = end;
    }
    output
}

fn playback_metadata(info: &serde_json::Value) -> serde_json::Value {
    let streams = info
        .get("streams")
        .and_then(|v| v.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let transfer = streams
        .iter()
        .find(|v| {
            v["codec_type"] == "video" && v["disposition"]["attached_pic"].as_i64() != Some(1)
        })
        .and_then(|v| v["color_transfer"].as_str());
    let hdr_transfer = match transfer {
        Some("smpte2084") => "pq",
        Some("arib-std-b67") => "hlg",
        Some(
            "bt709" | "smpte170m" | "bt470m" | "bt470bg" | "smpte240m" | "iec61966-2-1" | "bt1361e"
            | "bt2020-10" | "bt2020-12",
        ) => "sdr",
        _ => "unknown",
    };
    let bitmap_subtitle_streams: Vec<_> = streams
        .iter()
        .filter_map(|v| {
            if v["codec_type"] != "subtitle" {
                return None;
            }
            let index = v["index"].as_u64()?;
            let codec = v["codec_name"].as_str()?;
            if index > 1024
                || !matches!(
                    codec,
                    "hdmv_pgs_subtitle" | "dvd_subtitle" | "dvb_subtitle" | "xsub"
                )
            {
                return None;
            }
            Some(serde_json::json!({"index":index,"codec":codec}))
        })
        .take(32)
        .collect();
    serde_json::json!({"hdr_transfer":hdr_transfer,"tone_mapping_supported":false,
        "bitmap_subtitle_streams":bitmap_subtitle_streams,"bitmap_subtitles_supported":false})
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
    fn chapter_bounds_order_and_only_title() {
        let info = serde_json::json!({"format":{"duration":"10.0"},"chapters":[
            {"start_time":"0.0","end_time":"3.125","tags":{"title":"Intro","path":"private"}},
            {"start_time":"3.125","end_time":"10.010","tags":{"title":" \u{202e}Middle\n scene "}}]});
        let chapters = normalized_chapters(&info);
        assert_eq!(
            chapters,
            vec![
                Chapter {
                    title: "Intro".into(),
                    start_ms: 0,
                    end_ms: 3125
                },
                Chapter {
                    title: "Middle scene".into(),
                    start_ms: 3125,
                    end_ms: 10000
                }
            ]
        );
        let json = serde_json::to_value(chapters).unwrap();
        assert!(json[0].get("path").is_none());
        for invalid in [
            serde_json::json!({"start_time":"-1","end_time":"2"}),
            serde_json::json!({"start_time":"NaN","end_time":"2"}),
            serde_json::json!({"start_time":"4","end_time":"3"}),
            serde_json::json!({"start_time":"0","end_time":"100000000000"}),
            serde_json::json!({"start_time":"0","end_time":"11"}),
        ] {
            assert!(normalized_chapters(
                &serde_json::json!({"format":{"duration":"10.0"},"chapters":[invalid]})
            )
            .is_empty());
        }
        let bad = serde_json::json!({"chapters":[{"start_time":"0","end_time":"5"},{"start_time":"4","end_time":"6"}]});
        assert!(normalized_chapters(&bad).is_empty());
        assert!(normalized_chapters(&serde_json::json!({"chapters":vec![serde_json::json!({"start_time":"1","end_time":"2"});MAX_CHAPTERS+1]})).is_empty());
        let title = "x".repeat(1000);
        let info = serde_json::json!({"chapters":[{"start_time":"0","end_time":"5","tags":{"title":title}},{"start_time":"5","end_time":"6"}]});
        let chapters = normalized_chapters(&info);
        assert_eq!(chapters[0].title.len(), TITLE_CHARS);
        assert_eq!(chapters[1].title, "Chapter 2");
    }
    #[test]
    fn hdr_and_bitmap_metadata_are_detection_only() {
        let info = serde_json::json!({"streams":[
            {"codec_type":"video","color_transfer":"bt709","disposition":{"attached_pic":1}},
            {"codec_type":"video","color_transfer":"smpte2084"},
            {"codec_type":"subtitle","index":3,"codec_name":"hdmv_pgs_subtitle"},
            {"codec_type":"subtitle","index":4,"codec_name":"subrip"},
            {"codec_type":"subtitle","index":5,"codec_name":"dvd_subtitle"},
            {"codec_type":"subtitle","index":2048,"codec_name":"dvb_subtitle"}]});
        let result = playback_metadata(&info);
        assert_eq!(result["hdr_transfer"], "pq");
        assert_eq!(
            result["bitmap_subtitle_streams"],
            serde_json::json!([{"index":3,"codec":"hdmv_pgs_subtitle"},{"index":5,"codec":"dvd_subtitle"}])
        );
        assert_eq!(result["tone_mapping_supported"], false);
        assert_eq!(result["bitmap_subtitles_supported"], false);
        assert_eq!(
            playback_metadata(&serde_json::json!({}))["hdr_transfer"],
            "unknown"
        );
    }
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
