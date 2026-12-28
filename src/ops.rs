//! Local maintenance commands; backups are never exposed by the HTTP API.
use super::*;
pub fn backup(conn: &Connection, dest: &Path) -> anyhow::Result<()> {
    if dest.exists() {
        bail!("Backup destination already exists; refusing to overwrite")
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if !parent.is_dir() {
        bail!("Backup output directory must already exist")
    }
    let s = dest
        .to_str()
        .ok_or_else(|| anyhow!("Unicode backup path required"))?;
    // SQLite VACUUM INTO creates a consistent snapshot, including committed WAL content.
    conn.execute("VACUUM INTO ?1", [s])?;
    let check = Connection::open_with_flags(dest, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let ok: String = check.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if ok != "ok" {
        bail!("Backup integrity check failed")
    }
    Ok(())
}
pub fn restore_new(source: &Path, data: &Path) -> anyhow::Result<()> {
    if data.exists() {
        bail!("Restore requires a new, nonexistent data directory")
    }
    let conn = Connection::open_with_flags(source, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let ok: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if ok != "ok" {
        bail!("Backup integrity check failed")
    }
    for table in ["users", "settings", "media", "progress"] {
        let n: i64 = conn.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name=?1",
            [table],
            |r| r.get(0),
        )?;
        if n != 1 {
            bail!("Not a Hambone database backup")
        }
    }
    std::fs::create_dir(data)?;
    let dest = data.join("hambone.sqlite3");
    backup(&conn, &dest)?;
    let mut restored = open_database(data)?;
    let tx = restored.transaction()?;
    // Restoring a backup cannot resurrect old bearer sessions.
    tx.execute("DELETE FROM sessions", [])?;
    tx.commit()?;
    Ok(())
}
pub fn reset_password(conn: &mut Connection, username: &str, password: &str) -> anyhow::Result<()> {
    let username = normalize_username(username).ok_or_else(|| anyhow!("Invalid username"))?;
    if !(12..=1024).contains(&password.len()) {
        bail!("Password must be 12-1024 bytes")
    }
    let hash = hash_password(password)?;
    let tx = conn.transaction()?;
    let uid: i64 = tx
        .query_row("SELECT id FROM users WHERE username=?1", [username], |r| {
            r.get(0)
        })
        .optional()?
        .ok_or_else(|| anyhow!("Account not found"))?;
    tx.execute(
        "UPDATE users SET password_hash=?1 WHERE id=?2",
        params![hash, uid],
    )?;
    tx.execute("DELETE FROM sessions WHERE user_id=?1", [uid])?;
    tx.commit()?;
    Ok(())
}
#[derive(Serialize)]
pub struct Diagnostics {
    media_count: i64,
    library_count: i64,
    account_count: i64,
    active_sessions: i64,
    encoder_active: usize,
    encoder_limit: usize,
    ffmpeg_configured: bool,
    encoder: crate::transcode::Encoder,
    hls_preparing: usize,
    hls_ready: usize,
    hls_failed: usize,
    downloads_active: usize,
    downloads_limit: usize,
}
pub async fn diagnostics(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<Diagnostics>> {
    if !authenticated(&state, &headers).await?.admin {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Administrator required",
        ));
    }
    // Aggregate only; no media paths, usernames, tokens, or job URLs.
    let (encoder_active, encoder_limit, ffmpeg_configured, encoder) =
        state.transcoder.diagnostics();
    let (hls_preparing, hls_ready, hls_failed) = state.hls.diagnostics()?;
    let (downloads_active, downloads_limit) = state.downloads.diagnostics()?;
    Ok(Json(
        db(&state, move |c| {
            Ok(Diagnostics {
                encoder_active,
                encoder_limit,
                ffmpeg_configured,
                encoder,
                hls_preparing,
                hls_ready,
                hls_failed,
                downloads_active,
                downloads_limit,
                media_count: c.query_row(
                    "SELECT count(*) FROM media WHERE present=1",
                    [],
                    |r| r.get(0),
                )?,
                library_count: c.query_row("SELECT count(*) FROM libraries", [], |r| r.get(0))?,
                account_count: c.query_row("SELECT count(*) FROM users", [], |r| r.get(0))?,
                active_sessions: c.query_row(
                    "SELECT count(*) FROM sessions WHERE expires_at>?1",
                    [now()],
                    |r| r.get(0),
                )?,
            })
        })
        .await?,
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backup_restore_and_revoke() {
        let t = tempfile::tempdir().unwrap();
        let mut c = open_database(&t.path().join("db")).unwrap();
        create_user(&mut c, "admin", "admin-password-123", true).unwrap();
        c.execute(
            "INSERT INTO sessions(token_hash,user_id,expires_at) VALUES(?1,1,?2)",
            params![vec![1u8; 32], now() + 100],
        )
        .unwrap();
        let path = t.path().join("snapshot.sqlite3");
        backup(&c, &path).unwrap();
        assert!(backup(&c, &path).is_err());
        let new = t.path().join("restored");
        restore_new(&path, &new).unwrap();
        assert!(restore_new(&path, &new).is_err());
        let mut r = open_database(&new).unwrap();
        assert_eq!(
            r.query_row("SELECT count(*) FROM sessions", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        reset_password(&mut r, "admin", "new-admin-password").unwrap();
        let hash: String = r
            .query_row("SELECT password_hash FROM users", [], |r| r.get(0))
            .unwrap();
        assert!(verify_password("new-admin-password", &hash));
    }
}
