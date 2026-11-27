use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode, header},
};
use coffee_chat::{Config, auth, router, state};
use serde_json::{Value, json};
use sqlx::sqlite::SqlitePoolOptions;
use tower::ServiceExt;

struct App {
    router: Router,
    db: sqlx::SqlitePool,
    shutdown: tokio::sync::watch::Sender<bool>,
}
impl App {
    async fn new() -> Self {
        let db = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!().run(&db).await.unwrap();
        let s = state(
            db.clone(),
            Config {
                app_url: "http://localhost:3000".into(),
                secure: false,
                google_id: String::new(),
                google_secret: String::new(),
            },
        )
        .await;
        let shutdown = s.shutdown.clone();
        Self {
            shutdown,
            router: router(s),
            db,
        }
    }
    async fn call(
        &self,
        method: &str,
        path: &str,
        cookie: &str,
        body: Value,
    ) -> (StatusCode, Value, String) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("x-requested-with", "coffee")
            .header("content-type", "application/json")
            .header(header::COOKIE, cookie)
            .body(if method == "GET" {
                Body::empty()
            } else {
                Body::from(body.to_string())
            })
            .unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let cookie = response
            .headers()
            .get(header::SET_COOKIE)
            .map(|v| v.to_str().unwrap().split(';').next().unwrap().to_string())
            .unwrap_or_default();
        let bytes = axum::body::to_bytes(response.into_body(), 1000000)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
            cookie,
        )
    }
    async fn register(&self, name: &str) -> String {
        let(status,_,cookie)=self.call("POST","/api/register","",json!({"handle":name,"name":name,"password":"a-long-password-123","is_master":true})).await;
        assert_eq!(status, StatusCode::OK);
        assert!(cookie.starts_with("coffee_session="));
        cookie
    }
}
#[tokio::test]
async fn public_topics_roles_and_master_moderation() {
    let app = App::new().await;
    let alice = app.register("alice").await;
    let bob = app.register("bobby").await;
    assert_eq!(
        app.call("GET", "/api/shops", "", json!({})).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        app.call("GET", "/api/me", &alice, json!({})).await.1["is_master"],
        false
    );
    let (status, shop, _) = app
        .call(
            "POST",
            "/api/shops",
            &alice,
            json!({"name":"Rust Coffee","theme":"Código","description":"Uma mesa para Rust"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let id = shop["id"].as_i64().unwrap();
    let base = format!("/api/shops/{id}");
    assert_eq!(
        app.call(
            "POST",
            &format!("{base}/threads"),
            &bob,
            json!({"title":"Invasão","body":"no"})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call("POST", &format!("{base}/join"), &bob, json!({}))
            .await
            .0,
        StatusCode::OK
    );
    let (_, topic, _) = app
        .call(
            "POST",
            &format!("{base}/threads"),
            &bob,
            json!({"title":"Como usar Rust?","body":"Olá, cafeteria ☕"}),
        )
        .await;
    let thread = topic["id"].as_i64().unwrap();
    let messages = format!("/api/threads/{thread}/messages");
    let (status, rows, _) = app.call("GET", &messages, &alice, json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rows[0]["body"], "Olá, cafeteria ☕");
    let message_id = rows[0]["id"].as_i64().unwrap();
    assert_eq!(
        app.call(
            "DELETE",
            &format!("/api/messages/{message_id}"),
            &bob,
            json!({})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call("DELETE", &base, &bob, json!({})).await.0,
        StatusCode::FORBIDDEN
    );
    let alice_id: i64 = sqlx::query_scalar("SELECT id FROM users WHERE handle='alice'")
        .fetch_one(&app.db)
        .await
        .unwrap();
    let bob_id: i64 = sqlx::query_scalar("SELECT id FROM users WHERE handle='bobby'")
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(
        app.call(
            "PATCH",
            &format!("{base}/members/{alice_id}"),
            &alice,
            json!({"role":"member"})
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.call(
            "PATCH",
            &format!("{base}/members/{bob_id}"),
            &bob,
            json!({"role":"admin"})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.call(
            "PATCH",
            &format!("{base}/members/{bob_id}"),
            &alice,
            json!({"role":"admin"})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        app.call(
            "DELETE",
            &format!("/api/messages/{message_id}"),
            &bob,
            json!({})
        )
        .await
        .0,
        StatusCode::OK
    );
    // Master can remove a shop even without membership.
    let master = app.register("master_test").await;
    sqlx::query("UPDATE users SET is_master=1 WHERE handle='master_test'")
        .execute(&app.db)
        .await
        .unwrap();
    assert_eq!(
        app.call("DELETE", &base, &master, json!({})).await.0,
        StatusCode::OK
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM threads")
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(count, 0);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM memberships")
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(count, 0);
}
#[tokio::test]
async fn private_messages_are_isolated_even_from_master() {
    let app = App::new().await;
    let alice = app.register("alice").await;
    let bob = app.register("bobby").await;
    let eve = app.register("evelyn").await;
    sqlx::query("UPDATE users SET is_master=1 WHERE handle='evelyn'")
        .execute(&app.db)
        .await
        .unwrap();
    let (_, conversation, _) = app
        .call(
            "POST",
            "/api/conversations",
            &alice,
            json!({"handle":"@bobby"}),
        )
        .await;
    let id = conversation["id"].as_i64().unwrap();
    let path = format!("/api/conversations/{id}/messages");
    assert_eq!(
        app.call("POST", &path, &alice, json!({"body":"segredo"}))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        app.call("GET", &path, &bob, json!({})).await.1[0]["body"],
        "segredo"
    );
    assert_eq!(
        app.call("GET", &path, &eve, json!({})).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.call("POST", &path, &eve, json!({"body":"intrusão"}))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert!(
        app.call("GET", "/api/conversations", &eve, json!({}))
            .await
            .1
            .as_array()
            .unwrap()
            .is_empty()
    );
    let (_, same, _) = app
        .call(
            "POST",
            "/api/conversations",
            &bob,
            json!({"handle":"alice"}),
        )
        .await;
    assert_eq!(same["id"], id);
}
#[tokio::test]
async fn passwords_sessions_and_csrf_are_enforced() {
    let app = App::new().await;
    let cookie = app.register("alice").await;
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE handle='alice'")
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert!(hash.starts_with("$argon2id$"));
    let token_hash: String = sqlx::query_scalar("SELECT token_hash FROM sessions")
        .fetch_one(&app.db)
        .await
        .unwrap();
    assert_eq!(token_hash.len(), 64);
    assert!(!cookie.contains(&token_hash));
    assert_eq!(
        app.call(
            "POST",
            "/api/login",
            "",
            json!({"handle":"alice","password":"wrong"})
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let (status, _, second) = app
        .call(
            "POST",
            "/api/login",
            "",
            json!({"handle":"alice","password":"a-long-password-123"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let request = Request::builder()
        .method("POST")
        .uri("/api/logout")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.router.clone().oneshot(request).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    let request = Request::builder()
        .method("POST")
        .uri("/api/logout")
        .header("x-requested-with", "coffee")
        .header(header::ORIGIN, "https://evil.example")
        .header(header::COOKIE, &cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        app.router.clone().oneshot(request).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(app.call("POST","/api/password",&cookie,json!({"current_password":"a-long-password-123","new_password":"another-long-password-456"})).await.0,StatusCode::OK);
    assert_eq!(
        app.call("GET", "/api/me", &cookie, json!({})).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        app.call("GET", "/api/me", &second, json!({})).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (status, _, new_cookie) = app
        .call(
            "POST",
            "/api/login",
            "",
            json!({"handle":"alice","password":"another-long-password-456"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        app.call("POST", "/api/logout", &new_cookie, json!({}))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        app.call("GET", "/api/me", &new_cookie, json!({})).await.0,
        StatusCode::UNAUTHORIZED
    );
}
#[tokio::test]
async fn pagination_validation_headers_and_google_state() {
    let app = App::new().await;
    let cookie = app.register("alice").await;
    let (_, shop, _) = app
        .call(
            "POST",
            "/api/shops",
            &cookie,
            json!({"name":"Café teste","theme":"Testes","description":"Descrição"}),
        )
        .await;
    let (_, topic, _) = app
        .call(
            "POST",
            &format!("/api/shops/{}/threads", shop["id"]),
            &cookie,
            json!({"title":"Teste de histórico","body":"primeira"}),
        )
        .await;
    let thread = topic["id"].as_i64().unwrap();
    for i in 0..70 {
        sqlx::query("INSERT INTO messages(thread_id,author_id,body) SELECT ?,id,? FROM users WHERE handle='alice'").bind(thread).bind(format!("mensagem {i}")).execute(&app.db).await.unwrap();
    }
    let path = format!("/api/threads/{thread}/messages");
    let (_, latest, _) = app.call("GET", &path, &cookie, json!({})).await;
    assert_eq!(latest.as_array().unwrap().len(), 60);
    let oldest = latest.as_array().unwrap().last().unwrap()["id"]
        .as_i64()
        .unwrap();
    let (_, older, _) = app
        .call(
            "GET",
            &format!("{path}?before={oldest}"),
            &cookie,
            json!({}),
        )
        .await;
    assert_eq!(older.as_array().unwrap().len(), 11);
    assert_eq!(
        app.call("POST", &path, &cookie, json!({"body":" "}))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.call("GET", "/auth/google", "", json!({})).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.call(
            "GET",
            "/auth/google/callback?state=forged&code=bad",
            "",
            json!({})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.headers()["x-content-type-options"], "nosniff");
    assert!(response.headers().contains_key("content-security-policy"));
}
#[tokio::test]
async fn expired_sessions_and_rate_limits() {
    let app = App::new().await;
    let cookie = app.register("alice").await;
    sqlx::query("UPDATE sessions SET expires_at=0")
        .execute(&app.db)
        .await
        .unwrap();
    assert_eq!(
        app.call("GET", "/api/me", &cookie, json!({})).await.0,
        StatusCode::UNAUTHORIZED
    );
    for _ in 0..11 {
        let status = app
            .call(
                "POST",
                "/api/login",
                "",
                json!({"handle":"bad;sql","password":"wrong"}),
            )
            .await
            .0;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    assert_eq!(
        app.call(
            "POST",
            "/api/login",
            "",
            json!({"handle":"bad;sql","password":"wrong"})
        )
        .await
        .0,
        StatusCode::TOO_MANY_REQUESTS
    );
}
#[tokio::test]
async fn password_salts_are_unique() {
    let a = auth::hash_password("a-long-password-123".into())
        .await
        .unwrap();
    let b = auth::hash_password("a-long-password-123".into())
        .await
        .unwrap();
    assert_ne!(a, b);
}

#[tokio::test]
async fn profile_photo_upload_visibility_and_removal() {
    use base64::Engine;
    let app = App::new().await;
    let alice = app.register("alice").await;
    let bob = app.register("bobby").await;
    let alice_id = app.call("GET", "/api/me", &alice, json!({})).await.1["id"].as_i64().unwrap();
    let image = base64::engine::general_purpose::STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/RZkAAAAASUVORK5CYII=").unwrap();
    let upload = |cookie: &str, bytes: Vec<u8>| Request::builder()
        .method("POST").uri("/api/me/avatar")
        .header(header::COOKIE, cookie)
        .header("x-requested-with", "coffee")
        .header(header::CONTENT_TYPE, "image/png")
        .body(Body::from(bytes)).unwrap();
    assert_eq!(app.router.clone().oneshot(upload("", image.clone())).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    assert_eq!(app.router.clone().oneshot(upload(&alice, b"<svg></svg>".to_vec())).await.unwrap().status(), StatusCode::BAD_REQUEST);
    let mut large = b"\xff\xd8\xff".to_vec();
    large.resize(100_000, 0);
    large.extend_from_slice(b"\xff\xd9");
    assert_eq!(app.router.clone().oneshot(upload(&alice, large)).await.unwrap().status(), StatusCode::OK);
    let mut oversized = b"\xff\xd8\xff".to_vec();
    oversized.resize(2 * 1024 * 1024 + 1, 0);
    oversized.extend_from_slice(b"\xff\xd9");
    assert_eq!(app.router.clone().oneshot(upload(&alice, oversized)).await.unwrap().status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(app.router.clone().oneshot(upload(&alice, image.clone())).await.unwrap().status(), StatusCode::OK);
    assert_eq!(app.call("GET", "/api/me", &alice, json!({})).await.1["has_avatar"], true);
    let response = app.router.clone().oneshot(Request::builder().uri(format!("/api/users/{alice_id}/avatar"))
        .header(header::COOKIE, &bob).body(Body::empty()).unwrap()).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(axum::body::to_bytes(response.into_body(), 2 * 1024 * 1024).await.unwrap().as_ref(), image.as_slice());
    assert_eq!(app.call("DELETE", "/api/me/avatar", &alice, json!({})).await.0, StatusCode::OK);
    assert_eq!(app.call("GET", "/api/me", &alice, json!({})).await.1["has_avatar"], false);
    assert_eq!(app.router.clone().oneshot(Request::builder().uri(format!("/api/users/{alice_id}/avatar"))
        .header(header::COOKIE, &bob).body(Body::empty()).unwrap()).await.unwrap().status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn realtime_stream_filters_private_events_and_revokes_sessions() {
    use futures_util::StreamExt;
    use std::time::Duration;
    let app = App::new().await;
    let alice = app.register("alice").await;
    let bob = app.register("bobby").await;
    let eve = app.register("evelyn").await;
    async fn events(app: &App, cookie: &str) -> axum::body::Body {
        app.router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/events")
                    .header(header::COOKIE, cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap()
            .into_body()
    }
    let mut bob_events = events(&app, &bob).await.into_data_stream();
    let mut eve_events = events(&app, &eve).await.into_data_stream();
    let ready = bob_events.next().await.unwrap().unwrap();
    assert!(String::from_utf8_lossy(&ready).contains("event: ready"));
    eve_events.next().await.unwrap().unwrap();
    let (_, conversation, _) = app
        .call(
            "POST",
            "/api/conversations",
            &alice,
            json!({"handle":"bobby"}),
        )
        .await;
    let event = tokio::time::timeout(Duration::from_secs(1), bob_events.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let text = String::from_utf8_lossy(&event);
    assert!(text.contains("event: change"));
    assert!(text.contains(&format!("\"conversation_id\":{}", conversation["id"])));
    assert!(!text.contains("participants"));
    assert!(
        tokio::time::timeout(Duration::from_millis(100), eve_events.next())
            .await
            .is_err()
    );
    app.call("POST", "/api/logout", &bob, json!({})).await;
    app.call(
        "POST",
        &format!("/api/conversations/{}/messages", conversation["id"]),
        &alice,
        json!({"body":"Depois da revogação"}),
    )
    .await;
    let expired = tokio::time::timeout(Duration::from_secs(1), bob_events.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(String::from_utf8_lossy(&expired).contains("event: expired"));
    app.shutdown.send(true).unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(1), eve_events.next())
            .await
            .unwrap()
            .is_none()
    );
}
