//! Text subtitle extraction with a fixed FFmpeg command and verified stream IDs.
use super::*;
use std::{ffi::OsString, process::Stdio, time::Duration};
#[derive(Serialize)]
pub struct EmbeddedTrack {
    id: u64,
    label: String,
    language: String,
    kind: &'static str,
    url: String,
}
fn supported(info: &serde_json::Value, id: i64) -> Vec<EmbeddedTrack> {
    let Some(streams) = info.get("streams").and_then(|x| x.as_array()) else {
        return Vec::new();
    };
    streams
        .iter()
        .filter_map(|s| {
            if s["codec_type"] != "subtitle"
                || !matches!(
                    s["codec_name"].as_str()?,
                    "subrip" | "ass" | "ssa" | "webvtt" | "mov_text" | "text"
                )
            {
                return None;
            }
            let index = s["index"].as_u64()?;
            if index > 1024 {
                return None;
            }
            let tag = |name: &str| {
                s["tags"][name]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(100)
                    .collect::<String>()
            };
            let mut language = tag("language");
            if language.is_empty()
                || !language
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            {
                language = "und".into()
            }
            let name = tag("title");
            let label = if name.is_empty() {
                format!("Embedded {language} (track {index})")
            } else {
                format!("{name} ({language})")
            };
            Some(EmbeddedTrack {
                id: index,
                label,
                language,
                kind: "subtitles",
                url: format!("/api/media/{id}/embedded-subtitles/{index}"),
            })
        })
        .take(32)
        .collect()
}
pub async fn list(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<EmbeddedTrack>>> {
    let u = authenticated(&state, &headers).await?;
    let path = authorized_media_path(&state, u.id, id).await?;
    state.transcoder.executable()?;
    let info = probe::inspect_file(&state.probe, &path).await?;
    Ok(Json(supported(&info, id)))
}
pub async fn extract(
    State(state): State<AppState>,
    AxPath((id, index)): AxPath<(i64, u64)>,
    Query(offset): Query<sidecars::SubtitleOffset>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let u = authenticated(&state, &headers).await?;
    let path = authorized_media_path(&state, u.id, id).await?;
    let start = offset.start_ms.unwrap_or(0);
    if start > 86_400_000 {
        return Err(ApiError::bad("Subtitle start offset too large"));
    }
    let exe = state.transcoder.executable()?;
    let info = probe::inspect_file(&state.probe, &path).await?;
    if !supported(&info, id).iter().any(|s| s.id == index) {
        return Err(ApiError::not_found());
    }
    let format = transcode::demuxer(&path).ok_or_else(ApiError::not_found)?;
    let _permit = state.transcoder.acquire_permit()?;
    let mut args: Vec<OsString> = [
        "-hide_banner",
        "-nostdin",
        "-loglevel",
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
    args.push("-i".into());
    args.push(path.into_os_string());
    args.push("-map".into());
    args.push(format!("0:{index}").into());
    args.extend(
        [
            "-vn",
            "-an",
            "-dn",
            "-map_metadata",
            "-1",
            "-map_chapters",
            "-1",
            "-t",
            "7200",
            "-c:s",
            "webvtt",
            "-f",
            "webvtt",
            "pipe:1",
        ]
        .into_iter()
        .map(OsString::from),
    );
    let mut child = tokio::process::Command::new(exe.as_ref())
        .args(args)
        .env_remove("FFREPORT")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "FFmpeg launch failed"))?;
    let mut out = Vec::new();
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(ApiError::internal)?
        .take(2_097_153);
    let result = tokio::time::timeout(Duration::from_secs(25), async {
        stdout.read_to_end(&mut out).await?;
        if out.len() > 2_097_152 {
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
            "Subtitle extraction failed or exceeded limits",
        ));
    }
    let text = sidecars::sanitize_vtt(&out, start).ok_or_else(|| {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Subtitle conversion was invalid",
        )
    })?;
    Ok(([(header::CONTENT_TYPE, "text/vtt; charset=utf-8")], text).into_response())
}
