//! First-run, operator-local setup. No PowerShell dependency, no network, no passwords in config.
use super::*;
use std::io::{self, Write};
#[derive(Serialize)]
struct LauncherSettings {
    media: PathBuf,
    port: u16,
    ffmpeg: Option<PathBuf>,
    ffprobe: Option<PathBuf>,
    encoder: String,
    #[serde(rename = "scanInterval")]
    scan_interval: u64,
}
fn prompt(label: &str) -> anyhow::Result<String> {
    print!("{label}");
    io::stdout().flush()?;
    let mut input = String::new();
    if io::stdin().read_line(&mut input)? == 0 {
        bail!("Setup cancelled")
    }
    Ok(input.trim().to_owned())
}
fn path_input(s: &str) -> PathBuf {
    PathBuf::from(s.trim_matches('"'))
}
fn optional_exe(label: &str, name: &str) -> anyhow::Result<Option<PathBuf>> {
    let input = prompt(label)?;
    if input.is_empty() {
        return Ok(None);
    }
    let p = path_input(&input);
    let expected = format!("{name}.exe");
    if !p.is_absolute()
        || !p.is_file()
        || !p
            .file_name()
            .and_then(|v| v.to_str())
            .is_some_and(|v| v.eq_ignore_ascii_case(name) || v.eq_ignore_ascii_case(&expected))
    {
        bail!("Choose an existing absolute {name} executable path")
    }
    Ok(Some(p))
}
pub fn run(conn: &mut Connection, data: &Path) -> anyhow::Result<()> {
    println!("Hambone Media Server — first-run setup");
    println!("Everything stays on this PC; choose an existing media directory.");
    let path = data.join("launcher.json");
    let settings = if path.exists() {
        println!("Existing launcher settings will be preserved.");
        None
    } else {
        let pinned: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key='media_root'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let input = if let Some(root) = &pinned {
            prompt(&format!("Primary media directory [{root}]: "))?
        } else {
            prompt("Primary media directory: ")?
        };
        let root = if input.is_empty() {
            PathBuf::from(
                pinned
                    .clone()
                    .ok_or_else(|| anyhow!("Media directory is required"))?,
            )
        } else {
            path_input(&input)
        };
        let root = root
            .canonicalize()
            .context("Media directory does not exist")?;
        if !root.is_dir() {
            bail!("Media root must be an existing directory")
        }
        if pinned.as_ref().is_some_and(|p| Path::new(p) != root) {
            bail!("This database already belongs to another primary media directory")
        }
        let ffmpeg = optional_exe(
            "Optional trusted ffmpeg.exe absolute path (Enter to skip): ",
            "ffmpeg",
        )?;
        let ffprobe = optional_exe(
            "Optional trusted ffprobe.exe absolute path (Enter to skip): ",
            "ffprobe",
        )?;
        let encoder = if ffmpeg.is_some() {
            let e = prompt("Encoder cpu/nvenc/qsv/amf [cpu]: ")?.to_ascii_lowercase();
            if e.is_empty() {
                "cpu".into()
            } else if matches!(e.as_str(), "cpu" | "nvenc" | "qsv" | "amf") {
                e
            } else {
                bail!("Invalid encoder")
            }
        } else {
            "cpu".into()
        };
        let interval = prompt("Auto-scan interval in minutes, 0-1440 [0]: ")?;
        let interval = if interval.is_empty() {
            0
        } else {
            interval.parse::<u64>().context("Invalid interval")?
        };
        if interval > 1440 {
            bail!("Auto-scan interval must be 0-1440")
        }
        let suggested = if std::net::TcpListener::bind(("127.0.0.1", 8096)).is_ok() {
            8096
        } else {
            std::net::TcpListener::bind(("127.0.0.1", 0))?
                .local_addr()?
                .port()
        };
        let port = loop {
            let input = prompt(&format!("Local dashboard port [{suggested}]: "))?;
            let port = if input.is_empty() {
                Some(suggested)
            } else {
                input.parse::<u16>().ok().filter(|p| *p > 0)
            };
            if let Some(p) = port {
                if std::net::TcpListener::bind(("127.0.0.1", p)).is_ok() {
                    break p;
                }
            }
            println!("Choose an available local port (1-65535).");
        };
        Some(LauncherSettings {
            media: root,
            port,
            ffmpeg,
            ffprobe,
            encoder,
            scan_interval: interval,
        })
    };
    let admins: i64 =
        conn.query_row("SELECT COUNT(*) FROM users WHERE admin=1", [], |r| r.get(0))?;
    if admins == 0 {
        let u = prompt("First administrator username [admin]: ")?;
        let u = if u.is_empty() { "admin".to_owned() } else { u };
        let password = Zeroizing::new(rpassword::prompt_password(
            "Local password (minimum 12 bytes): ",
        )?);
        let confirm = Zeroizing::new(rpassword::prompt_password("Confirm password: ")?);
        if *password != *confirm {
            bail!("Passwords do not match")
        }
        create_user(conn, &u, &password, true)?;
        println!("Local administrator created.");
    } else {
        println!("Existing local administrator retained.");
    }
    if let Some(settings) = settings {
        let mut tmp = tempfile::NamedTempFile::new_in(data)?;
        serde_json::to_writer_pretty(&mut tmp, &settings)?;
        tmp.write_all(b"\n")?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(&path)
            .map_err(|e| anyhow!("Could not safely save launcher settings: {}", e.error))?;
    }
    println!("Hambone setup saved. The tray will start the local server.");
    Ok(())
}
