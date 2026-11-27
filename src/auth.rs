use crate::{
    AppState, domain,
    error::{AppError, Result},
};
use argon2::{
    Argon2, PasswordHasher, PasswordVerifier,
    password_hash::{PasswordHash, SaltString},
};
use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, header},
    response::{IntoResponse, Redirect, Response},
};
use rand::{RngCore, rngs::OsRng};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::FromRow;

#[derive(Serialize, FromRow, Clone, Debug)]
pub struct User {
    pub id: i64,
    pub handle: String,
    pub name: String,
    pub is_master: bool,
    pub has_avatar: bool,
}
pub fn random_token() -> String {
    let mut b = [0u8; 32];
    OsRng.fill_bytes(&mut b);
    hex::encode(b)
}
pub fn digest(v: &str) -> String {
    hex::encode(Sha256::digest(v.as_bytes()))
}
pub fn cookie(headers: &HeaderMap, key: &str) -> Option<String> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .find_map(|c| {
            let (k, v) = c.trim().split_once('=')?;
            (k == key).then(|| v.to_owned())
        })
}
pub async fn current(s: &AppState, h: &HeaderMap) -> Result<User> {
    let token = cookie(h, "coffee_session").ok_or_else(AppError::unauthorized)?;
    sqlx::query_as::<_,User>("SELECT u.id,u.handle,u.name,u.is_master,u.avatar_data IS NOT NULL AS has_avatar FROM users u JOIN sessions s ON s.user_id=u.id WHERE s.token_hash=? AND s.expires_at>unixepoch()")
 .bind(digest(&token)).fetch_optional(&s.db).await?.ok_or_else(AppError::unauthorized)
}
pub async fn hash_password(password: String) -> std::result::Result<String, String> {
    tokio::task::spawn_blocking(move || {
        Argon2::default()
            .hash_password(password.as_bytes(), &SaltString::generate(&mut OsRng))
            .map(|h| h.to_string())
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}
async fn verify(password: String, hash: String) -> bool {
    tokio::task::spawn_blocking(move || {
        PasswordHash::new(&hash).is_ok_and(|h| {
            Argon2::default()
                .verify_password(password.as_bytes(), &h)
                .is_ok()
        })
    })
    .await
    .unwrap_or(false)
}
fn session_cookie(s: &AppState, key: &str, value: &str, age: u32) -> String {
    format!(
        "{key}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={age}{}",
        if s.config.secure { "; Secure" } else { "" }
    )
}
async fn new_session(s: &AppState, id: i64) -> Result<String> {
    let token = random_token();
    sqlx::query("DELETE FROM sessions WHERE expires_at<=unixepoch()")
        .execute(&s.db)
        .await?;
    sqlx::query(
        "INSERT INTO sessions(token_hash,user_id,expires_at) VALUES(?,?,unixepoch()+604800)",
    )
    .bind(digest(&token))
    .bind(id)
    .execute(&s.db)
    .await?;
    Ok(session_cookie(s, "coffee_session", &token, 604800))
}
pub async fn config(State(s): State<AppState>) -> Json<serde_json::Value> {
    Json(
        json!({"google_enabled":!s.config.google_id.is_empty() && !s.config.google_secret.is_empty()}),
    )
}
#[derive(Deserialize)]
pub struct Credentials {
    handle: String,
    password: String,
    name: Option<String>,
}
pub async fn register(
    State(s): State<AppState>,
    Json(input): Json<Credentials>,
) -> Result<Response> {
    let handle = domain::handle(&input.handle)?;
    domain::password(&input.password)?;
    let name = domain::text(input.name.as_deref().unwrap_or(&handle), "Nome", 1, 60)?;
    let _permit = s
        .password_slots
        .acquire()
        .await
        .map_err(|_| AppError::bad("Tente novamente."))?;
    let hash = hash_password(input.password)
        .await
        .map_err(|_| AppError::bad("Não foi possível criar a conta."))?;
    let id = sqlx::query("INSERT INTO users(handle,name,password_hash) VALUES(?,?,?)")
        .bind(&handle)
        .bind(name)
        .bind(hash)
        .execute(&s.db)
        .await?
        .last_insert_rowid();
    Ok((
        [(header::SET_COOKIE, new_session(&s, id).await?)],
        Json(json!({"ok":true})),
    )
        .into_response())
}
pub async fn login(State(s): State<AppState>, Json(input): Json<Credentials>) -> Result<Response> {
    let handle = domain::handle(&input.handle)?;
    if input.password.len() > 128 {
        return Err(AppError::unauthorized());
    }
    let record: Option<(i64, Option<String>)> =
        sqlx::query_as("SELECT id,password_hash FROM users WHERE handle=?")
            .bind(handle)
            .fetch_optional(&s.db)
            .await?;
    let hash = record
        .as_ref()
        .and_then(|(_, hash)| hash.clone())
        .unwrap_or_else(|| s.dummy_hash.clone());
    let _permit = s
        .password_slots
        .acquire()
        .await
        .map_err(|_| AppError::bad("Tente novamente."))?;
    let valid = verify(input.password, hash).await;
    let id = record
        .filter(|(_, hash)| hash.is_some() && valid)
        .map(|v| v.0)
        .ok_or_else(|| {
            AppError(
                axum::http::StatusCode::UNAUTHORIZED,
                "Identificador ou senha incorretos.".into(),
            )
        })?;
    Ok((
        [(header::SET_COOKIE, new_session(&s, id).await?)],
        Json(json!({"ok":true})),
    )
        .into_response())
}
pub async fn logout(State(s): State<AppState>, h: HeaderMap) -> Result<Response> {
    if let Some(token) = cookie(&h, "coffee_session") {
        sqlx::query("DELETE FROM sessions WHERE token_hash=?")
            .bind(digest(&token))
            .execute(&s.db)
            .await?;
    }
    Ok((
        [(
            header::SET_COOKIE,
            session_cookie(&s, "coffee_session", "", 0),
        )],
        Json(json!({"ok":true})),
    )
        .into_response())
}
pub async fn me(State(s): State<AppState>, h: HeaderMap) -> Result<Json<User>> {
    Ok(Json(current(&s, &h).await?))
}
pub async fn avatar(State(s): State<AppState>, h: HeaderMap, Path(id): Path<i64>) -> Result<Response> {
    current(&s, &h).await?;
    let row: Option<(Option<Vec<u8>>, Option<String>)> = sqlx::query_as(
        "SELECT avatar_data, avatar_mime FROM users WHERE id=?",
    ).bind(id).fetch_optional(&s.db).await?;
    let (Some(data), Some(mime)) = row.ok_or_else(AppError::missing)? else {
        return Err(AppError::missing());
    };
    Ok(([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "no-store".into())], data).into_response())
}
pub async fn upload_avatar(State(s): State<AppState>, h: HeaderMap, body: Bytes) -> Result<Json<serde_json::Value>> {
    let user = current(&s, &h).await?;
    if body.is_empty() || body.len() > 2 * 1024 * 1024 {
        return Err(AppError::bad("Escolha uma imagem de até 2 MB."));
    }
    let mime = if body.starts_with(b"\x89PNG\r\n\x1a\n") { "image/png" }
        else if body.starts_with(b"\xff\xd8\xff") && body.ends_with(b"\xff\xd9") { "image/jpeg" }
        else if body.starts_with(b"GIF87a") || body.starts_with(b"GIF89a") { "image/gif" }
        else if body.starts_with(b"RIFF") && body.get(8..12) == Some(&b"WEBP"[..]) { "image/webp" }
        else { return Err(AppError::bad("Use uma imagem PNG, JPEG, GIF ou WebP.")); };
    sqlx::query("UPDATE users SET avatar_data=?,avatar_mime=? WHERE id=?")
        .bind(body.as_ref()).bind(mime).bind(user.id).execute(&s.db).await?;
    Ok(Json(json!({"ok":true})))
}
pub async fn delete_avatar(State(s): State<AppState>, h: HeaderMap) -> Result<Json<serde_json::Value>> {
    let user = current(&s, &h).await?;
    sqlx::query("UPDATE users SET avatar_data=NULL,avatar_mime=NULL WHERE id=?")
        .bind(user.id).execute(&s.db).await?;
    Ok(Json(json!({"ok":true})))
}
#[derive(Deserialize)]
pub struct Profile {
    name: String,
    handle: String,
}
pub async fn profile(
    State(s): State<AppState>,
    h: HeaderMap,
    Json(input): Json<Profile>,
) -> Result<Json<serde_json::Value>> {
    let user = current(&s, &h).await?;
    sqlx::query("UPDATE users SET name=?,handle=? WHERE id=?")
        .bind(domain::text(&input.name, "Nome", 1, 60)?)
        .bind(domain::handle(&input.handle)?)
        .bind(user.id)
        .execute(&s.db)
        .await?;
    Ok(Json(json!({"ok":true})))
}
#[derive(Deserialize)]
pub struct PasswordChange {
    current_password: String,
    new_password: String,
}
pub async fn change_password(
    State(s): State<AppState>,
    h: HeaderMap,
    Json(input): Json<PasswordChange>,
) -> Result<Response> {
    let user = current(&s, &h).await?;
    domain::password(&input.new_password)?;
    let old: Option<String> = sqlx::query_scalar("SELECT password_hash FROM users WHERE id=?")
        .bind(user.id)
        .fetch_one(&s.db)
        .await?;
    let _permit = s
        .password_slots
        .acquire()
        .await
        .map_err(|_| AppError::bad("Tente novamente."))?;
    if input.current_password.len() > 128
        || !verify(
            input.current_password,
            old.ok_or_else(|| AppError::bad("Esta conta usa o Google."))?,
        )
        .await
    {
        return Err(AppError::bad("Senha atual incorreta."));
    }
    let new_hash = hash_password(input.new_password)
        .await
        .map_err(|_| AppError::bad("Tente novamente."))?;
    let mut tx = s.db.begin().await?;
    sqlx::query("UPDATE users SET password_hash=? WHERE id=?")
        .bind(new_hash)
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM sessions WHERE user_id=?")
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok((
        [(
            header::SET_COOKIE,
            session_cookie(&s, "coffee_session", "", 0),
        )],
        Json(json!({"ok":true})),
    )
        .into_response())
}
pub async fn seed(s: &AppState) -> std::result::Result<(), Box<dyn std::error::Error>> {
    let exists: i64 = sqlx::query_scalar("SELECT count(*) FROM users WHERE is_master=1")
        .fetch_one(&s.db)
        .await?;
    if exists > 0 {
        return Ok(());
    }
    let password = std::env::var("MASTER_PASSWORD")
        .map_err(|_| "Defina MASTER_PASSWORD antes de criar o banco.")?;
    domain::password(&password)
        .map_err(|_| "MASTER_PASSWORD precisa ter ao menos 12 caracteres.")?;
    let handle = domain::handle(&std::env::var("MASTER_HANDLE").unwrap_or("master".into()))
        .map_err(|_| "MASTER_HANDLE inválido")?;
    let hash = hash_password(password).await?;
    let mut tx = s.db.begin().await?;
    let id = sqlx::query(
        "INSERT INTO users(handle,name,password_hash,is_master) VALUES(?,'ADM Master',?,1)",
    )
    .bind(handle)
    .bind(hash)
    .execute(&mut *tx)
    .await?
    .last_insert_rowid();
    for (name, theme, description) in [
        (
            "Café & Código",
            "Tecnologia",
            "Um café para conversar sobre Rust, projetos e descobertas na tecnologia.",
        ),
        (
            "Entre Páginas",
            "Livros & Arte",
            "Leituras que ficam, filmes para rever e ideias para compartilhar.",
        ),
        (
            "Mesa da Esquina",
            "Conversa livre",
            "Puxe uma cadeira. Aqui cabem as pequenas histórias do dia.",
        ),
    ] {
        let shop = sqlx::query("INSERT INTO shops(name,theme,description) VALUES(?,?,?)")
            .bind(name)
            .bind(theme)
            .bind(description)
            .execute(&mut *tx)
            .await?
            .last_insert_rowid();
        sqlx::query("INSERT INTO memberships(shop_id,user_id,role) VALUES(?,?,'admin')")
            .bind(shop)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}
// Authorization Code + PKCE. Identity comes from Google's TLS-protected userinfo endpoint.
pub async fn google_start(State(s): State<AppState>) -> Result<Response> {
    use base64::Engine;
    if s.config.google_id.is_empty() || s.config.google_secret.is_empty() {
        return Err(AppError::bad(
            "O administrador ainda precisa configurar o login Google.",
        ));
    }
    let state = random_token();
    let verifier = random_token();
    let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(Sha256::digest(verifier.as_bytes()));
    sqlx::query("DELETE FROM oauth_states WHERE expires_at<=unixepoch()")
        .execute(&s.db)
        .await?;
    sqlx::query("INSERT INTO oauth_states VALUES(?,?,unixepoch()+600)")
        .bind(digest(&state))
        .bind(verifier)
        .execute(&s.db)
        .await?;
    let mut url = reqwest::Url::parse("https://accounts.google.com/o/oauth2/v2/auth").unwrap();
    url.query_pairs_mut().extend_pairs([
        ("client_id", s.config.google_id.as_str()),
        (
            "redirect_uri",
            &format!("{}/auth/google/callback", s.config.app_url),
        ),
        ("response_type", "code"),
        ("scope", "openid email profile"),
        ("state", &state),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
    ]);
    let mut response = Redirect::to(url.as_str()).into_response();
    response.headers_mut().insert(
        header::SET_COOKIE,
        session_cookie(&s, "coffee_oauth", &state, 600)
            .parse()
            .unwrap(),
    );
    Ok(response)
}
#[derive(Deserialize)]
pub struct Callback {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}
#[derive(Deserialize)]
struct Token {
    access_token: String,
}
#[derive(Deserialize)]
struct GoogleUser {
    sub: String,
    name: Option<String>,
    email_verified: bool,
}
pub async fn google_callback(
    State(s): State<AppState>,
    h: HeaderMap,
    Query(q): Query<Callback>,
) -> Result<Response> {
    if q.error.is_some() {
        return Ok(Redirect::to("/?auth_error=cancelled").into_response());
    }
    let state = q.state.ok_or_else(AppError::forbidden)?;
    if cookie(&h, "coffee_oauth").as_deref() != Some(state.as_str()) {
        return Err(AppError::forbidden());
    }
    let verifier: Option<String> = sqlx::query_scalar(
        "DELETE FROM oauth_states WHERE state_hash=? AND expires_at>unixepoch() RETURNING verifier",
    )
    .bind(digest(&state))
    .fetch_optional(&s.db)
    .await?;
    let verifier = verifier.ok_or_else(AppError::forbidden)?;
    let fail = || AppError::bad("O Google não confirmou o login. Tente novamente.");
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| fail())?;
    let token = client
        .post("https://oauth2.googleapis.com/token")
        .form(&[
            ("client_id", s.config.google_id.clone()),
            ("client_secret", s.config.google_secret.clone()),
            ("code", q.code.ok_or_else(fail)?),
            ("code_verifier", verifier),
            ("grant_type", "authorization_code".into()),
            (
                "redirect_uri",
                format!("{}/auth/google/callback", s.config.app_url),
            ),
        ])
        .send()
        .await
        .map_err(|_| fail())?
        .error_for_status()
        .map_err(|_| fail())?
        .json::<Token>()
        .await
        .map_err(|_| fail())?;
    let identity = client
        .get("https://openidconnect.googleapis.com/v1/userinfo")
        .bearer_auth(token.access_token)
        .send()
        .await
        .map_err(|_| fail())?
        .error_for_status()
        .map_err(|_| fail())?
        .json::<GoogleUser>()
        .await
        .map_err(|_| fail())?;
    if !identity.email_verified || identity.sub.is_empty() {
        return Err(fail());
    }
    // Never auto-link by email or handle: an external account cannot acquire master rights.
    let existing: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE google_sub=?")
        .bind(&identity.sub)
        .fetch_optional(&s.db)
        .await?;
    let id = if let Some(id) = existing {
        id
    } else {
        let handle = format!("coffee_{}", &random_token()[..12]);
        let name = domain::text(
            identity.name.as_deref().unwrap_or("Visitante"),
            "Nome",
            1,
            60,
        )
        .unwrap_or_else(|_| "Visitante".into());
        sqlx::query("INSERT INTO users(handle,name,google_sub) VALUES(?,?,?) ON CONFLICT(google_sub) DO UPDATE SET google_sub=excluded.google_sub RETURNING id").bind(handle).bind(name).bind(identity.sub).fetch_one(&s.db).await.map(|r:sqlx::sqlite::SqliteRow|{use sqlx::Row;r.get::<i64,_>(0)})?
    };
    let mut response = Redirect::to("/").into_response();
    response.headers_mut().append(
        header::SET_COOKIE,
        new_session(&s, id).await?.parse().unwrap(),
    );
    response.headers_mut().append(
        header::SET_COOKIE,
        session_cookie(&s, "coffee_oauth", "", 0).parse().unwrap(),
    );
    Ok(response)
}
