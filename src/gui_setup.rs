//! Local native GUI setup and verified health preflight. No network exposure or credentials stored.
use super::*;
use std::{
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GuiSettings {
    pub media: PathBuf,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default)]
    pub ffmpeg: Option<PathBuf>,
    #[serde(default)]
    pub ffprobe: Option<PathBuf>,
    #[serde(default = "default_encoder")]
    pub encoder: String,
    #[serde(default, rename = "scanInterval")]
    pub scan_interval: u64,
    #[serde(default = "default_bind")]
    pub bind: IpAddr,
    #[serde(default, rename = "tlsCert")]
    pub tls_cert: Option<PathBuf>,
    #[serde(default, rename = "tlsKey")]
    pub tls_key: Option<PathBuf>,
    #[serde(default)]
    pub hosts: Vec<String>,
}
/// Private IPv4 addresses allowed by the native HTTPS setup. RFC6598 is useful
/// with an already configured private overlay; never provision a VPN or bind publicly.
pub fn supported_private_ipv4(ip: Ipv4Addr) -> bool {
    ip.is_private() || (ip.octets()[0] == 100 && (64..=127).contains(&ip.octets()[1]))
}
fn default_port() -> u16 {
    8096
}
fn default_encoder() -> String {
    "cpu".into()
}
fn default_bind() -> IpAddr {
    Ipv4Addr::LOCALHOST.into()
}
fn count_admins(conn: &Connection) -> anyhow::Result<i64> {
    Ok(conn.query_row("SELECT COUNT(*) FROM users WHERE admin=1", [], |r| r.get(0))?)
}
pub fn has_admin(data: &Path) -> anyhow::Result<bool> {
    if !data.join("hambone.sqlite3").is_file() {
        return Ok(false);
    }
    Ok(count_admins(&open_database(data)?)? > 0)
}
fn bounded_bytes(path: &Path, max: usize) -> anyhow::Result<Vec<u8>> {
    let mut data = Vec::new();
    std::fs::File::open(path)?
        .take((max + 1) as u64)
        .read_to_end(&mut data)?;
    if data.len() > max {
        bail!("Local file exceeds allowed size");
    }
    Ok(data)
}
pub fn read_settings(data: &Path) -> anyhow::Result<Option<GuiSettings>> {
    let path = data.join("launcher.json");
    if !path.exists() {
        return Ok(None);
    }
    let bytes = bounded_bytes(&path, 65536)?;
    let raw = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    Ok(Some(
        serde_json::from_slice(raw).context("Invalid local launcher settings")?,
    ))
}
fn validate_exe(path: &mut Option<PathBuf>, name: &str) -> anyhow::Result<()> {
    if path.as_ref().is_some_and(|p| p.as_os_str().is_empty()) {
        *path = None;
    }
    if let Some(p) = path {
        let expected = format!("{name}.exe");
        if !p.is_absolute()
            || !p.is_file()
            || !p
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(name) || n.eq_ignore_ascii_case(&expected))
        {
            bail!("Choose an existing absolute {name} executable path");
        }
    }
    Ok(())
}
fn validate_settings(conn: &Connection, s: &mut GuiSettings) -> anyhow::Result<()> {
    if !s.media.is_absolute() {
        bail!("Media directory must be an absolute path");
    }
    s.media = s
        .media
        .canonicalize()
        .context("Media directory does not exist")?;
    if !s.media.is_dir() {
        bail!("Media root must be an existing directory")
    }
    if s.media.to_str().is_none() {
        bail!("Media directory must have a Unicode path")
    }
    let pinned: Option<String> = conn
        .query_row(
            "SELECT value FROM settings WHERE key='media_root'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if pinned.as_ref().is_some_and(|p| Path::new(p) != s.media) {
        bail!("This database already belongs to another primary media directory");
    }
    validate_exe(&mut s.ffmpeg, "ffmpeg")?;
    validate_exe(&mut s.ffprobe, "ffprobe")?;
    if !matches!(s.encoder.as_str(), "cpu" | "nvenc" | "qsv" | "amf")
        || s.scan_interval > 1440
        || (s.ffmpeg.is_none() && s.encoder != "cpu")
    {
        bail!("Invalid encoder or scan interval; hardware encoding requires FFmpeg");
    }
    if s.tls_cert.is_some() != s.tls_key.is_some() {
        bail!("TLS requires both certificate and private key")
    }
    for path in [&s.tls_cert, &s.tls_key].into_iter().flatten() {
        if !path.is_absolute() || !path.is_file() {
            bail!("TLS files must be existing absolute paths")
        }
    }
    security::Security::new(s.bind, s.port, s.tls_cert.is_some(), s.hosts.clone())?;
    if s.tls_cert.is_some() && !s.hosts.iter().any(|h| h == &s.bind.to_string()) {
        bail!("GUI HTTPS requires the certificate's exact bind IP host")
    }
    Ok(())
}
/// Call only while the owned server child is stopped. Existing admins are never overwritten.
pub fn save(
    data: &Path,
    mut settings: GuiSettings,
    initial_admin: Option<(&str, &str)>,
) -> anyhow::Result<()> {
    let mut conn = open_database(data)?;
    validate_settings(&conn, &mut settings)?;
    let admins = count_admins(&conn)?;
    if admins == 0 && initial_admin.is_none() {
        bail!("First administrator credentials are required")
    }
    if admins > 0 && initial_admin.is_some() {
        bail!("An administrator already exists; setup cannot replace it")
    }
    let path = data.join("launcher.json");
    let mut tmp = tempfile::NamedTempFile::new_in(data)?;
    serde_json::to_writer_pretty(&mut tmp, &settings)?;
    tmp.write_all(b"\n")?;
    tmp.as_file().sync_all()?;
    // Commit the local account first; if settings persistence fails the account still
    // exists and can be retained on retry. Password is never serialized or logged.
    if let Some((username, password)) = initial_admin {
        create_user(&mut conn, username, password, true)?;
    }
    tmp.persist(&path)
        .map_err(|e| anyhow!("Could not safely save launcher settings: {}", e.error))?;
    Ok(())
}
/// Add a chosen local directory with existing catalog validation. Use while stopped.
pub fn add_library(data: &Path, name: &str, kind: &str, root: &Path) -> anyhow::Result<()> {
    if !has_admin(data)? {
        bail!("Complete local administrator setup first");
    }
    catalog::add_library(&open_database(data)?, name, kind, root)
}
/// Create a new private database backup; existing files are never overwritten.
pub fn backup_database(data: &Path, output: &Path) -> anyhow::Result<()> {
    if !has_admin(data)? {
        bail!("Complete local administrator setup first");
    }
    ops::backup(&open_database(data)?, output)
}
/// Restore a chosen Hambone snapshot while the owned server child is stopped.
/// Keep a consistent recovery snapshot of the current database and replace
/// the active file only after validating the staged database on the same volume.
pub fn restore_database(data: &Path, source: &Path) -> anyhow::Result<PathBuf> {
    let active = data.join("hambone.sqlite3");
    let source = source
        .canonicalize()
        .context("Backup file is unavailable")?;
    if !active.is_file() || !source.is_file() || active.canonicalize()? == source {
        bail!("Choose a separate backup file and an existing local installation");
    }
    let mut settings =
        read_settings(data)?.ok_or_else(|| anyhow!("Local server settings are missing"))?;
    let stage = tempfile::Builder::new()
        .prefix("restore-stage-")
        .tempdir_in(data)?;
    let staged = stage.path().join("database");
    ops::restore_new(&source, &staged)?;
    {
        let restored = open_database(&staged)?;
        if count_admins(&restored)? == 0 {
            bail!("Backup does not contain a local administrator");
        }
        validate_settings(&restored, &mut settings)?;
        catalog::pin_primary(&restored, &settings.media)?;
        // No old session may survive either a backup restoration or a later
        // application migration. The source itself is never modified.
        restored.execute("DELETE FROM sessions", [])?;
        close_wal(&restored)?;
    }
    let recovery = tempfile::Builder::new()
        .prefix("recovery-before-restore-")
        .tempdir_in(data)?;
    let retained = recovery.path().join("hambone.sqlite3");
    {
        let current = open_database(data)?;
        ops::backup(&current, &retained)
            .context("Could not retain the current database; restore cancelled")?;
        close_wal(&current)?;
    }
    // A stale WAL must never be attached to the replacement database.
    for directory in [data, staged.as_path()] {
        for suffix in ["-wal", "-shm"] {
            if directory.join(format!("hambone.sqlite3{suffix}")).exists() {
                bail!("SQLite database is still in use; stop every local server instance before restoring");
            }
        }
    }
    // Flush the staged and retained snapshots before the single same-volume
    // replacement. std::fs::rename replaces an existing regular file on Windows
    // and Unix. If the replacement fails, active remains unchanged.
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(staged.join("hambone.sqlite3"))?
        .sync_all()?;
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&retained)?
        .sync_all()?;
    let retained_dir = recovery.keep();
    std::fs::rename(staged.join("hambone.sqlite3"), &active)
        .context("Could not replace the database; the existing installation and recovery snapshot were retained")?;
    Ok(retained_dir.join("hambone.sqlite3"))
}
fn close_wal(conn: &Connection) -> anyhow::Result<()> {
    let (busy, _, _): (i64, i64, i64) =
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
    if busy != 0 {
        bail!("SQLite database is busy");
    }
    let mode: String = conn.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case("delete") {
        bail!("Could not close SQLite WAL safely");
    }
    Ok(())
}
pub fn generate_lan_cert(ip: Ipv4Addr, output: &Path) -> anyhow::Result<()> {
    lan_cert::generate(ip, output)
}
pub fn cert_fingerprint(path: &Path) -> anyhow::Result<String> {
    let bytes = bounded_bytes(path, 65536)?;
    Ok(Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":"))
}

struct DeadlineSocket {
    socket: TcpStream,
    deadline: Instant,
}
impl DeadlineSocket {
    fn remaining(&self) -> std::io::Result<Duration> {
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|n| !n.is_zero())
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::TimedOut, "Health check deadline")
            })
    }
}
impl Read for DeadlineSocket {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.socket.set_read_timeout(Some(self.remaining()?))?;
        self.socket.read(buf)
    }
}
impl Write for DeadlineSocket {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.socket.set_write_timeout(Some(self.remaining()?))?;
        self.socket.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.socket.flush()
    }
}
fn check_response(
    stream: &mut (impl Read + Write),
    bind: IpAddr,
    port: u16,
    expected: Option<&str>,
) -> anyhow::Result<bool> {
    let host = SocketAddr::new(bind, port);
    stream.write_all(
        format!("GET /api/health HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes(),
    )?;
    stream.flush()?;
    let mut data = Vec::new();
    let mut buf = [0u8; 512];
    loop {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            return Ok(false);
        }
        data.extend_from_slice(&buf[..n]);
        if data.len() > 8192 {
            return Ok(false);
        }
        let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") else {
            continue;
        };
        let header = std::str::from_utf8(&data[..end])?;
        if !header.starts_with("HTTP/1.1 200 ") {
            return Ok(false);
        }
        let Some(len) = header
            .split("\r\n")
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, v)| v.trim().parse::<usize>().ok())
        else {
            return Ok(false);
        };
        if len > 4096 {
            return Ok(false);
        }
        if data.len() < end + 4 + len {
            continue;
        }
        let value: serde_json::Value = serde_json::from_slice(&data[end + 4..end + 4 + len])?;
        return Ok(value["name"] == "Hambone Media Server"
            && expected.is_none_or(|id| value["tray_instance"] == id));
    }
}
fn probe_inner(
    bind: IpAddr,
    port: u16,
    root_ca: Option<&Path>,
    expected: Option<&str>,
) -> anyhow::Result<bool> {
    if root_ca.is_none() && !bind.is_loopback() {
        return Ok(false);
    }
    let deadline = Instant::now() + Duration::from_millis(700);
    let socket =
        TcpStream::connect_timeout(&SocketAddr::new(bind, port), Duration::from_millis(200))?;
    let stream = DeadlineSocket { socket, deadline };
    if let Some(root) = root_ca {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(rustls::pki_types::CertificateDer::from(bounded_bytes(
            root, 65536,
        )?))?;
        #[allow(deprecated)]
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
        let name = rustls::pki_types::ServerName::IpAddress(bind.into());
        let connection = rustls::ClientConnection::new(Arc::new(config), name)?;
        check_response(
            &mut rustls::StreamOwned::new(connection, stream),
            bind,
            port,
            expected,
        )
    } else {
        check_response(&mut { stream }, bind, port, expected)
    }
}
/// Exact IP SAN verification with generated DER root. Never downgrades HTTPS to HTTP.
pub fn probe_health(
    bind: IpAddr,
    port: u16,
    root_ca: Option<&Path>,
    expected: Option<&str>,
) -> bool {
    probe_inner(bind, port, root_ca, expected).unwrap_or(false)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn settings(root: PathBuf) -> GuiSettings {
        GuiSettings {
            media: root,
            port: 8096,
            ffmpeg: None,
            ffprobe: None,
            encoder: "cpu".into(),
            scan_interval: 0,
            bind: default_bind(),
            tls_cert: None,
            tls_key: None,
            hosts: vec![],
        }
    }
    #[test]
    fn gui_setup_preserves_admin_and_never_serializes_password() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let media = temp.path().join("media");
        std::fs::create_dir(&media).unwrap();
        let s = settings(media.clone());
        assert!(!has_admin(&data).unwrap());
        assert!(save(&data, s.clone(), None).is_err());
        save(
            &data,
            s.clone(),
            Some(("operator", "synthetic-test-password")),
        )
        .unwrap();
        assert!(has_admin(&data).unwrap());
        assert!(!std::fs::read_to_string(data.join("launcher.json"))
            .unwrap()
            .contains("synthetic-test-password"));
        assert!(save(&data, s.clone(), Some(("other", "another-password"))).is_err());
        let mut next = s.clone();
        next.port = 9000;
        save(&data, next, None).unwrap();
        assert_eq!(read_settings(&data).unwrap().unwrap().port, 9000);
        let mut invalid = s;
        invalid.bind = "0.0.0.0".parse().unwrap();
        assert!(save(&data, invalid, None).is_err());
        assert_eq!(read_settings(&data).unwrap().unwrap().port, 9000);
    }
    #[test]
    fn gui_restore_keeps_current_snapshot_and_rejects_wrong_root() {
        let t = tempfile::tempdir().unwrap();
        let data = t.path().join("data");
        let media = t.path().join("media");
        std::fs::create_dir(&media).unwrap();
        let s = settings(media.clone());
        save(&data, s.clone(), Some(("admin", "synthetic-test-password"))).unwrap();
        let conn = open_database(&data).unwrap();
        catalog::pin_primary(&conn, &media.canonicalize().unwrap()).unwrap();
        let first = t.path().join("first.sqlite3");
        ops::backup(&conn, &first).unwrap();
        drop(conn);
        let mut conn = open_database(&data).unwrap();
        create_user(&mut conn, "later", "synthetic-later-password", false).unwrap();
        drop(conn);
        let prior_config = std::fs::read(data.join("launcher.json")).unwrap();
        let recovery = restore_database(&data, &first).unwrap();
        assert!(recovery.is_file());
        let restored = open_database(&data).unwrap();
        assert_eq!(
            restored
                .query_row("SELECT count(*) FROM users", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            restored
                .query_row("SELECT count(*) FROM sessions", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        drop(restored);
        let retained =
            Connection::open_with_flags(&recovery, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .unwrap();
        assert_eq!(
            retained
                .query_row("SELECT count(*) FROM users", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            2
        );
        drop(retained);
        assert_eq!(
            std::fs::read(data.join("launcher.json")).unwrap(),
            prior_config
        );
        let wrong = t.path().join("other-data");
        let other = t.path().join("other-media");
        std::fs::create_dir(&other).unwrap();
        save(
            &wrong,
            settings(other.clone()),
            Some(("admin", "synthetic-other-password")),
        )
        .unwrap();
        let c = open_database(&wrong).unwrap();
        catalog::pin_primary(&c, &other.canonicalize().unwrap()).unwrap();
        let snapshot = t.path().join("wrong.sqlite3");
        ops::backup(&c, &snapshot).unwrap();
        drop(c);
        assert!(restore_database(&data, &snapshot).is_err());
        assert_eq!(
            std::fs::read(data.join("launcher.json")).unwrap(),
            prior_config
        );
        assert!(restore_database(&data, &data.join("hambone.sqlite3")).is_err());
    }
    // Real TLS socket: the same generated chain as the GUI, with the certificate
    // verified against the exact IP and only the supplied root.
    fn tls_health_test(certs: &Path, root: &Path, expected: &str) -> bool {
        use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};
        let chain = CertificateDer::pem_file_iter(certs.join("server-chain.pem"))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        let key = PrivateKeyDer::from_pem_file(certs.join("server-key.pem")).unwrap();
        #[allow(deprecated)]
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .unwrap();
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let worker = std::thread::spawn(move || {
            let (socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            socket
                .set_write_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut stream = rustls::StreamOwned::new(
                rustls::ServerConnection::new(Arc::new(config)).unwrap(),
                socket,
            );
            let mut req = [0; 512];
            if stream.read(&mut req).is_err() {
                return;
            }
            let body = r#"{"name":"Hambone Media Server","tray_instance":"expected-nonce"}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        });
        let result = probe_health(
            "127.0.0.1".parse().unwrap(),
            port,
            Some(root),
            Some(expected),
        );
        worker.join().unwrap();
        result
    }
    #[test]
    fn verified_tls_health_rejects_wrong_root_name_and_nonce() {
        let temp = tempfile::tempdir().unwrap();
        let correct = temp.path().join("correct");
        let wrong = temp.path().join("wrong");
        generate_lan_cert("127.0.0.1".parse().unwrap(), &correct).unwrap();
        generate_lan_cert("127.0.0.2".parse().unwrap(), &wrong).unwrap();
        let correct_root = correct.join("hambone-root.cer");
        let wrong_root = wrong.join("hambone-root.cer");
        assert!(tls_health_test(&correct, &correct_root, "expected-nonce"));
        assert!(!tls_health_test(&correct, &correct_root, "different-nonce"));
        assert!(!tls_health_test(&correct, &wrong_root, "expected-nonce"));
        assert!(!tls_health_test(&wrong, &wrong_root, "expected-nonce"));
        assert_ne!(
            cert_fingerprint(&correct_root).unwrap(),
            cert_fingerprint(&wrong_root).unwrap()
        );
    }
    #[test]
    fn probe_refuses_plaintext_nonloopback() {
        assert!(!probe_health(
            "192.168.1.2".parse().unwrap(),
            8096,
            None,
            None
        ))
    }
}
