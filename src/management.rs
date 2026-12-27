use super::*;
async fn admin(state: &AppState, headers: &HeaderMap) -> ApiResult<User> {
    let u = authenticated(state, headers).await?;
    if !u.admin {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "Administrator required",
        ));
    }
    Ok(u)
}
#[derive(Serialize)]
pub struct Account {
    id: i64,
    username: String,
    admin: bool,
    restricted: bool,
    libraries: Vec<i64>,
}
pub async fn accounts(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<Account>>> {
    admin(&state, &headers).await?;
    Ok(Json(db(&state,|c|{
        let mut q=c.prepare("SELECT id,username,admin,EXISTS(SELECT 1 FROM restrictions WHERE user_id=users.id) FROM users ORDER BY username")?;
        let mut accounts=q.query_map([],|r| Ok(Account{id:r.get(0)?,username:r.get(1)?,admin:r.get(2)?,restricted:r.get(3)?,libraries:Vec::new()}))?.collect::<rusqlite::Result<Vec<_>>>()?;
        for u in &mut accounts{
            let mut s=c.prepare("SELECT library_id FROM library_grants WHERE user_id=?1 ORDER BY library_id")?;
            u.libraries=s.query_map([u.id],|r|r.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        }
        Ok(accounts)
    }).await?))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountInput {
    username: String,
    password: String,
    admin: bool,
}
pub async fn add_account(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<AccountInput>,
) -> ApiResult<StatusCode> {
    admin(&state, &headers).await?;
    let username =
        normalize_username(&input.username).ok_or_else(|| ApiError::bad("Invalid username"))?;
    let password = Zeroizing::new(input.password);
    if !(12..=1024).contains(&password.len()) {
        return Err(ApiError::bad("Password must be 12-1024 bytes"));
    }
    let permit = state
        .hash_gate
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError::busy())?;
    let h = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        hash_password(&password)
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    db(&state, move |c| {
        let n = c.execute(
            "INSERT OR IGNORE INTO users(username,password_hash,admin) VALUES(?1,?2,?3)",
            params![username, h, input.admin],
        )?;
        if n == 0 {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "Username already exists",
            ));
        }
        Ok(())
    })
    .await?;
    Ok(StatusCode::CREATED)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Access {
    restricted: bool,
    libraries: Vec<i64>,
}
pub async fn set_access(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
    Json(a): Json<Access>,
) -> ApiResult<StatusCode> {
    admin(&state, &headers).await?;
    if a.libraries.len() > 250 {
        return Err(ApiError::bad("Too many libraries"));
    }
    db(&state, move |c| {
        let tx = c.transaction()?;
        let is_admin: bool = tx
            .query_row("SELECT admin FROM users WHERE id=?1", [id], |r| r.get(0))
            .optional()?
            .ok_or_else(ApiError::not_found)?;
        if is_admin {
            return Err(ApiError::bad("Administrator access cannot be restricted"));
        }
        tx.execute("DELETE FROM library_grants WHERE user_id=?1", [id])?;
        tx.execute("DELETE FROM restrictions WHERE user_id=?1", [id])?;
        if a.restricted {
            tx.execute("INSERT INTO restrictions VALUES(?1)", [id])?;
            for lid in a.libraries {
                if tx
                    .query_row("SELECT 1 FROM libraries WHERE id=?1", [lid], |r| {
                        r.get::<_, i64>(0)
                    })
                    .optional()?
                    .is_none()
                {
                    return Err(ApiError::bad("Unknown library"));
                }
                tx.execute(
                    "INSERT OR IGNORE INTO library_grants VALUES(?1,?2)",
                    params![id, lid],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasswordChange {
    current_password: String,
    new_password: String,
}
pub async fn change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<PasswordChange>,
) -> ApiResult<StatusCode> {
    let uid = authenticated(&state, &headers).await?.id;
    let old = Zeroizing::new(input.current_password);
    let new = Zeroizing::new(input.new_password);
    if old.len() > 1024 || !(12..=1024).contains(&new.len()) {
        return Err(ApiError::bad("Password must be 12-1024 bytes"));
    }
    let encoded = db(&state, move |c| {
        Ok(
            c.query_row("SELECT password_hash FROM users WHERE id=?1", [uid], |r| {
                r.get::<_, String>(0)
            })?,
        )
    })
    .await?;
    let previous = encoded.clone();
    let permit = state
        .hash_gate
        .clone()
        .try_acquire_owned()
        .map_err(|_| ApiError::busy())?;
    let updated = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        if !verify_password(&old, &encoded) {
            return Err(ApiError::unauthorized());
        }
        hash_password(&new).map_err(|_| ApiError::internal())
    })
    .await
    .map_err(|_| ApiError::internal())??;
    db(&state, move |c| {
        let tx = c.transaction()?;
        if tx.execute(
            "UPDATE users SET password_hash=?1 WHERE id=?2 AND password_hash=?3",
            params![updated, uid, previous],
        )? != 1
        {
            return Err(ApiError::unauthorized());
        }
        tx.execute("DELETE FROM sessions WHERE user_id=?1", [uid])?;
        tx.commit()?;
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
pub async fn revoke_sessions(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    admin(&state, &headers).await?;
    db(&state, move |c| {
        c.execute("DELETE FROM sessions WHERE user_id=?1", [id])?;
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Serialize)]
pub struct Collection {
    id: i64,
    name: String,
    media_ids: Vec<i64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollectionInput {
    name: String,
    media_ids: Vec<i64>,
}
pub async fn collections(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<Collection>>> {
    let uid = authenticated(&state, &headers).await?.id;
    Ok(Json(db(&state,move|c|{
        let mut s=c.prepare("SELECT id,name FROM collections WHERE user_id=?1 ORDER BY name")?;
        let mut rows=s.query_map([uid],|r|Ok(Collection{id:r.get(0)?,name:r.get(1)?,media_ids:Vec::new()}))?.collect::<rusqlite::Result<Vec<_>>>()?;
        for row in &mut rows{
            let mut s=c.prepare("SELECT media_id FROM collection_items WHERE collection_id=?1 ORDER BY position")?;
            for id in s.query_map([row.id],|r|r.get::<_,i64>(0))?{let id=id?;if catalog::can_access(c,uid,id)?{row.media_ids.push(id)}}
        }
        Ok(rows)
    }).await?))
}
pub async fn save_collection(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<CollectionInput>,
) -> ApiResult<StatusCode> {
    let uid = authenticated(&state, &headers).await?.id;
    if input.name.trim().is_empty() || input.name.len() > 100 || input.media_ids.len() > 500 {
        return Err(ApiError::bad("Invalid collection"));
    }
    db(&state,move|c|{
        let tx=c.transaction()?;
        for id in &input.media_ids{if !catalog::can_access(&tx,uid,*id)?{return Err(ApiError::not_found())}}
        let count:i64=tx.query_row("SELECT count(*) FROM collections WHERE user_id=?1",[uid],|r|r.get(0))?;
        if count>=100&&tx.query_row("SELECT 1 FROM collections WHERE user_id=?1 AND name=?2",params![uid,input.name],|r|r.get::<_,i64>(0)).optional()?.is_none(){return Err(ApiError::bad("Collection limit reached"))}
        let id:i64=tx.query_row("INSERT INTO collections(user_id,name) VALUES(?1,?2) ON CONFLICT(user_id,name) DO UPDATE SET name=excluded.name RETURNING id",params![uid,input.name],|r|r.get(0))?;
        tx.execute("DELETE FROM collection_items WHERE collection_id=?1",[id])?;
        for (position,media) in input.media_ids.iter().enumerate(){tx.execute("INSERT OR IGNORE INTO collection_items VALUES(?1,?2,?3)",params![id,media,position as i64])?;}
        tx.commit()?;Ok(())
    }).await?;
    Ok(StatusCode::NO_CONTENT)
}
pub async fn delete_collection(
    State(state): State<AppState>,
    AxPath(id): AxPath<i64>,
    headers: HeaderMap,
) -> ApiResult<StatusCode> {
    let uid = authenticated(&state, &headers).await?.id;
    db(&state, move |c| {
        if c.execute(
            "DELETE FROM collections WHERE id=?1 AND user_id=?2",
            params![id, uid],
        )? == 0
        {
            return Err(ApiError::not_found());
        }
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
