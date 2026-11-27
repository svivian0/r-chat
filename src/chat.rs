use crate::{
    AppState,
    auth::{self, User},
    domain,
    error::{AppError, Result},
};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{
        Sse,
        sse::{Event, KeepAlive},
    },
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{Row, sqlite::SqliteRow};
use std::{convert::Infallible, time::Duration};

type Api = Result<Json<Value>>;
fn ok() -> Json<Value> {
    Json(json!({"ok":true}))
}
fn rows_json(rows: Vec<SqliteRow>, fields: &[&str]) -> Value {
    Value::Array(
        rows.iter()
            .map(|r| {
                let mut map = serde_json::Map::new();
                for field in fields {
                    let value = if let Ok(v) = r.try_get::<Option<i64>, _>(*field) {
                        v.map(|v| if *field == "has_avatar" { json!(v != 0) } else { json!(v) }).unwrap_or(Value::Null)
                    } else if let Ok(v) = r.try_get::<Option<String>, _>(*field) {
                        v.map(|v| json!(v)).unwrap_or(Value::Null)
                    } else {
                        Value::Null
                    };
                    map.insert(field.to_string(), value);
                }
                Value::Object(map)
            })
            .collect(),
    )
}
async fn role(s: &AppState, shop: i64, user: i64) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT role FROM memberships WHERE shop_id=? AND user_id=?")
            .bind(shop)
            .bind(user)
            .fetch_optional(&s.db)
            .await?,
    )
}
async fn require_member(s: &AppState, shop: i64, user: i64) -> Result<()> {
    if role(s, shop, user).await?.is_none() {
        return Err(AppError::forbidden());
    }
    Ok(())
}
async fn require_admin(s: &AppState, shop: i64, user: &User) -> Result<()> {
    if !domain::can_moderate(user.is_master, role(s, shop, user.id).await?.as_deref()) {
        return Err(AppError::forbidden());
    }
    Ok(())
}
async fn thread_shop(s: &AppState, id: i64) -> Result<i64> {
    sqlx::query_scalar("SELECT shop_id FROM threads WHERE id=?")
        .bind(id)
        .fetch_optional(&s.db)
        .await?
        .ok_or_else(AppError::missing)
}
pub async fn shops(State(s): State<AppState>, h: HeaderMap) -> Api {
    let u = auth::current(&s, &h).await?;
    let rows=sqlx::query("SELECT s.*, (SELECT count(*) FROM memberships WHERE shop_id=s.id) AS member_count,(SELECT count(*) FROM threads WHERE shop_id=s.id) AS thread_count,m.role FROM shops s LEFT JOIN memberships m ON m.shop_id=s.id AND m.user_id=? ORDER BY s.id DESC LIMIT 200").bind(u.id).fetch_all(&s.db).await?;
    Ok(Json(rows_json(
        rows,
        &[
            "id",
            "name",
            "theme",
            "description",
            "created_at",
            "member_count",
            "thread_count",
            "role",
        ],
    )))
}
#[derive(Deserialize)]
pub struct ShopInput {
    name: String,
    theme: String,
    description: String,
}
pub async fn create_shop(
    State(s): State<AppState>,
    h: HeaderMap,
    Json(input): Json<ShopInput>,
) -> Api {
    let u = auth::current(&s, &h).await?;
    let name = domain::text(&input.name, "Nome", 3, 60)?;
    let theme = domain::text(&input.theme, "Tema", 2, 40)?;
    let desc = domain::text(&input.description, "Descrição", 1, 300)?;
    let mut tx = s.db.begin().await?;
    let id = sqlx::query("INSERT INTO shops(name,theme,description) VALUES(?,?,?)")
        .bind(name)
        .bind(theme)
        .bind(desc)
        .execute(&mut *tx)
        .await?
        .last_insert_rowid();
    sqlx::query("INSERT INTO memberships(shop_id,user_id,role) VALUES(?,?,'admin')")
        .bind(id)
        .bind(u.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    s.shop_changed(id);
    Ok(Json(json!({"id":id})))
}
pub async fn join_shop(State(s): State<AppState>, h: HeaderMap, Path(id): Path<i64>) -> Api {
    let u = auth::current(&s, &h).await?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM shops WHERE id=?)")
        .bind(id)
        .fetch_one(&s.db)
        .await?;
    if !exists {
        return Err(AppError::missing());
    }
    sqlx::query("INSERT OR IGNORE INTO memberships(shop_id,user_id) VALUES(?,?)")
        .bind(id)
        .bind(u.id)
        .execute(&s.db)
        .await?;
    s.shop_changed(id);
    Ok(ok())
}
pub async fn delete_shop(State(s): State<AppState>, h: HeaderMap, Path(id): Path<i64>) -> Api {
    let u = auth::current(&s, &h).await?;
    require_admin(&s, id, &u).await?;
    let result = sqlx::query("DELETE FROM shops WHERE id=?")
        .bind(id)
        .execute(&s.db)
        .await?;
    if result.rows_affected() == 0 {
        return Err(AppError::missing());
    }
    s.shop_changed(id);
    Ok(ok())
}
pub async fn members(State(s): State<AppState>, h: HeaderMap, Path(id): Path<i64>) -> Api {
    let u = auth::current(&s, &h).await?;
    require_member(&s, id, u.id).await?;
    let rows=sqlx::query("SELECT u.id,u.handle,u.name,u.avatar_data IS NOT NULL AS has_avatar,m.role FROM users u JOIN memberships m ON m.user_id=u.id WHERE m.shop_id=? ORDER BY m.role,u.handle LIMIT 500").bind(id).fetch_all(&s.db).await?;
    Ok(Json(rows_json(rows, &["id", "handle", "name", "has_avatar", "role"])))
}
#[derive(Deserialize)]
pub struct RoleInput {
    role: String,
}
pub async fn member_role(
    State(s): State<AppState>,
    h: HeaderMap,
    Path((id, target)): Path<(i64, i64)>,
    Json(input): Json<RoleInput>,
) -> Api {
    let u = auth::current(&s, &h).await?;
    if !["member", "admin"].contains(&input.role.as_str()) {
        return Err(AppError::bad("Papel inválido."));
    }
    // All permission reads and updates share a transaction, including the last-admin invariant.
    let mut tx = s.db.begin().await?;
    let own: Option<String> =
        sqlx::query_scalar("SELECT role FROM memberships WHERE shop_id=? AND user_id=?")
            .bind(id)
            .bind(u.id)
            .fetch_optional(&mut *tx)
            .await?;
    if !domain::can_moderate(u.is_master, own.as_deref()) {
        return Err(AppError::forbidden());
    }
    let old: Option<String> =
        sqlx::query_scalar("SELECT role FROM memberships WHERE shop_id=? AND user_id=?")
            .bind(id)
            .bind(target)
            .fetch_optional(&mut *tx)
            .await?;
    if old.is_none() {
        return Err(AppError::missing());
    }
    if old.as_deref() == Some("admin") && input.role == "member" {
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM memberships WHERE shop_id=? AND role='admin'")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
        if count <= 1 {
            return Err(AppError::bad(
                "Mantenha pelo menos um administrador no Coffee Shop.",
            ));
        }
    }
    sqlx::query("UPDATE memberships SET role=? WHERE shop_id=? AND user_id=?")
        .bind(input.role)
        .bind(id)
        .bind(target)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    s.shop_changed(id);
    Ok(ok())
}
#[derive(Deserialize, Default)]
pub struct Page {
    before: Option<i64>,
}
pub async fn threads(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(id): Path<i64>,
    Query(page): Query<Page>,
) -> Api {
    auth::current(&s, &h).await?;
    let rows=sqlx::query("SELECT t.*,u.handle,u.name,u.avatar_data IS NOT NULL AS has_avatar,(SELECT count(*) FROM messages WHERE thread_id=t.id) AS message_count,(SELECT body FROM messages WHERE thread_id=t.id ORDER BY id DESC LIMIT 1) AS preview FROM threads t JOIN users u ON u.id=t.author_id WHERE t.shop_id=? AND t.id<? ORDER BY t.id DESC LIMIT 50").bind(id).bind(page.before.unwrap_or(i64::MAX)).fetch_all(&s.db).await?;
    Ok(Json(rows_json(
        rows,
        &[
            "id",
            "shop_id",
            "title",
            "author_id",
            "handle",
            "name",
            "has_avatar",
            "created_at",
            "message_count",
            "preview",
        ],
    )))
}
#[derive(Deserialize)]
pub struct ThreadInput {
    title: String,
    body: String,
}
pub async fn create_thread(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(id): Path<i64>,
    Json(input): Json<ThreadInput>,
) -> Api {
    let u = auth::current(&s, &h).await?;
    require_member(&s, id, u.id).await?;
    let title = domain::text(&input.title, "Título", 3, 120)?;
    let body = domain::text(&input.body, "Mensagem", 1, 4000)?;
    let mut tx = s.db.begin().await?;
    let thread = sqlx::query("INSERT INTO threads(shop_id,author_id,title) VALUES(?,?,?)")
        .bind(id)
        .bind(u.id)
        .bind(title)
        .execute(&mut *tx)
        .await?
        .last_insert_rowid();
    sqlx::query("INSERT INTO messages(thread_id,author_id,body) VALUES(?,?,?)")
        .bind(thread)
        .bind(u.id)
        .bind(body)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    s.shop_changed(id);
    Ok(Json(json!({"id":thread})))
}
pub async fn messages(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(id): Path<i64>,
    Query(page): Query<Page>,
) -> Api {
    auth::current(&s, &h).await?;
    thread_shop(&s, id).await?;
    let rows=sqlx::query("SELECT m.*,u.handle,u.name,u.avatar_data IS NOT NULL AS has_avatar FROM messages m JOIN users u ON u.id=m.author_id WHERE m.thread_id=? AND m.id<? ORDER BY m.id DESC LIMIT 60").bind(id).bind(page.before.unwrap_or(i64::MAX)).fetch_all(&s.db).await?;
    Ok(Json(rows_json(
        rows,
        &[
            "id",
            "thread_id",
            "author_id",
            "body",
            "created_at",
            "handle",
            "name",
            "has_avatar",
        ],
    )))
}
#[derive(Deserialize)]
pub struct MessageInput {
    body: String,
}
pub async fn send_message(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(id): Path<i64>,
    Json(input): Json<MessageInput>,
) -> Api {
    let u = auth::current(&s, &h).await?;
    let shop = thread_shop(&s, id).await?;
    require_member(&s, shop, u.id).await?;
    let body = domain::text(&input.body, "Mensagem", 1, 4000)?;
    let message = sqlx::query("INSERT INTO messages(thread_id,author_id,body) VALUES(?,?,?)")
        .bind(id)
        .bind(u.id)
        .bind(body)
        .execute(&s.db)
        .await?
        .last_insert_rowid();
    s.shop_changed(shop);
    Ok(Json(json!({"id":message})))
}
pub async fn delete_message(State(s): State<AppState>, h: HeaderMap, Path(id): Path<i64>) -> Api {
    let u = auth::current(&s, &h).await?;
    let shop: Option<i64> = sqlx::query_scalar(
        "SELECT t.shop_id FROM messages m JOIN threads t ON t.id=m.thread_id WHERE m.id=?",
    )
    .bind(id)
    .fetch_optional(&s.db)
    .await?;
    let shop = shop.ok_or_else(AppError::missing)?;
    require_admin(&s, shop, &u).await?;
    sqlx::query("DELETE FROM messages WHERE id=?")
        .bind(id)
        .execute(&s.db)
        .await?;
    s.shop_changed(shop);
    Ok(ok())
}
pub async fn conversations(State(s): State<AppState>, h: HeaderMap) -> Api {
    let u = auth::current(&s, &h).await?;
    let rows=sqlx::query("SELECT c.id,u.id AS user_id,u.handle,u.name,u.avatar_data IS NOT NULL AS has_avatar,(SELECT body FROM direct_messages WHERE conversation_id=c.id ORDER BY id DESC LIMIT 1) AS preview FROM conversations c JOIN users u ON u.id=CASE WHEN c.user_low=? THEN c.user_high ELSE c.user_low END WHERE c.user_low=? OR c.user_high=? ORDER BY coalesce((SELECT created_at FROM direct_messages WHERE conversation_id=c.id ORDER BY id DESC LIMIT 1),0) DESC,c.id DESC LIMIT 200").bind(u.id).bind(u.id).bind(u.id).fetch_all(&s.db).await?;
    Ok(Json(rows_json(rows, &["id", "user_id", "handle", "name", "has_avatar", "preview"])))
}
#[derive(Deserialize)]
pub struct ConversationInput {
    handle: String,
}
pub async fn create_conversation(
    State(s): State<AppState>,
    h: HeaderMap,
    Json(input): Json<ConversationInput>,
) -> Api {
    let u = auth::current(&s, &h).await?;
    let handle = domain::handle(&input.handle)?;
    let target: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE handle=?")
        .bind(handle)
        .fetch_optional(&s.db)
        .await?;
    let target = target.ok_or_else(|| AppError::bad("Nenhuma pessoa encontrada com esse @."))?;
    if target == u.id {
        return Err(AppError::bad("Escolha outra pessoa para conversar."));
    }
    let (a, b) = (u.id.min(target), u.id.max(target));
    let id:i64=sqlx::query_scalar("INSERT INTO conversations(user_low,user_high) VALUES(?,?) ON CONFLICT(user_low,user_high) DO UPDATE SET user_low=excluded.user_low RETURNING id").bind(a).bind(b).fetch_one(&s.db).await?;
    s.dm_changed(id, a, b);
    Ok(Json(json!({"id":id})))
}
async fn participants(s: &AppState, id: i64, user: i64) -> Result<(i64, i64)> {
    // The same response for nonexistent and unauthorized conversations prevents enumeration.
    sqlx::query_as(
        "SELECT user_low,user_high FROM conversations WHERE id=? AND (user_low=? OR user_high=?)",
    )
    .bind(id)
    .bind(user)
    .bind(user)
    .fetch_optional(&s.db)
    .await?
    .ok_or_else(AppError::missing)
}
pub async fn direct_messages(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(id): Path<i64>,
    Query(page): Query<Page>,
) -> Api {
    let u = auth::current(&s, &h).await?;
    participants(&s, id, u.id).await?;
    let rows=sqlx::query("SELECT m.id,m.author_id,m.body,m.created_at,u.handle,u.name,u.avatar_data IS NOT NULL AS has_avatar FROM direct_messages m JOIN users u ON u.id=m.author_id WHERE conversation_id=? AND m.id<? ORDER BY m.id DESC LIMIT 60").bind(id).bind(page.before.unwrap_or(i64::MAX)).fetch_all(&s.db).await?;
    Ok(Json(rows_json(
        rows,
        &["id", "author_id", "body", "created_at", "handle", "name", "has_avatar"],
    )))
}
pub async fn send_direct(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(id): Path<i64>,
    Json(input): Json<MessageInput>,
) -> Api {
    let u = auth::current(&s, &h).await?;
    let (a, b) = participants(&s, id, u.id).await?;
    let id_message =
        sqlx::query("INSERT INTO direct_messages(conversation_id,author_id,body) VALUES(?,?,?)")
            .bind(id)
            .bind(u.id)
            .bind(domain::text(&input.body, "Mensagem", 1, 4000)?)
            .execute(&s.db)
            .await?
            .last_insert_rowid();
    s.dm_changed(id, a, b);
    Ok(Json(json!({"id":id_message})))
}
pub async fn events(
    State(s): State<AppState>,
    h: HeaderMap,
) -> Result<Sse<impl futures_util::Stream<Item = std::result::Result<Event, Infallible>>>> {
    let u = auth::current(&s, &h).await?;
    let mut rx = s.events.subscribe();
    let mut shutdown = s.shutdown.subscribe();
    let stream = async_stream::stream! {
    let mut interval=tokio::time::interval(Duration::from_secs(25));
    yield Ok(Event::default().event("ready").data("{}"));
    loop {
    tokio::select!{
    _=shutdown.changed()=>break,
    _=interval.tick()=>{if auth::current(&s,&h).await.is_err(){yield Ok(Event::default().event("expired").data("{}"));break;}},
    change=rx.recv()=>{match change{
    Ok(c)=>{
    if auth::current(&s,&h).await.is_err(){yield Ok(Event::default().event("expired").data("{}"));break;}
    if c.participants.is_none_or(|(a,b)|u.id==a||u.id==b){
    yield Ok(Event::default().event("change").data(json!({"shop_id":c.shop_id,"conversation_id":c.conversation_id}).to_string()));
    }},
    Err(tokio::sync::broadcast::error::RecvError::Lagged(_))=>yield Ok(Event::default().event("resync").data("{}")),
    Err(_)=>break,
    }}
    }
    }
    };
    Ok(Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("coffee"),
    ))
}
