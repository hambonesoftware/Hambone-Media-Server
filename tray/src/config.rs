//! Shared launcher.json format used by native first-run setup and optional legacy script.
#![cfg_attr(not(any(windows, test)), allow(dead_code))]
use serde::Deserialize;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

#[derive(Debug, Deserialize)]
pub struct Settings {
    media: PathBuf,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    ffmpeg: Option<PathBuf>,
    #[serde(default)]
    ffprobe: Option<PathBuf>,
    #[serde(default = "cpu")]
    encoder: String,
    #[serde(default, rename = "scanInterval")]
    scan_interval: u32,
}
pub fn default_port() -> u16 {
    8096
}
fn cpu() -> String {
    "cpu".to_string()
}
impl Settings {
    pub fn read(path: &Path) -> Result<Self, String> {
        use std::io::Read;
        let file =
            std::fs::File::open(path).map_err(|e| format!("Cannot read launcher.json: {e}"))?;
        let mut bytes = Vec::new();
        file.take(65537)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        Self::parse(&bytes)
    }
    fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > 65536 {
            return Err("launcher.json exceeds 64 KiB.".into());
        }
        let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
        let mut value: Self = serde_json::from_slice(bytes).map_err(|_| {
            "Invalid launcher.json; edit or move it aside to run setup again.".to_string()
        })?;
        if value.port == 0 {
            return Err("Configured port must be 1-65535.".into());
        }
        // PowerShell wizard writes empty strings when optional tool paths are skipped.
        if value
            .ffmpeg
            .as_ref()
            .is_some_and(|p| p.as_os_str().is_empty())
        {
            value.ffmpeg = None;
        }
        if value
            .ffprobe
            .as_ref()
            .is_some_and(|p| p.as_os_str().is_empty())
        {
            value.ffprobe = None;
        }
        if !matches!(value.encoder.as_str(), "cpu" | "nvenc" | "qsv" | "amf")
            || value.scan_interval > 1440
        {
            return Err("Invalid encoder or scan interval in launcher.json.".into());
        }
        if value.ffmpeg.is_none() && value.encoder != "cpu" {
            return Err("Hardware encoder requires FFmpeg.".into());
        }
        Ok(value)
    }
    pub fn select_available_port(&mut self, path: &Path) -> Result<(), String> {
        if std::net::TcpListener::bind(("127.0.0.1", self.port)).is_ok() {
            return Ok(());
        }
        // Probe a free IPv4 loopback port; the actual server must bind it
        // independently, so a race still fails safely without touching listeners.
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        use std::io::Read;
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .map_err(|e| e.to_string())?
            .take(65537)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 65536 {
            return Err("launcher.json exceeds limit.".into());
        }
        let mut value: serde_json::Value =
            serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
                .map_err(|e| e.to_string())?;
        value
            .as_object_mut()
            .ok_or("Invalid launcher settings")?
            .insert("port".into(), port.into());
        let mut tmp =
            tempfile::NamedTempFile::new_in(path.parent().ok_or("Missing config directory")?)
                .map_err(|e| e.to_string())?;
        serde_json::to_writer_pretty(&mut tmp, &value).map_err(|e| e.to_string())?;
        tmp.as_file().sync_all().map_err(|e| e.to_string())?;
        tmp.persist(path).map_err(|e| e.to_string())?;
        self.port = port;
        Ok(())
    }
    pub fn args(&self, data: &Path) -> Result<Vec<OsString>, String> {
        if !self.media.is_absolute() || !self.media.is_dir() {
            return Err(
                "Configured primary media directory does not exist or is not absolute.".into(),
            );
        }
        let mut args = vec![
            "--data-dir".into(),
            data.as_os_str().to_owned(),
            "serve".into(),
            "--media-root".into(),
            self.media.as_os_str().to_owned(),
        ];
        for (flag, path, expected) in [
            ("--ffmpeg", &self.ffmpeg, "ffmpeg.exe"),
            ("--ffprobe", &self.ffprobe, "ffprobe.exe"),
        ] {
            if let Some(p) = path {
                if !p.is_absolute()
                    || !p.is_file()
                    || !p
                        .file_name()
                        .and_then(|s| s.to_str())
                        .is_some_and(|n| n.eq_ignore_ascii_case(expected))
                {
                    return Err(format!(
                        "Configured {expected} path must be an existing absolute executable."
                    ));
                }
                args.push(flag.into());
                args.push(p.as_os_str().to_owned());
            }
        }
        args.extend(["--encoder".into(), self.encoder.clone().into()]);
        args.extend([
            "--scan-interval-minutes".into(),
            self.scan_interval.to_string().into(),
        ]);
        // Explicit bind guarantees this companion never expands exposure.
        args.extend([
            "--bind".into(),
            "127.0.0.1".into(),
            "--port".into(),
            self.port.to_string().into(),
        ]);
        Ok(args)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn config_file_produces_only_loopback_server_arguments() {
        let folder = std::env::temp_dir().join(format!(
            "hambone-tray-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&folder).unwrap();
        let cfg = folder.join("launcher.json");
        std::fs::write(
            &cfg,
            serde_json::json!({"media":folder,"encoder":"cpu","scanInterval":15}).to_string(),
        )
        .unwrap();
        let args = Settings::read(&cfg).unwrap().args(&folder).unwrap();
        assert!(args
            .windows(2)
            .any(|pair| pair[0] == "--bind" && pair[1] == "127.0.0.1"));
        assert!(args
            .windows(2)
            .any(|pair| pair[0] == "--port" && pair[1] == "8096"));
        let occupied = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let occupied_port = occupied.local_addr().unwrap().port();
        std::fs::write(
            &cfg,
            serde_json::json!({"media":folder,"port":occupied_port,"other":"preserved"})
                .to_string(),
        )
        .unwrap();
        let mut settings = Settings::read(&cfg).unwrap();
        settings.select_available_port(&cfg).unwrap();
        assert_ne!(settings.port, occupied_port);
        assert_eq!(Settings::read(&cfg).unwrap().port, settings.port);
        assert!(settings
            .args(&folder)
            .unwrap()
            .windows(2)
            .any(|pair| pair[0] == "--port" && pair[1] == settings.port.to_string().as_str()));
        let value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&cfg).unwrap()).unwrap();
        assert_eq!(value["other"], "preserved");
        assert!(std::net::TcpStream::connect(("127.0.0.1", occupied_port)).is_ok());
        assert!(args
            .windows(2)
            .any(|pair| pair[0] == "--scan-interval-minutes" && pair[1] == "15"));
        std::fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn wizard_bom_empty_tools_and_defaults() {
        let mut raw = vec![0xef, 0xbb, 0xbf];
        raw.extend_from_slice(br#"{"media":"C:\\Movies and TV","ffmpeg":"","ffprobe":"","encoder":"cpu","scanInterval":0}"#);
        let s = Settings::parse(&raw).unwrap();
        assert!(s.ffmpeg.is_none() && s.ffprobe.is_none());
        assert_eq!(s.encoder, "cpu");
        assert_eq!(s.scan_interval, 0);
        assert!(Settings::parse(br#"{"media":"C:\\M","encoder":"bogus"}"#).is_err());
        assert!(Settings::parse(br#"{"media":"C:\\M","scanInterval":1441}"#).is_err());
        assert!(Settings::parse(br#"{"media":"C:\\M","encoder":"nvenc"}"#).is_err());
        assert!(Settings::parse(&vec![0; 65537]).is_err());
    }
}
