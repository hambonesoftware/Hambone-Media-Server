use super::*;

#[derive(Debug, Clone, Serialize)]
pub struct Library {
    pub id: i64,
    pub name: String,
    pub kind: String,
}
#[derive(Clone)]
struct Root {
    id: i64,
    path: PathBuf,
}
#[derive(Deserialize, Default, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Metadata {
    pub title: Option<String>,
    pub year: Option<i64>,
    pub genre: Option<String>,
    pub summary: Option<String>,
    pub rating: Option<String>,
    pub series: Option<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub original_title: Option<String>,
    pub tagline: Option<String>,
    pub studio: Option<String>,
    pub director: Option<String>,
    pub cast: Option<String>,
    pub runtime_minutes: Option<i64>,
}
impl Metadata {
    fn valid(&self) -> bool {
        [
            &self.title,
            &self.genre,
            &self.summary,
            &self.rating,
            &self.series,
            &self.artist,
            &self.album,
            &self.original_title,
            &self.tagline,
            &self.studio,
            &self.director,
            &self.cast,
        ]
        .iter()
        .all(|v| v.as_ref().is_none_or(|s| s.len() <= 4096))
            && self.year.is_none_or(|y| (1800..=2200).contains(&y))
            && self.season.is_none_or(|s| (0..=10000).contains(&s))
            && self.episode.is_none_or(|s| (0..=100000).contains(&s))
            && self
                .runtime_minutes
                .is_none_or(|s| (1..=10080).contains(&s))
    }
}
pub fn migrate(c: &Connection) -> anyhow::Result<()> {
    c.execute_batch("CREATE TABLE IF NOT EXISTS libraries(id INTEGER PRIMARY KEY,name TEXT NOT NULL,root TEXT NOT NULL UNIQUE,kind TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS library_grants(user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,library_id INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,PRIMARY KEY(user_id,library_id));
        CREATE TABLE IF NOT EXISTS restrictions(user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE);
        CREATE TABLE IF NOT EXISTS rating_limits(user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,max_rating INTEGER NOT NULL CHECK(max_rating BETWEEN 0 AND 4));
        CREATE TABLE IF NOT EXISTS metadata(media_id INTEGER PRIMARY KEY REFERENCES media(id) ON DELETE CASCADE,value TEXT NOT NULL,manual INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE IF NOT EXISTS favorites(user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,media_id INTEGER NOT NULL REFERENCES media(id) ON DELETE CASCADE,PRIMARY KEY(user_id,media_id));
        CREATE TABLE IF NOT EXISTS collections(id INTEGER PRIMARY KEY,user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,name TEXT NOT NULL,UNIQUE(user_id,name));
        CREATE TABLE IF NOT EXISTS collection_items(collection_id INTEGER NOT NULL REFERENCES collections(id) ON DELETE CASCADE,media_id INTEGER NOT NULL REFERENCES media(id) ON DELETE CASCADE,position INTEGER NOT NULL,PRIMARY KEY(collection_id,media_id));
    ")?;
    let mut stmt = c.prepare("PRAGMA table_info(media)")?;
    let cols = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    if !cols.iter().any(|x| x == "library_id") {
        c.execute_batch("ALTER TABLE media ADD COLUMN library_id INTEGER NOT NULL DEFAULT 1;")?;
    }
    if !cols.iter().any(|x| x == "file_path") {
        c.execute_batch(
            "ALTER TABLE media ADD COLUMN file_path TEXT; UPDATE media SET file_path=rel_path;",
        )?;
    }
    if !cols.iter().any(|x| x == "added_at") {
        c.execute_batch("ALTER TABLE media ADD COLUMN added_at INTEGER NOT NULL DEFAULT 0;")?;
    }
    Ok(())
}
pub fn pin_primary(c: &Connection, root: &Path) -> anyhow::Result<()> {
    super::pin_root(c, root)?;
    let r = root
        .to_str()
        .ok_or_else(|| anyhow!("Unicode root required"))?;
    c.execute(
        "INSERT OR IGNORE INTO libraries(id,name,root,kind) VALUES(1,'Main library',?1,'mixed')",
        [r],
    )?;
    let old: String = c.query_row("SELECT root FROM libraries WHERE id=1", [], |r| r.get(0))?;
    if old != r {
        bail!("Primary root differs from catalog")
    }
    Ok(())
}
pub fn add_library(c: &Connection, name: &str, kind: &str, root: &Path) -> anyhow::Result<()> {
    if name.trim().is_empty()
        || name.len() > 100
        || !matches!(
            kind,
            "movies" | "tv" | "music" | "photos" | "home" | "mixed"
        )
    {
        bail!("Invalid library name or type")
    }
    let primary: i64 = c.query_row("SELECT COUNT(*) FROM libraries WHERE id=1", [], |r| {
        r.get(0)
    })?;
    if primary == 0 {
        bail!("Start server once with primary --media-root first")
    }
    let root = root.canonicalize()?;
    if !root.is_dir() {
        bail!("Library root must be a directory")
    }
    let r = root
        .to_str()
        .ok_or_else(|| anyhow!("Unicode path required"))?;
    let mut stmt = c.prepare("SELECT root FROM libraries")?;
    for old in stmt.query_map([], |r| r.get::<_, String>(0))? {
        let old = PathBuf::from(old?);
        if root.starts_with(&old) || old.starts_with(&root) {
            bail!("Library roots must not overlap")
        }
    }
    c.execute(
        "INSERT INTO libraries(name,kind,root) VALUES(?1,?2,?3)",
        params![name, kind, r],
    )?;
    Ok(())
}
// Ratings are conservative policy tiers, not statutory ages. Exact recognized
// US film and television labels only; unknown/missing/ambiguous labels deny.
pub(crate) const ACCESS: &str = "(EXISTS(SELECT 1 FROM users WHERE id=?1 AND admin=1)
 OR NOT EXISTS(SELECT 1 FROM restrictions WHERE user_id=?1)
 OR (EXISTS(SELECT 1 FROM library_grants g WHERE g.user_id=?1 AND g.library_id=m.library_id)
 AND EXISTS(SELECT 1 FROM metadata age WHERE age.media_id=m.id AND
 CASE upper(trim(CASE WHEN json_valid(age.value) THEN json_extract(age.value,'$.rating') ELSE NULL END))
 WHEN 'G' THEN 0 WHEN 'TV-Y' THEN 0 WHEN 'TV-G' THEN 0
 WHEN 'TV-Y7' THEN 1 WHEN 'TV-Y7-FV' THEN 1 WHEN 'PG' THEN 1 WHEN 'TV-PG' THEN 1
 WHEN 'PG-13' THEN 2 WHEN 'TV-14' THEN 2
 WHEN 'R' THEN 3 WHEN 'TV-MA' THEN 3 WHEN 'NC-17' THEN 4 ELSE NULL END
 <= COALESCE((SELECT max_rating FROM rating_limits WHERE user_id=?1),0))))";
pub fn can_access(c: &Connection, uid: i64, id: i64) -> ApiResult<bool> {
    Ok(c.query_row(
        &format!("SELECT 1 FROM media m WHERE m.id=?2 AND m.present=1 AND {ACCESS}"),
        params![uid, id],
        |r| r.get::<_, i64>(0),
    )
    .optional()?
    .is_some())
}
pub async fn authorized_media_path(state: &AppState, uid: i64, id: i64) -> ApiResult<PathBuf> {
    let (root,rel)=db(state,move|c|{
        c.query_row(&format!("SELECT l.root,COALESCE(m.file_path,m.rel_path) FROM media m JOIN libraries l ON l.id=m.library_id WHERE m.id=?2 AND m.present=1 AND {ACCESS}"),params![uid,id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).optional()?.ok_or_else(ApiError::not_found)
    }).await?;
    let root = PathBuf::from(root);
    if !relative_path_is_safe(Path::new(&rel)) {
        return Err(ApiError::not_found());
    }
    let path = tokio::fs::canonicalize(root.join(rel))
        .await
        .map_err(|_| ApiError::not_found())?;
    if !path.starts_with(&root) || !tokio::fs::metadata(&path).await.is_ok_and(|m| m.is_file()) {
        return Err(ApiError::not_found());
    }
    Ok(path)
}
fn sidecar(root: &Path, rel: &str) -> Option<Metadata> {
    let path = root.join(rel);
    let side = path.with_extension("json");
    let meta = std::fs::symlink_metadata(&side).ok()?;
    if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > 65536 {
        return None;
    }
    let side = side.canonicalize().ok()?;
    if !side.starts_with(root) {
        return None;
    }
    let f = std::fs::File::open(side).ok()?;
    use std::io::Read;
    if !f.metadata().ok()?.is_file() || f.metadata().ok()?.len() > 65536 {
        return None;
    }
    let mut bytes = Vec::new();
    f.take(65537).read_to_end(&mut bytes).ok()?;
    if bytes.len() > 65536 {
        return None;
    }
    let m: Metadata = serde_json::from_slice(&bytes).ok()?;
    m.valid().then_some(m)
}
#[derive(Clone, Default, Serialize)]
pub struct ScanStatus {
    pub running: bool,
    /// Media files found so far by the current scan, or by the last one.
    pub found: usize,
    pub last_started: Option<i64>,
    pub last_finished: Option<i64>,
    pub last_count: Option<usize>,
    pub last_error: Option<&'static str>,
}
pub async fn scan_all(state: &AppState) -> ApiResult<usize> {
    let permit = state
        .scan_gate
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError::busy())?;
    let state = state.clone();
    {
        let mut status = state.scan_status.lock().map_err(|_| ApiError::internal())?;
        status.running = true;
        status.found = 0;
        status.last_started = Some(now());
        status.last_error = None;
    }
    // Scan continues consistently if an admin closes the browser mid-request.
    tokio::spawn(async move {
        let _permit = permit;
        let result = scan_inner(&state).await;
        if let Ok(mut status) = state.scan_status.lock() {
            status.running = false;
            status.last_finished = Some(now());
            match &result {
                Ok(count) => {
                    status.last_count = Some(*count);
                    status.last_error = None
                }
                Err(e) => status.last_error = Some(e.message),
            }
        }
        if result.is_ok() {
            crate::tmdb::after_scan(&state);
        }
        result
    })
    .await
    .map_err(|_| ApiError::internal())?
}
pub async fn scan_status(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<ScanStatus>> {
    if !authenticated(&state, &headers).await?.admin {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Administrator required",
        ));
    }
    Ok(Json(
        state
            .scan_status
            .lock()
            .map_err(|_| ApiError::internal())?
            .clone(),
    ))
}
async fn scan_inner(state: &AppState) -> ApiResult<usize> {
    let roots = db(state, |c| {
        let mut q = c.prepare("SELECT id,root FROM libraries ORDER BY id")?;
        let roots = q
            .query_map([], |r| {
                Ok(Root {
                    id: r.get(0)?,
                    path: PathBuf::from(r.get::<_, String>(1)?),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(roots)
    })
    .await?;
    let progress = state.scan_status.clone();
    let (roots, entries) = tokio::task::spawn_blocking(move || {
        let mut entries = Vec::new();
        for root in &roots {
            // Preserve the previous catalog if any configured root is inaccessible.
            let canonical = root.path.canonicalize().map_err(|_| ApiError::internal())?;
            if canonical != root.path || !canonical.is_dir() {
                return Err(ApiError::internal());
            }
            for row in collect_media(&root.path, || {
                if let Ok(mut status) = progress.lock() {
                    status.found += 1;
                }
            })? {
                if entries.len() >= MAX_SCAN_ENTRIES {
                    return Err(ApiError::new(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "Scan limit exceeded",
                    ));
                }
                let meta = sidecar(&root.path, &row.rel)
                    .or_else(|| crate::nfo::read(&root.path, &row.rel).filter(Metadata::valid));
                entries.push((root.id, row, meta));
            }
        }
        Ok((roots, entries))
    })
    .await
    .map_err(|_| ApiError::internal())??;
    let count = entries.len();
    db(state,move|c|{
        let tx=c.transaction()?;
        for root in roots{tx.execute("UPDATE media SET present=0 WHERE library_id=?1",[root.id])?;}
        for (lid,row,meta) in entries{
            let key=if lid==1{row.rel.clone()}else{format!("\u{001f}{lid}:{}",row.rel)};
            let id:i64=tx.query_row("INSERT INTO media(rel_path,title,size,present,library_id,file_path,added_at) VALUES(?1,?2,?3,1,?4,?5,?6) ON CONFLICT(rel_path) DO UPDATE SET title=excluded.title,size=excluded.size,present=1,file_path=excluded.file_path RETURNING id",params![key,row.title,row.size,lid,row.rel,now()],|r|r.get(0))?;
            if let Some(meta)=meta{
                let value=serde_json::to_string(&meta).map_err(|_|ApiError::internal())?;
                tx.execute("INSERT INTO metadata(media_id,value,manual) VALUES(?1,?2,0) ON CONFLICT(media_id) DO UPDATE SET value=excluded.value WHERE manual=0",params![id,value])?;
            }else{tx.execute("DELETE FROM metadata WHERE media_id=?1 AND manual=0",[id])?;}
        }
        tx.commit()?;
        Ok(())
    }).await?;
    Ok(count)
}
#[derive(Deserialize, Default)]
pub struct Browse {
    limit: Option<i64>,
    offset: Option<i64>,
    q: Option<String>,
    library: Option<i64>,
    view: Option<String>,
    kind: Option<String>,
    facet: Option<String>,
    group: Option<String>,
    sort: Option<String>,
}
#[derive(Serialize)]
pub struct Item {
    id: i64,
    title: String,
    size: i64,
    content_type: String,
    library_id: i64,
    metadata: Metadata,
    metadata_source: String,
    tmdb_id: Option<i64>,
    tmdb_kind: Option<String>,
    kind: String,
    favorite: bool,
}
#[derive(Serialize)]
pub struct BrowseResult {
    items: Vec<Item>,
    limit: i64,
    offset: i64,
    total: i64,
}
// Classify before pagination, using the same MIME recognition as playback.
pub fn register_kind(c: &Connection) -> anyhow::Result<()> {
    use rusqlite::functions::FunctionFlags;
    c.create_scalar_function(
        "hambone_kind",
        4,
        FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_INNOCUOUS,
        |ctx| {
            let path: String = ctx.get(0)?;
            let library: String = ctx.get(1)?;
            let metadata: String = ctx.get(2)?;
            let matched: String = ctx.get(3)?;
            let mime = media_mime(Path::new(&path)).unwrap_or("");
            let meta: Metadata = serde_json::from_str(&metadata).unwrap_or_default();
            Ok(if mime.starts_with("audio/") {
                "music"
            } else if mime.starts_with("image/") {
                "photo"
            } else if mime.starts_with("video/") {
                if library == "tv"
                    || matched == "tv"
                    || meta.series.as_ref().is_some_and(|s| !s.is_empty())
                    || Path::new(&path)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .is_some_and(crate::tmdb::is_episode_title)
                {
                    "show"
                } else {
                    "movie"
                }
            } else {
                "other"
            })
        },
    )?;
    Ok(())
}
pub(crate) const KIND: &str = "hambone_kind(COALESCE(m.file_path,m.rel_path),l.kind,COALESCE(md.value,t.value,'{}'),COALESCE(t.kind,''))";
pub async fn browse(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(p): Query<Browse>,
) -> ApiResult<Json<BrowseResult>> {
    let u = authenticated(&state, &headers).await?;
    let limit = p.limit.unwrap_or(50);
    let offset = p.offset.unwrap_or(0);
    let q = p.q.unwrap_or_default();
    let view = p.view.unwrap_or_default();
    let kind = p.kind.unwrap_or_default();
    let facet = p.facet.unwrap_or_default();
    let group = p.group.unwrap_or_default();
    let sort = p.sort.unwrap_or_default();
    if !(1..=200).contains(&limit)
        || offset < 0
        || q.len() > 256
        || !matches!(view.as_str(), "" | "favorites" | "continue" | "recent")
        || !matches!(kind.as_str(), "" | "movie" | "show" | "music" | "photo")
        || !(facet.is_empty() && group.is_empty()
            || grouping::valid_facet(&facet) && grouping::valid_key(&group))
        || !matches!(
            sort.as_str(),
            "" | "title"
                | "title-desc"
                | "newest"
                | "year"
                | "year-old"
                | "random"
                | "episode"
                | "filename"
        )
    {
        return Err(ApiError::bad("Invalid browse options"));
    }
    Ok(Json(db(&state,move|c|{
        let condition=format!("m.present=1 AND {ACCESS} AND (?2 IS NULL OR m.library_id=?2) AND (?3='' OR instr(lower(m.title),lower(?3))>0 OR instr(lower(COALESCE(md.value,t.value,'')),lower(?3))>0) AND (?4!='favorites' OR f.media_id IS NOT NULL) AND (?4!='continue' OR (p.position_ms>0 AND p.completed=0)) AND (?5='' OR {KIND}=?5) AND (?7='' OR EXISTS(SELECT 1 FROM json_each(hambone_groups(?6,COALESCE(m.file_path,m.rel_path),COALESCE(md.value,t.value,'{{}}'),{KIND},l.id,l.name)) g WHERE json_extract(g.value,'$.key')=?7))");
        let from="FROM media m JOIN libraries l ON l.id=m.library_id LEFT JOIN metadata md ON md.media_id=m.id LEFT JOIN tmdb_matches t ON t.media_id=m.id AND t.source_title=m.title AND t.source_size=m.size LEFT JOIN favorites f ON f.media_id=m.id AND f.user_id=?1 LEFT JOIN progress p ON p.media_id=m.id AND p.user_id=?1";
        let total=c.query_row(&format!("SELECT count(*) {from} WHERE {condition}"),params![u.id,p.library,q,view,kind,facet,group],|r|r.get(0))?;
        let order=match sort.as_str() {
            "title-desc"=>"COALESCE(json_extract(CASE WHEN json_valid(COALESCE(md.value,t.value,'')) THEN COALESCE(md.value,t.value) END,'$.title'),m.title) COLLATE NOCASE DESC,m.id",
            "newest"=>"m.added_at DESC,m.id DESC",
            "year"=>"json_extract(CASE WHEN json_valid(COALESCE(md.value,t.value,'')) THEN COALESCE(md.value,t.value) END,'$.year') DESC NULLS LAST,m.title COLLATE NOCASE,m.id",
            "year-old"=>"json_extract(CASE WHEN json_valid(COALESCE(md.value,t.value,'')) THEN COALESCE(md.value,t.value) END,'$.year') ASC NULLS LAST,m.title COLLATE NOCASE,m.id",
            "random"=>"random()",
            "episode"=>"hambone_episode_index(COALESCE(m.file_path,m.rel_path),COALESCE(md.value,t.value,'{}')),m.title COLLATE NOCASE,m.id",
            "filename"=>"COALESCE(m.file_path,m.rel_path) COLLATE NOCASE,m.id",
            "" if view=="recent"=>"m.added_at DESC,m.id DESC",
            _=>"COALESCE(json_extract(CASE WHEN json_valid(COALESCE(md.value,t.value,'')) THEN COALESCE(md.value,t.value) END,'$.title'),m.title) COLLATE NOCASE,m.id"
        };
        let mut s=c.prepare(&format!("SELECT m.id,m.title,m.size,COALESCE(m.file_path,m.rel_path),m.library_id,COALESCE(md.value,t.value,'{{}}'),f.media_id IS NOT NULL,CASE WHEN md.manual=1 THEN 'manual' WHEN md.media_id IS NOT NULL THEN 'local' WHEN t.media_id IS NOT NULL THEN 'tmdb' ELSE 'filename' END,t.tmdb_id,t.kind,{KIND} {from} WHERE {condition} ORDER BY {order} LIMIT ?8 OFFSET ?9"))?;
        let items=s.query_map(params![u.id,p.library,q,view,kind,facet,group,limit,offset],|r|{
            let path:String=r.get(3)?;let meta:Metadata=serde_json::from_str(&r.get::<_,String>(5)?).unwrap_or_default();
            let title=meta.title.clone().unwrap_or(r.get(1)?);
            Ok(Item{id:r.get(0)?,title,size:r.get(2)?,content_type:media_mime(Path::new(&path)).unwrap_or("application/octet-stream").into(),library_id:r.get(4)?,metadata:meta,favorite:r.get(6)?,metadata_source:r.get(7)?,tmdb_id:r.get(8)?,tmdb_kind:r.get(9)?,kind:r.get(10)?})
        })?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(BrowseResult{items,limit,offset,total})
    }).await?))
}
pub async fn libraries(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<Library>>> {
    let u = authenticated(&state, &headers).await?;
    Ok(Json(db(&state,move|c|{
        let mut s=c.prepare("SELECT l.id,l.name,l.kind FROM libraries l WHERE ?2 OR NOT EXISTS(SELECT 1 FROM restrictions WHERE user_id=?1) OR EXISTS(SELECT 1 FROM library_grants WHERE user_id=?1 AND library_id=l.id) ORDER BY l.id")?;
        let v=s.query_map(params![u.id,u.admin],|r|Ok(Library{id:r.get(0)?,name:r.get(1)?,kind:r.get(2)?}))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    }).await?))
}
pub async fn set_metadata(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
    Json(m): Json<Metadata>,
) -> ApiResult<StatusCode> {
    if !authenticated(&state, &headers).await?.admin {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Administrator required",
        ));
    }
    if !m.valid() {
        return Err(ApiError::bad("Invalid metadata"));
    }
    db(&state,move|c|{
        if c.query_row("SELECT 1 FROM media WHERE id=?1 AND present=1",[id],|r|r.get::<_,i64>(0)).optional()?.is_none(){return Err(ApiError::not_found())}
        let value=serde_json::to_string(&m).map_err(|_|ApiError::internal())?;
        c.execute("INSERT INTO metadata(media_id,value,manual) VALUES(?1,?2,1) ON CONFLICT(media_id) DO UPDATE SET value=excluded.value,manual=1",params![id,value])?;
        Ok(())
    }).await?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize)]
pub struct Favorite {
    favorite: bool,
}
pub async fn favorite(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
    Json(f): Json<Favorite>,
) -> ApiResult<StatusCode> {
    let u = authenticated(&state, &headers).await?;
    db(&state, move |c| {
        if !can_access(c, u.id, id)? {
            return Err(ApiError::not_found());
        }
        if f.favorite {
            c.execute(
                "INSERT OR IGNORE INTO favorites VALUES(?1,?2)",
                params![u.id, id],
            )?;
        } else {
            c.execute(
                "DELETE FROM favorites WHERE user_id=?1 AND media_id=?2",
                params![u.id, id],
            )?;
        }
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
pub async fn item(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
) -> ApiResult<Json<Item>> {
    let u = authenticated(&state, &headers).await?;
    Ok(Json(db(&state,move|c|{
        c.query_row(&format!("SELECT m.id,m.title,m.size,COALESCE(m.file_path,m.rel_path),m.library_id,COALESCE(md.value,t.value,'{{}}'),f.media_id IS NOT NULL,CASE WHEN md.manual=1 THEN 'manual' WHEN md.media_id IS NOT NULL THEN 'local' WHEN t.media_id IS NOT NULL THEN 'tmdb' ELSE 'filename' END,t.tmdb_id,t.kind,{KIND} FROM media m JOIN libraries l ON l.id=m.library_id LEFT JOIN metadata md ON md.media_id=m.id LEFT JOIN tmdb_matches t ON t.media_id=m.id AND t.source_title=m.title AND t.source_size=m.size LEFT JOIN favorites f ON f.media_id=m.id AND f.user_id=?1 WHERE m.id=?2 AND m.present=1 AND {ACCESS}"),params![u.id,id],|r|{
            let path:String=r.get(3)?;let meta:Metadata=serde_json::from_str(&r.get::<_,String>(5)?).unwrap_or_default();let title=meta.title.clone().unwrap_or(r.get(1)?);
            Ok(Item{id:r.get(0)?,title,size:r.get(2)?,content_type:media_mime(Path::new(&path)).unwrap_or("application/octet-stream").into(),library_id:r.get(4)?,metadata:meta,favorite:r.get(6)?,metadata_source:r.get(7)?,tmdb_id:r.get(8)?,tmdb_kind:r.get(9)?,kind:r.get(10)?})
        }).optional()?.ok_or_else(ApiError::not_found)
    }).await?))
}
