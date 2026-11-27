pub mod auth;
pub mod chat;
pub mod domain;
pub mod error;
use axum::{
    Router,
    extract::{ConnectInfo, DefaultBodyLimit, Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, patch, post},
};
use serde::Serialize;
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
};
use std::{
    collections::HashMap,
    net::SocketAddr,
    str::FromStr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{Semaphore, broadcast};
use tower_http::{services::ServeDir, trace::TraceLayer};

#[derive(Clone)]
pub struct Config {
    pub app_url: String,
    pub secure: bool,
    pub google_id: String,
    pub google_secret: String,
}
#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub config: Config,
    pub events: broadcast::Sender<Change>,
    pub password_slots: Arc<Semaphore>,
    pub dummy_hash: String,
    pub shutdown: tokio::sync::watch::Sender<bool>,
    limits: Arc<Mutex<HashMap<String, (Instant, u32)>>>,
}
#[derive(Clone, Serialize)]
pub struct Change {
    pub shop_id: Option<i64>,
    pub conversation_id: Option<i64>,
    pub participants: Option<(i64, i64)>,
}
impl AppState {
    pub fn shop_changed(&self, id: i64) {
        let _ = self.events.send(Change {
            shop_id: Some(id),
            conversation_id: None,
            participants: None,
        });
    }
    pub fn dm_changed(&self, id: i64, a: i64, b: i64) {
        let _ = self.events.send(Change {
            shop_id: None,
            conversation_id: Some(id),
            participants: Some((a, b)),
        });
    }
}
pub async fn database(url: &str) -> Result<SqlitePool, Box<dyn std::error::Error>> {
    let options = SqliteConnectOptions::from_str(url)?
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(Duration::from_secs(5));
    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await?;
    sqlx::migrate!().run(&pool).await?;
    Ok(pool)
}
pub async fn state(db: SqlitePool, config: Config) -> AppState {
    let dummy_hash = auth::hash_password("nonexistent-account-dummy-password".into())
        .await
        .expect("password hashing");
    AppState {
        db,
        config,
        events: broadcast::channel(128).0,
        password_slots: Arc::new(Semaphore::new(4)),
        dummy_hash,
        shutdown: tokio::sync::watch::channel(false).0,
        limits: Arc::new(Mutex::new(HashMap::new())),
    }
}
pub fn router(s: AppState) -> Router {
    Router::new()
        .route("/api/config", get(auth::config))
        .route("/api/register", post(auth::register))
        .route("/api/login", post(auth::login))
        .route("/api/logout", post(auth::logout))
        .route("/api/me", get(auth::me).patch(auth::profile))
        .route("/api/me/avatar", post(auth::upload_avatar).delete(auth::delete_avatar).layer(DefaultBodyLimit::max(2 * 1024 * 1024)))
        .route("/api/users/{id}/avatar", get(auth::avatar))
        .route("/api/password", post(auth::change_password))
        .route("/auth/google", get(auth::google_start))
        .route("/auth/google/callback", get(auth::google_callback))
        .route("/api/shops", get(chat::shops).post(chat::create_shop))
        .route("/api/shops/{id}", delete(chat::delete_shop))
        .route("/api/shops/{id}/join", post(chat::join_shop))
        .route(
            "/api/shops/{id}/threads",
            get(chat::threads).post(chat::create_thread),
        )
        .route("/api/shops/{id}/members", get(chat::members))
        .route(
            "/api/shops/{id}/members/{user_id}",
            patch(chat::member_role),
        )
        .route(
            "/api/threads/{id}/messages",
            get(chat::messages).post(chat::send_message),
        )
        .route("/api/messages/{id}", delete(chat::delete_message))
        .route(
            "/api/conversations",
            get(chat::conversations).post(chat::create_conversation),
        )
        .route(
            "/api/conversations/{id}/messages",
            get(chat::direct_messages).post(chat::send_direct),
        )
        .route("/api/events", get(chat::events))
        .route("/health", get(|| async { "ok" }))
        .fallback_service(ServeDir::new("static").append_index_html_on_directories(true))
        .layer(DefaultBodyLimit::max(16 * 1024))
        .layer(middleware::from_fn_with_state(s.clone(), security))
        .layer(TraceLayer::new_for_http().make_span_with(|request: &Request| {
            tracing::info_span!("http", method = %request.method(), path = %request.uri().path())
        }))
        .with_state(s)
}
async fn security(State(s): State<AppState>, req: Request, next: Next) -> Response {
    let path = req.uri().path().to_owned();
    if !matches!(
        *req.method(),
        axum::http::Method::GET | axum::http::Method::HEAD | axum::http::Method::OPTIONS
    ) {
        if req
            .headers()
            .get("x-requested-with")
            .and_then(|v| v.to_str().ok())
            != Some("coffee")
            || req
                .headers()
                .get(header::ORIGIN)
                .is_some_and(|v| v.to_str().ok() != Some(s.config.app_url.as_str()))
        {
            return error::AppError::forbidden().into_response();
        }
    }
    // Bound work and memory; do not trust forwarded headers from arbitrary clients.
    if (path.starts_with("/api/")
        && (req.method() != axum::http::Method::GET || path == "/api/events"))
        || path.starts_with("/auth/google")
    {
        let ip = req
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map(|v| v.0.ip().to_string())
            .unwrap_or_else(|| "local".into());
        let auth = matches!(
            path.as_str(),
            "/api/login" | "/api/register" | "/api/password"
        ) || path.starts_with("/auth/google");
        let key = format!("{ip}:{auth}");
        let mut limits = s.limits.lock().unwrap();
        limits.retain(|_, v| v.0.elapsed() < Duration::from_secs(60));
        if limits.len() > 10000 && !limits.contains_key(&key) {
            return StatusCode::TOO_MANY_REQUESTS.into_response();
        }
        let entry = limits.entry(key).or_insert((Instant::now(), 0));
        entry.1 += 1;
        if entry.1 > if auth { 12 } else { 120 } {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                axum::Json(serde_json::json!({"error":"Muitas tentativas. Aguarde um minuto."})),
            )
                .into_response();
        }
    }
    let mut response = next.run(req).await;
    let h = response.headers_mut();
    h.insert(header::CONTENT_SECURITY_POLICY,"default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'".parse().unwrap());
    h.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    h.insert(header::REFERRER_POLICY, "same-origin".parse().unwrap());
    h.insert(
        "permissions-policy",
        "camera=(), microphone=(), geolocation=()".parse().unwrap(),
    );
    h.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    if s.config.secure {
        h.insert(
            header::STRICT_TRANSPORT_SECURITY,
            "max-age=31536000".parse().unwrap(),
        );
    }
    response
}
