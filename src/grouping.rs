//! Library facets calculated over the currently authorized catalogue, never a global index.
use super::*;

#[derive(Serialize, Clone)]
struct FacetGroup {
    key: String,
    title: String,
    subtitle: Option<String>,
}
fn normalized(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
fn display(s: Option<&str>) -> Option<String> {
    let s = s?.trim();
    (!s.is_empty() && s.len() <= 4096).then(|| s.to_owned())
}
fn make(facet: &str, identity: &[String], title: String, subtitle: Option<String>) -> FacetGroup {
    // Delimited JSON prevents ambiguous concatenations; no path or identity is reversible.
    let input = serde_json::to_vec(&(facet, identity)).unwrap_or_default();
    FacetGroup {
        key: format!("{:x}", Sha256::digest(input)),
        title,
        subtitle,
    }
}
fn groups(
    facet: &str,
    path: &Path,
    metadata: &catalog::Metadata,
    kind: &str,
    library_id: i64,
    library_name: &str,
) -> Vec<FacetGroup> {
    match facet {
        "series" if kind == "show" => {
            let parsed = path
                .file_stem()
                .and_then(|v| v.to_str())
                .and_then(tmdb::episode_group);
            let title = display(metadata.series.as_deref())
                .or_else(|| parsed.as_ref().map(|v| v.0.clone()));
            if let Some(title) = title {
                // A year in strict series filenames separates remakes. Never guess a
                // year from the episode's air date (seasons can span multiple years).
                let year = parsed.as_ref().and_then(|v| v.1).map(|y| y.to_string());
                vec![make(
                    facet,
                    &[normalized(&title), year.clone().unwrap_or_default()],
                    title,
                    year,
                )]
            } else {
                vec![make(
                    facet,
                    &["unsorted".into(), library_id.to_string()],
                    "Unsorted episodes".into(),
                    Some(library_name.to_owned()),
                )]
            }
        }
        "artist" if kind == "music" => {
            let artist =
                display(metadata.artist.as_deref()).unwrap_or_else(|| "Unknown artist".into());
            vec![make(facet, &[normalized(&artist)], artist, None)]
        }
        "album" if kind == "music" => {
            let artist =
                display(metadata.artist.as_deref()).unwrap_or_else(|| "Unknown artist".into());
            let album =
                display(metadata.album.as_deref()).unwrap_or_else(|| "Unsorted tracks".into());
            vec![make(
                facet,
                &[normalized(&artist), normalized(&album)],
                album,
                Some(artist),
            )]
        }
        "photo_album" if kind == "photo" => {
            let parent = path.parent().unwrap_or_else(|| Path::new(""));
            let title = parent
                .file_name()
                .and_then(|v| v.to_str())
                .and_then(|v| display(Some(v)))
                .unwrap_or_else(|| "Photos".into());
            // Only the leaf folder label is visible. The relative folder identity
            // participates in the hash so identical leaves aren't accidentally merged.
            vec![make(
                facet,
                &[
                    library_id.to_string(),
                    parent.to_string_lossy().into_owned(),
                ],
                title,
                Some(library_name.to_owned()),
            )]
        }
        "duplicates" if matches!(kind, "movie" | "show" | "music") => {
            let stem = path.file_stem().and_then(|v| v.to_str());
            let Some(title) = display(metadata.title.as_deref()).or_else(|| display(stem)) else {
                return vec![];
            };
            let mut identity = vec![
                kind.to_owned(),
                normalized(&title),
                metadata.year.map(|y| y.to_string()).unwrap_or_default(),
            ];
            if kind == "show" {
                let parsed = stem.and_then(tmdb::episode_group);
                let series = display(metadata.series.as_deref())
                    .or_else(|| parsed.as_ref().map(|p| p.0.clone()));
                let season = metadata.season.or_else(|| parsed.as_ref().map(|p| p.2));
                let episode = metadata.episode.or_else(|| parsed.as_ref().map(|p| p.3));
                let (Some(series), Some(season), Some(episode)) = (series, season, episode) else {
                    return vec![];
                };
                identity.extend([normalized(&series), season.to_string(), episode.to_string()]);
            }
            if kind == "music" {
                identity.extend([
                    normalized(metadata.artist.as_deref().unwrap_or("")),
                    normalized(metadata.album.as_deref().unwrap_or("")),
                ]);
            }
            // This is a candidate group, not a content hash or automatic deduplication.
            vec![make(
                facet,
                &identity,
                title,
                Some("Review possible versions".into()),
            )]
        }
        "genre" => {
            let mut seen = std::collections::HashSet::new();
            metadata
                .genre
                .as_deref()
                .unwrap_or("")
                .split([',', ';', '|'])
                .filter_map(|v| display(Some(v)))
                .filter(|v| seen.insert(normalized(v)))
                .take(20)
                .map(|title| make(facet, &[normalized(&title)], title, None))
                .collect()
        }
        _ => Vec::new(),
    }
}
pub(crate) fn valid_facet(facet: &str) -> bool {
    matches!(
        facet,
        "series" | "artist" | "album" | "photo_album" | "genre" | "duplicates"
    )
}
pub(crate) fn valid_key(key: &str) -> bool {
    key.len() == 64
        && key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub(crate) fn register(c: &Connection) -> anyhow::Result<()> {
    use rusqlite::functions::FunctionFlags;
    let flags = FunctionFlags::SQLITE_DETERMINISTIC | FunctionFlags::SQLITE_INNOCUOUS;
    c.create_scalar_function("hambone_groups", 6, flags, |ctx| {
        let facet: String = ctx.get(0)?;
        let path: String = ctx.get(1)?;
        let raw: String = ctx.get(2)?;
        let kind: String = ctx.get(3)?;
        let library_id: i64 = ctx.get(4)?;
        let name: String = ctx.get(5)?;
        let metadata = serde_json::from_str(&raw).unwrap_or_default();
        Ok(serde_json::to_string(&groups(
            &facet,
            Path::new(&path),
            &metadata,
            &kind,
            library_id,
            &name,
        ))
        .unwrap_or_else(|_| "[]".into()))
    })?;
    c.create_scalar_function("hambone_episode_index", 2, flags, |ctx| {
        let path: String = ctx.get(0)?;
        let raw: String = ctx.get(1)?;
        let metadata: catalog::Metadata = serde_json::from_str(&raw).unwrap_or_default();
        let parsed = Path::new(&path)
            .file_stem()
            .and_then(|v| v.to_str())
            .and_then(tmdb::episode_group);
        let season = metadata.season.or_else(|| parsed.as_ref().map(|p| p.2));
        let episode = metadata.episode.or_else(|| parsed.as_ref().map(|p| p.3));
        Ok(match (season, episode) {
            (Some(s), Some(e)) if (0..=10000).contains(&s) && (0..=100000).contains(&e) => {
                s * 100001 + e
            }
            _ => i64::MAX,
        })
    })?;
    Ok(())
}
#[derive(Deserialize)]
pub struct GroupQuery {
    facet: String,
    limit: Option<i64>,
    offset: Option<i64>,
    q: Option<String>,
    library: Option<i64>,
}
#[derive(Serialize)]
pub struct GroupItem {
    key: String,
    title: String,
    subtitle: Option<String>,
    count: i64,
    artwork_id: i64,
}
#[derive(Serialize)]
pub struct GroupPage {
    items: Vec<GroupItem>,
    limit: i64,
    offset: i64,
    total: i64,
}

pub(crate) async fn browse(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(p): Query<GroupQuery>,
) -> ApiResult<Json<GroupPage>> {
    let u = authenticated(&state, &headers).await?;
    let limit = p.limit.unwrap_or(24);
    let offset = p.offset.unwrap_or(0);
    let q = p.q.unwrap_or_default();
    if !valid_facet(&p.facet) || !(1..=100).contains(&limit) || offset < 0 || q.len() > 256 {
        return Err(ApiError::bad("Invalid group options"));
    }
    Ok(Json(db(&state,move|c|{
        let access=catalog::ACCESS;let kind=catalog::KIND;
        let cte=format!("WITH allowed AS (SELECT m.id, json_extract(g.value,'$.key') key, json_extract(g.value,'$.title') title, json_extract(g.value,'$.subtitle') subtitle FROM media m JOIN libraries l ON l.id=m.library_id LEFT JOIN metadata md ON md.media_id=m.id LEFT JOIN tmdb_matches t ON t.media_id=m.id AND t.source_title=m.title AND t.source_size=m.size JOIN json_each(hambone_groups(?2,COALESCE(m.file_path,m.rel_path),COALESCE(md.value,t.value,'{{}}'),{kind},l.id,l.name)) g WHERE m.present=1 AND {access} AND (?3 IS NULL OR m.library_id=?3) AND (?4='' OR instr(lower(json_extract(g.value,'$.title')),lower(?4))>0 OR instr(lower(COALESCE(json_extract(g.value,'$.subtitle'),'')),lower(?4))>0))");
        let having=if p.facet=="duplicates" {" HAVING count(*)>1"}else{""};
        let total=c.query_row(&format!("{cte} SELECT count(*) FROM (SELECT key FROM allowed GROUP BY key{having})"),params![u.id,p.facet,p.library,q],|r|r.get(0))?;
        let mut stmt=c.prepare(&format!("{cte} SELECT key,min(title),min(subtitle),count(*),min(id) FROM allowed GROUP BY key{having} ORDER BY min(title) COLLATE NOCASE,key LIMIT ?5 OFFSET ?6"))?;
        let items=stmt.query_map(params![u.id,p.facet,p.library,q,limit,offset],|r|Ok(GroupItem{key:r.get(0)?,title:r.get(1)?,subtitle:r.get(2)?,count:r.get(3)?,artwork_id:r.get(4)?}))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(GroupPage{items,limit,offset,total})
    }).await?))
}
