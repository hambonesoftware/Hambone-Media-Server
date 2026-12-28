//! Local, bounded media attachments. No HTTP paths, URL fetches, or decoder subprocesses.
//! A media ID and its library ACL authorize only tightly named adjacent sidecars.
use crate::{authenticated, authorized_media_path, ApiError, ApiResult, AppState};
use axum::{
    extract::{Path as AxPath, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};
use tokio::{
    io::AsyncReadExt,
    sync::{Semaphore, SemaphorePermit},
};

const MAX_DIRECTORY_ENTRIES: usize = 4096;
const MAX_TRACKS: usize = 32;
const MAX_SUBTITLE_BYTES: usize = 2 * 1024 * 1024;
const MAX_VTT_BYTES: usize = 4 * 1024 * 1024;
const MAX_CUES: usize = 20_000;
const MAX_BLOCKS: usize = MAX_CUES + 256;
const MAX_BLOCK_LINES: usize = 256;
const MAX_ARTWORK_BYTES: usize = 8 * 1024 * 1024;
const MAX_IMAGE_DIMENSION: u32 = 8192;
const MAX_IMAGE_PIXELS: u64 = 24_000_000;

fn sidecar_permit() -> ApiResult<SemaphorePermit<'static>> {
    static GATE: OnceLock<Semaphore> = OnceLock::new();
    GATE.get_or_init(|| Semaphore::new(8))
        .try_acquire()
        .map_err(|_| ApiError::busy())
}

fn rejected(message: &'static str) -> ApiError {
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, message)
}
fn missing() -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, "Local sidecar not found")
}
fn parent_of(media: &Path) -> ApiResult<&Path> {
    media.parent().ok_or_else(missing)
}

/// Confirm that a known adjacent filename is a regular, non-symlink file
/// whose canonical parent is exactly the authorized media's canonical parent.
/// The HTTP API never supplies a filename. Local OS users with write access to
/// the media tree are trusted, as with the primary media file itself.
async fn adjacent_file(path: &Path, parent: &Path) -> Option<PathBuf> {
    let metadata = tokio::fs::symlink_metadata(path).await.ok()?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return None;
    }
    let real = tokio::fs::canonicalize(path).await.ok()?;
    if real.parent()? != parent || !tokio::fs::metadata(&real).await.ok()?.is_file() {
        return None;
    }
    Some(real)
}
async fn read_bounded(path: &Path, max: usize) -> ApiResult<Vec<u8>> {
    let file = tokio::fs::File::open(path).await.map_err(|_| missing())?;
    let metadata = file.metadata().await.map_err(|_| missing())?;
    if !metadata.is_file() {
        return Err(missing());
    }
    if metadata.len() > max as u64 {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Local sidecar exceeds size limit",
        ));
    }
    let mut bytes = Vec::new();
    file.take((max + 1) as u64)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| ApiError::internal())?;
    if bytes.len() > max {
        return Err(ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Local sidecar exceeds size limit",
        ));
    }
    Ok(bytes)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SubtitleFormat {
    Srt,
    Vtt,
}

#[derive(Serialize)]
pub struct Track {
    id: String,
    label: String,
    language: String,
    kind: &'static str,
    url: String,
    #[serde(skip)]
    path: PathBuf,
    #[serde(skip)]
    format: Option<SubtitleFormat>,
}

/// Match movie.srt, movie.en-US.vtt, movie.en.forced.srt, movie.sdh.vtt.
/// A different media stem, traversal, extra unrecognized suffix, or binary
/// subtitle extension does not match. Exact stems are case-sensitive.
fn matching_track(stem: &str, name: &str) -> Option<(String, String, SubtitleFormat)> {
    let (base, ext) = name.rsplit_once('.')?;
    let format = match ext.to_ascii_lowercase().as_str() {
        "srt" => SubtitleFormat::Srt,
        "vtt" => SubtitleFormat::Vtt,
        _ => return None,
    };
    let suffix = base.strip_prefix(stem)?;
    if !suffix.is_empty() && !suffix.starts_with('.') {
        return None;
    }
    let mut flags = Vec::new();
    let mut language = "und".to_string();
    if let Some(parts) = suffix.strip_prefix('.') {
        for (i, part) in parts.split('.').enumerate() {
            if matches!(part, "forced" | "sdh" | "cc") {
                if flags.contains(&part) {
                    return None;
                }
                flags.push(part);
            } else if i == 0 && valid_language(part) {
                language = part.to_ascii_lowercase();
            } else {
                return None;
            }
        }
    }
    let mut label = if language == "und" {
        "Subtitles".to_string()
    } else {
        language.clone()
    };
    for flag in flags {
        label.push_str(&format!(" ({flag})"));
    }
    Some((language, label, format))
}
fn valid_language(s: &str) -> bool {
    if s.len() > 35 {
        return false;
    }
    let mut components = s.split('-');
    let Some(primary) = components.next() else {
        return false;
    };
    (2..=8).contains(&primary.len())
        && primary.bytes().all(|b| b.is_ascii_alphabetic())
        && components.all(|part| {
            (1..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())
        })
}
fn track_key(filename: &str) -> String {
    let mut id = String::with_capacity(64);
    for byte in Sha256::digest(filename.as_bytes()) {
        use std::fmt::Write;
        let _ = write!(id, "{byte:02x}");
    }
    id
}
async fn discover_tracks(media: &Path, media_id: i64) -> ApiResult<Vec<Track>> {
    let parent = parent_of(media)?;
    let stem = media
        .file_stem()
        .and_then(|n| n.to_str())
        .ok_or_else(missing)?;
    let mut dir = tokio::fs::read_dir(parent).await.map_err(|_| missing())?;
    let mut count = 0;
    let mut tracks = Vec::new();
    while let Some(entry) = dir.next_entry().await.map_err(|_| ApiError::internal())? {
        count += 1;
        if count > MAX_DIRECTORY_ENTRIES {
            return Err(ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "Subtitle directory exceeds discovery limit",
            ));
        }
        let filename = entry.file_name();
        let Some(name) = filename.to_str() else {
            continue;
        };
        let Some((language, label, format)) = matching_track(stem, name) else {
            continue;
        };
        let Some(path) = adjacent_file(&entry.path(), parent).await else {
            continue;
        };
        if !tokio::fs::metadata(&path)
            .await
            .is_ok_and(|m| m.len() <= MAX_SUBTITLE_BYTES as u64)
        {
            continue;
        }
        if tracks.len() >= MAX_TRACKS {
            return Err(ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "Too many local subtitle tracks",
            ));
        }
        let id = track_key(name);
        tracks.push(Track {
            url: format!("/api/media/{media_id}/subtitles/{id}"),
            id,
            language,
            label,
            kind: "subtitles",
            path,
            format: Some(format),
        });
    }
    tracks.sort_by(|a, b| a.label.cmp(&b.label).then_with(|| a.id.cmp(&b.id)));
    Ok(tracks)
}

pub async fn subtitles(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<Track>>> {
    let user = authenticated(&state, &headers).await?;
    let media = authorized_media_path(&state, user.id, id).await?;
    let _permit = sidecar_permit()?;
    Ok(Json(discover_tracks(&media, id).await?))
}

#[derive(Deserialize, Default)]
pub struct SubtitleOffset {
    pub start_ms: Option<u64>,
}
pub async fn subtitle(
    State(state): State<AppState>,
    AxPath((id, key)): AxPath<(i64, String)>,
    Query(offset): Query<SubtitleOffset>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    let user = authenticated(&state, &headers).await?;
    let media = authorized_media_path(&state, user.id, id).await?;
    let _permit = sidecar_permit()?;
    if key.len() != 64
        || !key
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(missing());
    }
    let track = discover_tracks(&media, id)
        .await?
        .into_iter()
        .find(|t| t.id == key)
        .ok_or_else(missing)?;
    let file = adjacent_file(&track.path, parent_of(&media)?)
        .await
        .ok_or_else(missing)?;
    let input = read_bounded(&file, MAX_SUBTITLE_BYTES).await?;
    let text = to_webvtt_offset(
        &input,
        track.format.ok_or_else(ApiError::internal)?,
        offset.start_ms.unwrap_or(0),
    )
    .ok_or_else(|| rejected("Subtitle must contain valid UTF-8 SRT or WebVTT cues"))?;
    Ok(([(header::CONTENT_TYPE, "text/vtt; charset=utf-8")], text).into_response())
}

fn timestamp(s: &str, format: SubtitleFormat) -> Option<u64> {
    let (hms, millis) = s.rsplit_once(match format {
        SubtitleFormat::Srt => ',',
        SubtitleFormat::Vtt => '.',
    })?;
    if millis.len() != 3 || !millis.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let parts: Vec<&str> = hms.split(':').collect();
    let (h, m, s) = match parts.as_slice() {
        [h, m, s] if (2..=3).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_digit()) => {
            (h.parse::<u64>().ok()?, *m, *s)
        }
        [m, s] if format == SubtitleFormat::Vtt => (0, *m, *s),
        _ => return None,
    };
    if h >= 168
        || [m, s]
            .iter()
            .any(|x| x.len() != 2 || !x.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let m = m.parse::<u64>().ok()?;
    let s = s.parse::<u64>().ok()?;
    if m >= 60 || s >= 60 {
        return None;
    }
    Some(((h * 60 + m) * 60 + s) * 1000 + millis.parse::<u64>().ok()?)
}
fn vtt_time(ms: u64) -> String {
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1000) % 60,
        ms % 1000
    )
}
fn cue_times(line: &str, format: SubtitleFormat) -> Option<(u64, u64)> {
    let (start, right) = line.split_once("-->")?;
    let mut fields = right.split_whitespace();
    let end = timestamp(fields.next()?, format)?;
    // VTT cue settings may be present but are discarded; SRT timing settings
    // are not supported. No STYLE, REGION, HTML, or inline timestamp playback.
    if format == SubtitleFormat::Srt && fields.next().is_some() {
        return None;
    }
    let start = timestamp(start.trim(), format)?;
    (end > start).then_some((start, end))
}
#[cfg(test)]
fn to_webvtt(input: &[u8], format: SubtitleFormat) -> Option<String> {
    to_webvtt_offset(input, format, 0)
}
pub(crate) fn sanitize_vtt(input: &[u8], start_ms: u64) -> Option<String> {
    to_webvtt_offset(input, SubtitleFormat::Vtt, start_ms)
}
fn to_webvtt_offset(input: &[u8], format: SubtitleFormat, offset: u64) -> Option<String> {
    if offset > 86_400_000 {
        return None;
    }
    if input.len() > MAX_SUBTITLE_BYTES {
        return None;
    }
    let utf = std::str::from_utf8(input)
        .ok()?
        .trim_start_matches('\u{feff}');
    if utf
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return None;
    }
    let normalized = utf.replace("\r\n", "\n").replace('\r', "\n");
    let mut blocks: Vec<Vec<&str>> = Vec::new();
    let mut block = Vec::new();
    for line in normalized.lines() {
        if line.trim().is_empty() {
            if !block.is_empty() {
                if blocks.len() >= MAX_BLOCKS {
                    return None;
                }
                blocks.push(std::mem::take(&mut block));
            }
        } else {
            if block.len() >= MAX_BLOCK_LINES {
                return None;
            }
            block.push(line);
        }
    }
    if !block.is_empty() {
        if blocks.len() >= MAX_BLOCKS {
            return None;
        }
        blocks.push(block);
    }
    let mut iter = blocks.into_iter();
    if format == SubtitleFormat::Vtt {
        let header = iter.next()?;
        let first = header.first()?;
        if !(*first == "WEBVTT" || first.starts_with("WEBVTT ") || first.starts_with("WEBVTT\t")) {
            return None;
        }
        if header.iter().any(|line| line.contains("-->")) {
            return None;
        }
    }
    let mut output = "WEBVTT\n\n".to_string();
    let mut cues = 0;
    let mut previous_start = 0;
    for block in iter {
        let mut lines = block.into_iter();
        let first = lines.next()?;
        if format == SubtitleFormat::Vtt
            && (first == "STYLE"
                || first == "REGION"
                || first == "NOTE"
                || first.starts_with("NOTE ")
                || first.starts_with("NOTE\t"))
        {
            continue;
        }
        let time = if first.contains("-->") {
            first
        } else {
            if format == SubtitleFormat::Srt && !first.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            lines.next()?
        };
        let (start, end) = cue_times(time, format)?;
        if start < previous_start {
            return None;
        }
        previous_start = start;
        cues += 1;
        if cues > MAX_CUES {
            return None;
        }
        let include = end > offset;
        if include {
            output.push_str(&format!(
                "{} --> {}\n",
                vtt_time(start.saturating_sub(offset)),
                vtt_time(end - offset)
            ));
        }
        let mut has_text = false;
        for line in lines {
            has_text = true;
            if !include {
                continue;
            }
            for ch in line.chars() {
                match ch {
                    '&' => output.push_str("&amp;"),
                    '<' => output.push_str("&lt;"),
                    '>' => output.push_str("&gt;"),
                    _ => output.push(ch),
                }
                if output.len() > MAX_VTT_BYTES {
                    return None;
                }
            }
            output.push('\n');
        }
        if !has_text {
            return None;
        }
        if include {
            output.push('\n');
        }
        if output.len() > MAX_VTT_BYTES {
            return None;
        }
    }
    (cues > 0).then_some(output)
}

/// Posters are exact adjacent sidecars, in preference order. For an album or
/// a movie stored in its own folder, conventional folder/cover/poster images
/// are accepted. Other paths, SVG, external artwork URLs, and image playlists
/// are deliberately not supported.
fn artwork_candidates(media: &Path, backdrop: bool) -> Vec<PathBuf> {
    let Some(parent) = media.parent() else {
        return vec![];
    };
    let Some(stem) = media.file_stem().and_then(|s| s.to_str()) else {
        return vec![];
    };
    let mut candidates = Vec::new();
    let bases = if backdrop {
        vec![
            format!("{stem}-fanart"),
            format!("{stem}-backdrop"),
            format!("{stem}.fanart"),
            format!("{stem}.backdrop"),
            "fanart".into(),
            "backdrop".into(),
        ]
    } else {
        vec![
            format!("{stem}-poster"),
            format!("{stem}.poster"),
            stem.to_string(),
            "poster".into(),
            "cover".into(),
            "folder".into(),
        ]
    };
    for base in bases {
        for ext in ["jpg", "jpeg", "png", "webp"] {
            let candidate = parent.join(format!("{base}.{ext}"));
            if candidate != media && !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
    }
    candidates
}
fn le32(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}
fn be32(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.try_into().ok()?))
}
fn be16(bytes: &[u8]) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.try_into().ok()?))
}
fn le16(bytes: &[u8]) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.try_into().ok()?))
}
fn jpeg_dimensions(b: &[u8]) -> Option<(u32, u32)> {
    if !b.starts_with(&[0xff, 0xd8, 0xff]) {
        return None;
    }
    let mut i = 2;
    while i < b.len() {
        if *b.get(i)? != 0xff {
            return None;
        }
        while b.get(i) == Some(&0xff) {
            i += 1;
        }
        let marker = *b.get(i)?;
        i += 1;
        if matches!(marker, 0xd9 | 0xda | 0x00) {
            return None;
        }
        if matches!(marker, 0x01 | 0xd0..=0xd8) {
            continue;
        }
        let len = be16(b.get(i..i + 2)?)? as usize;
        if len < 2 || i.checked_add(len)? > b.len() {
            return None;
        }
        if matches!(marker,0xc0..=0xc3|0xc5..=0xc7|0xc9..=0xcb|0xcd..=0xcf) && len >= 8 {
            return Some((
                be16(b.get(i + 5..i + 7)?)? as u32,
                be16(b.get(i + 3..i + 5)?)? as u32,
            ));
        }
        i += len;
    }
    None
}
fn webp_dimensions(b: &[u8]) -> Option<(u32, u32)> {
    if b.get(0..4)? != b"RIFF" || b.get(8..12)? != b"WEBP" {
        return None;
    }
    let riff_size = le32(b.get(4..8)?)? as usize;
    if riff_size.checked_add(8)? != b.len() {
        return None;
    }
    let chunk = b.get(12..16)?;
    let n = le32(b.get(16..20)?)? as usize;
    let data = b.get(20..20usize.checked_add(n)?)?;
    match chunk {
        b"VP8X" if data.len() == 10 && data[0] & 0x02 == 0 => Some((
            u32::from_le_bytes([data[4], data[5], data[6], 0]) + 1,
            u32::from_le_bytes([data[7], data[8], data[9], 0]) + 1,
        )),
        b"VP8L" if data.len() >= 5 && data[0] == 0x2f => {
            let bits = le32(&data[1..5])?;
            Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        b"VP8 " if data.len() >= 10 && data[0] & 1 == 0 && data[3..6] == [0x9d, 0x01, 0x2a] => {
            Some((
                (le16(&data[6..8])? & 0x3fff) as u32,
                (le16(&data[8..10])? & 0x3fff) as u32,
            ))
        }
        _ => None,
    }
}
pub(crate) fn artwork_mime(path: &Path, bytes: &[u8]) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let (mime, w, h) = match ext.as_str() {
        "jpg" | "jpeg" => {
            let (w, h) = jpeg_dimensions(bytes)?;
            ("image/jpeg", w, h)
        }
        "png" => {
            if !bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                || be32(bytes.get(8..12)?)? != 13
                || bytes.get(12..16)? != b"IHDR"
            {
                return None;
            }
            (
                "image/png",
                be32(bytes.get(16..20)?)?,
                be32(bytes.get(20..24)?)?,
            )
        }
        "webp" => {
            let (w, h) = webp_dimensions(bytes)?;
            ("image/webp", w, h)
        }
        _ => return None,
    };
    if w == 0
        || h == 0
        || w > MAX_IMAGE_DIMENSION
        || h > MAX_IMAGE_DIMENSION
        || u64::from(w) * u64::from(h) > MAX_IMAGE_PIXELS
    {
        return None;
    }
    Some(mime)
}
pub async fn artwork(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    art_response(state, id, headers, false).await
}
pub async fn backdrop(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    art_response(state, id, headers, true).await
}
async fn art_response(
    state: AppState,
    id: i64,
    headers: HeaderMap,
    backdrop: bool,
) -> ApiResult<Response> {
    let user = authenticated(&state, &headers).await?;
    let media = authorized_media_path(&state, user.id, id).await?;
    let _permit = sidecar_permit()?;
    let parent = parent_of(&media)?;
    for candidate in artwork_candidates(&media, backdrop) {
        let Some(file) = adjacent_file(&candidate, parent).await else {
            continue;
        };
        let Ok(bytes) = read_bounded(&file, MAX_ARTWORK_BYTES).await else {
            continue;
        };
        let Some(mime) = artwork_mime(&file, &bytes) else {
            continue;
        };
        return Ok(([(header::CONTENT_TYPE, mime)], bytes).into_response());
    }
    // Photos without a separate cover should still have a recognizable card.
    // Reuse the bounded, validated original photo only for approved bitmap
    // formats within the artwork size/pixel limit; larger originals remain
    // playable through the normal authorized stream, not the thumbnail route.
    if !backdrop && crate::media_mime(&media).is_some_and(|mime| mime.starts_with("image/")) {
        if let Ok(bytes) = read_bounded(&media, MAX_ARTWORK_BYTES).await {
            if let Some(mime) = artwork_mime(&media, &bytes) {
                return Ok(([(header::CONTENT_TYPE, mime)], bytes).into_response());
            }
        }
    }
    crate::tmdb::cached_image(&state, user.id, id, backdrop).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{create_user, db, new_token, now, open_database, router, state, token_hash};
    use axum::{
        body::{to_bytes, Body},
        http::Request,
    };
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use rusqlite::params;
    use tower::ServiceExt;

    #[test]
    fn plain_vtt_output_and_rejections() {
        let srt=b"1\r\n00:00:01,000 --> 00:00:02,234\r\n<i>Hi</i> & hello\r\n\r\n2\r\n00:00:02,900 --> 00:00:03,000\r\nBye\r\n";
        let expected="WEBVTT\n\n00:00:01.000 --> 00:00:02.234\n&lt;i&gt;Hi&lt;/i&gt; &amp; hello\n\n00:00:02.900 --> 00:00:03.000\nBye\n\n";
        assert_eq!(to_webvtt(srt, SubtitleFormat::Srt).unwrap(), expected);
        let vtt=b"WEBVTT\n\nNOTE private\nignored\n\nSTYLE\n::cue { color: red }\n\nname\n00:01.000 --> 00:02.000 line:0\nhello <script>\n";
        let output = to_webvtt(vtt, SubtitleFormat::Vtt).unwrap();
        assert_eq!(
            output,
            "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nhello &lt;script&gt;\n\n"
        );
        for bad in [
            b"2\n00:00:01,000 --> 00:00:00,000\nNo".as_slice(),
            b"2\n00:60:00,000 --> 00:60:01,000\nNo".as_slice(),
            b"Bad".as_slice(),
            b"2\n00:00:01,000 --> 00:00:02,000\n\0bad".as_slice(),
        ] {
            assert!(to_webvtt(bad, SubtitleFormat::Srt).is_none());
        }
        assert!(to_webvtt(&vec![b'x'; MAX_SUBTITLE_BYTES + 1], SubtitleFormat::Srt).is_none());
        assert!(matching_track("Movie", "Movie.en-US.srt").is_some());
        assert!(matching_track("Movie", "Movie.en.forced.vtt").is_some());
        assert!(matching_track("Movie", "Movie2.en.srt").is_none());
        assert!(matching_track("Movie", "Movie.en.evil.srt").is_none());
        assert!(matching_track("Movie", "Movie.ass").is_none());
    }
    fn png() -> Vec<u8> {
        STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jL5sAAAAASUVORK5CYII=").unwrap()
    }

    #[test]
    fn artwork_headers_and_limits() {
        let image = png();
        assert_eq!(
            artwork_mime(Path::new("cover.png"), &image),
            Some("image/png")
        );
        assert!(artwork_mime(Path::new("cover.jpg"), &image).is_none());
        let mut giant = image;
        giant[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(artwork_mime(Path::new("cover.png"), &giant).is_none());
        assert!(artwork_mime(Path::new("cover.png"), b"<svg/>").is_none());
        let jpeg = [0xff, 0xd8, 0xff, 0xc0, 0, 8, 8, 0, 1, 0, 1, 1];
        assert_eq!(
            artwork_mime(Path::new("cover.jpg"), &jpeg),
            Some("image/jpeg")
        );
        let webp = [
            b'R', b'I', b'F', b'F', 18, 0, 0, 0, b'W', b'E', b'B', b'P', b'V', b'P', b'8', b'L', 5,
            0, 0, 0, 0x2f, 0, 0, 0, 0, 0,
        ];
        assert_eq!(
            artwork_mime(Path::new("cover.webp"), &webp),
            Some("image/webp")
        );
    }

    #[tokio::test]
    async fn real_routes_enforce_media_access_and_local_sidecars() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("media");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("Movie.mp4"), b"fixture").unwrap();
        std::fs::write(
            root.join("Movie.en.srt"),
            b"1\n00:00:01,000 --> 00:00:02,000\nHello\n",
        )
        .unwrap();
        std::fs::write(root.join("Other.en.srt"), b"should never be served").unwrap();
        std::fs::write(root.join("Movie-poster.png"), png()).unwrap();
        let outside = tmp.path().join("private.srt");
        std::fs::write(&outside, b"private").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, root.join("Movie.fr.srt")).unwrap();
        let mut conn = open_database(&tmp.path().join("db")).unwrap();
        create_user(&mut conn, "admin", "fixture-password-admin", true).unwrap();
        create_user(&mut conn, "viewer", "fixture-password-viewer", false).unwrap();
        let s = state(conn, root.canonicalize().unwrap()).unwrap();
        crate::catalog::scan_all(&s).await.unwrap();
        let token = new_token();
        let viewer = new_token();
        let admin_hash = token_hash(&token);
        let viewer_hash = token_hash(&viewer);
        let (media_id, viewer_id) = db(&s, move |c| {
            let a: i64 = c.query_row("SELECT id FROM users WHERE username='admin'", [], |r| {
                r.get(0)
            })?;
            let v: i64 = c.query_row("SELECT id FROM users WHERE username='viewer'", [], |r| {
                r.get(0)
            })?;
            c.execute(
                "INSERT INTO sessions(token_hash,user_id,expires_at) VALUES(?1,?2,?3)",
                params![admin_hash, a, now() + 1000],
            )?;
            c.execute(
                "INSERT INTO sessions(token_hash,user_id,expires_at) VALUES(?1,?2,?3)",
                params![viewer_hash, v, now() + 1000],
            )?;
            c.execute("INSERT INTO restrictions VALUES(?1)", [v])?;
            let id: i64 = c.query_row(
                "SELECT id FROM media WHERE file_path='Movie.mp4'",
                [],
                |r| r.get(0),
            )?;
            Ok((id, v))
        })
        .await
        .unwrap();
        assert!(viewer_id > 0);
        let app = router(s);
        let get = |path: String, auth: Option<&str>| {
            let mut request = Request::builder()
                .uri(path)
                .header(header::HOST, "127.0.0.1:8096");
            if let Some(t) = auth {
                request = request.header(header::AUTHORIZATION, format!("Bearer {t}"));
            }
            app.clone().oneshot(request.body(Body::empty()).unwrap())
        };
        let sub_path = format!("/api/media/{media_id}/subtitles");
        let art_path = format!("/api/media/{media_id}/artwork");
        assert_eq!(
            get(sub_path.clone(), None).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            get(sub_path.clone(), Some(&viewer)).await.unwrap().status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            get(art_path.clone(), Some(&viewer)).await.unwrap().status(),
            StatusCode::NOT_FOUND
        );
        let r = get(sub_path, Some(&token)).await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let list: serde_json::Value =
            serde_json::from_slice(&to_bytes(r.into_body(), 65536).await.unwrap()).unwrap();
        let tracks = list.as_array().unwrap();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0]["language"], "en");
        assert!(tracks[0].get("path").is_none());
        let url = tracks[0]["url"].as_str().unwrap().to_string();
        let r = get(url.clone(), Some(&token)).await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.headers()[header::CONTENT_TYPE], "text/vtt; charset=utf-8");
        assert_eq!(
            &to_bytes(r.into_body(), 65536).await.unwrap()[..],
            b"WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nHello\n\n"
        );
        assert_eq!(
            get(url, Some(&viewer)).await.unwrap().status(),
            StatusCode::NOT_FOUND
        );
        let r = get(art_path, Some(&token)).await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.headers()[header::CONTENT_TYPE], "image/png");
        assert_eq!(
            &to_bytes(r.into_body(), 65536).await.unwrap()[..],
            png().as_slice()
        );
    }
}
