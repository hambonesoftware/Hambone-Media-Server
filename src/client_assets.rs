//! Independently versioned same-origin client shell; pinned assets built into HMS.
//! All known assets are validated and loaded at startup, not resolved from URL paths.
use crate::{ApiError, ApiResult, AppState};
use anyhow::{bail, Context};
use axum::{
    body::Bytes,
    extract::{Path as AxPath, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Redirect, Response},
};
use std::{collections::HashMap, io::Read, path::PathBuf, sync::Arc};

const FILES: &[(&str, &str)] = &[
    ("index.html", "text/html; charset=utf-8"),
    ("app.js", "text/javascript; charset=utf-8"),
    ("style.css", "text/css; charset=utf-8"),
    ("manifest.webmanifest", "application/manifest+json"),
    ("sw.js", "text/javascript; charset=utf-8"),
    ("icon-192.png", "image/png"),
    ("icon-512.png", "image/png"),
    ("apple-touch-icon.png", "image/png"),
];
const MAX_FILE: usize = 2 * 1024 * 1024;
const MAX_TOTAL: usize = 8 * 1024 * 1024;

#[derive(Clone, Default)]
pub struct ClientAssets(Arc<HashMap<&'static str, (&'static str, Bytes)>>);
impl ClientAssets {
    fn embedded() -> Self {
        let data: &[(&str, &[u8])] = &[
            ("index.html", include_bytes!("../client/index.html")),
            ("app.js", include_bytes!("../client/app.js")),
            ("style.css", include_bytes!("../client/style.css")),
            (
                "manifest.webmanifest",
                include_bytes!("../client/manifest.webmanifest"),
            ),
            ("sw.js", include_bytes!("../client/sw.js")),
            ("icon-192.png", include_bytes!("../client/icon-192.png")),
            ("icon-512.png", include_bytes!("../client/icon-512.png")),
            (
                "apple-touch-icon.png",
                include_bytes!("../client/apple-touch-icon.png"),
            ),
        ];
        let assets = FILES
            .iter()
            .zip(data)
            .map(|(&(name, mime), &(embedded_name, bytes))| {
                assert_eq!(name, embedded_name);
                (name, (mime, Bytes::from_static(bytes)))
            })
            .collect();
        Self(Arc::new(assets))
    }
    pub fn configured(explicit: Option<PathBuf>) -> anyhow::Result<Self> {
        // The one-file HMS package has a reviewed client compiled in. Do not
        // automatically execute JavaScript from an adjacent arbitrary folder.
        let Some(path) = explicit else {
            return Ok(Self::embedded());
        };
        if !path.is_absolute() {
            bail!("--client-dir requires an absolute trusted client directory");
        }
        let root = path.canonicalize().context("Client directory not found")?;
        if !root.is_dir() {
            bail!("Client path must be a directory");
        }
        let mut files = HashMap::new();
        let mut total = 0;
        for &(name, mime) in FILES {
            let candidate = root.join(name);
            let m = std::fs::symlink_metadata(&candidate)
                .with_context(|| format!("Client package missing {name}"))?;
            if !m.is_file() || m.file_type().is_symlink() || m.len() > MAX_FILE as u64 {
                bail!("Invalid client asset {name}");
            }
            let path = candidate.canonicalize()?;
            if path.parent() != Some(root.as_path()) {
                bail!("Client asset must remain inside package: {name}");
            }
            let f = std::fs::File::open(path)?;
            if !f.metadata()?.is_file() {
                bail!("Invalid client asset {name}");
            }
            let mut data = Vec::new();
            f.take((MAX_FILE + 1) as u64).read_to_end(&mut data)?;
            if data.is_empty() || data.len() > MAX_FILE {
                bail!("Invalid client asset size: {name}");
            }
            total += data.len();
            if total > MAX_TOTAL {
                bail!("Client package exceeds size limit");
            }
            if mime == "image/png" {
                if !data.starts_with(b"\x89PNG\r\n\x1a\n") {
                    bail!("Invalid PNG asset {name}");
                }
            } else {
                std::str::from_utf8(&data)
                    .with_context(|| format!("Invalid UTF-8 client asset {name}"))?;
            }
            files.insert(name, (mime, Bytes::from(data)));
        }
        Ok(Self(Arc::new(files)))
    }
    pub fn enabled(&self) -> bool {
        !self.0.is_empty()
    }
    fn response(&self, name: &str) -> ApiResult<Response> {
        let (mime, data) = self.0.get(name).ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                "Mobile client package or asset not installed",
            )
        })?;
        let mut response = ([(header::CONTENT_TYPE, *mime)], data.clone()).into_response();
        if name == "sw.js" {
            response.headers_mut().insert(
                "service-worker-allowed",
                HeaderValue::from_static("/client/"),
            );
        }
        Ok(response)
    }
}
pub async fn redirect(State(state): State<AppState>) -> ApiResult<Redirect> {
    if !state.client.enabled() {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            "Mobile client package not installed",
        ));
    }
    Ok(Redirect::temporary("/client/"))
}
pub async fn index(State(state): State<AppState>) -> ApiResult<Response> {
    state.client.response("index.html")
}
pub async fn asset(
    State(state): State<AppState>,
    AxPath(file): AxPath<String>,
) -> ApiResult<Response> {
    state.client.response(&file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    fn fixture(root: &Path) {
        for &(name, mime) in FILES {
            let bytes = if mime == "image/png" {
                b"\x89PNG\r\n\x1a\nfixture".as_slice()
            } else {
                b"fixture".as_slice()
            };
            std::fs::write(root.join(name), bytes).unwrap();
        }
    }
    #[test]
    fn embedded_assets_are_complete_and_allowlisted() {
        let assets = ClientAssets::configured(None).unwrap();
        for &(name, _) in FILES {
            assert!(assets.response(name).is_ok());
        }
        assert!(assets.response("private.txt").is_err());
    }
    #[test]
    fn allowlist_immutable_snapshot_and_limits() {
        let temp = tempfile::tempdir().unwrap();
        fixture(temp.path());
        std::fs::write(temp.path().join("private.txt"), "not served").unwrap();
        let assets = ClientAssets::configured(Some(temp.path().into())).unwrap();
        assert!(assets.enabled());
        assert!(assets.response("index.html").is_ok());
        assert!(assets.response("private.txt").is_err());
        assert!(assets.response("../index.html").is_err());
        assert_eq!(
            assets.response("sw.js").unwrap().headers()["service-worker-allowed"],
            "/client/"
        );
        std::fs::remove_file(temp.path().join("index.html")).unwrap();
        assert!(assets.response("index.html").is_ok());
        assert!(ClientAssets::configured(Some(temp.path().into())).is_err());
        fixture(temp.path());
        std::fs::write(temp.path().join("app.js"), vec![0; MAX_FILE + 1]).unwrap();
        assert!(ClientAssets::configured(Some(temp.path().into())).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn symlink_rejected() {
        let temp = tempfile::tempdir().unwrap();
        fixture(temp.path());
        let other = tempfile::NamedTempFile::new().unwrap();
        std::fs::remove_file(temp.path().join("app.js")).unwrap();
        std::os::unix::fs::symlink(other.path(), temp.path().join("app.js")).unwrap();
        assert!(ClientAssets::configured(Some(temp.path().into())).is_err());
    }
}
