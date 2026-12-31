//! The three rows each account chooses for its home screen.
use super::*;

const ROWS: usize = 3;
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Row {
    /// all, movies, shows, music, photos, favorites, continue, library or genre
    show: String,
    sort: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    library: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    genre: Option<String>,
}
impl Row {
    fn new(show: &str, sort: &str) -> Self {
        Self {
            show: show.into(),
            sort: sort.into(),
            library: None,
            genre: None,
        }
    }
    fn valid(&self) -> bool {
        let target = match self.show.as_str() {
            "library" => self.library.is_some() && self.genre.is_none(),
            "genre" => {
                self.library.is_none() && self.genre.as_deref().is_some_and(grouping::valid_key)
            }
            "all" | "movies" | "shows" | "music" | "photos" | "favorites" | "continue" => {
                self.library.is_none() && self.genre.is_none()
            }
            _ => false,
        };
        target
            && matches!(
                self.sort.as_str(),
                "newest" | "title" | "title-desc" | "year" | "year-old" | "random"
            )
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Home {
    rows: Vec<Row>,
    /// False while the account still has the standard rows.
    #[serde(default)]
    custom: bool,
}
fn standard() -> Home {
    Home {
        rows: vec![
            Row::new("continue", "title"),
            Row::new("all", "newest"),
            Row::new("all", "title"),
        ],
        custom: false,
    }
}
pub fn migrate(c: &Connection) -> anyhow::Result<()> {
    c.execute_batch("CREATE TABLE IF NOT EXISTS home_rows(user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,value TEXT NOT NULL);")?;
    Ok(())
}
pub async fn get(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Home>> {
    let u = authenticated(&state, &headers).await?;
    let saved = db(&state, move |c| {
        Ok(c.query_row(
            "SELECT value FROM home_rows WHERE user_id=?1",
            [u.id],
            |r| r.get::<_, String>(0),
        )
        .optional()?)
    })
    .await?;
    let rows = saved
        .and_then(|v| serde_json::from_str::<Vec<Row>>(&v).ok())
        .filter(|rows| rows.len() == ROWS && rows.iter().all(Row::valid));
    Ok(Json(match rows {
        Some(rows) => Home { rows, custom: true },
        None => standard(),
    }))
}
pub async fn put(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<Home>,
) -> ApiResult<Json<Home>> {
    let u = authenticated(&state, &headers).await?;
    if input.rows.len() != ROWS || !input.rows.iter().all(Row::valid) {
        return Err(ApiError::bad("Choose what to show in all three rows"));
    }
    let value = serde_json::to_string(&input.rows).map_err(|_| ApiError::internal())?;
    db(&state, move |c| {
        c.execute("INSERT INTO home_rows(user_id,value) VALUES(?1,?2) ON CONFLICT(user_id) DO UPDATE SET value=excluded.value",params![u.id,value])?;
        Ok(())
    })
    .await?;
    Ok(Json(Home {
        rows: input.rows,
        custom: true,
    }))
}
pub async fn reset(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Home>> {
    let u = authenticated(&state, &headers).await?;
    db(&state, move |c| {
        c.execute("DELETE FROM home_rows WHERE user_id=?1", [u.id])?;
        Ok(())
    })
    .await?;
    Ok(Json(standard()))
}
