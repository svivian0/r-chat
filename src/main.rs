use coffee_chat::{Config, auth, database, router, state};
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "coffee_chat=info,tower_http=info".into()),
        )
        .init();
    std::fs::create_dir_all("data")?;
    let app_url = std::env::var("APP_URL")
        .unwrap_or("http://localhost:3000".into())
        .trim_end_matches('/')
        .to_owned();
    let secure = std::env::var("COOKIE_SECURE")
        .map(|v| v == "true")
        .unwrap_or(app_url.starts_with("https://"));
    let parsed = reqwest::Url::parse(&app_url)?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err("APP_URL deve conter apenas a origem, sem caminho ou credenciais.".into());
    }
    if !secure && !matches!(parsed.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")) {
        return Err("Use HTTPS e COOKIE_SECURE=true fora do localhost.".into());
    }
    if secure && parsed.scheme() != "https" {
        return Err("COOKIE_SECURE=true exige APP_URL HTTPS.".into());
    }
    let config = Config {
        app_url,
        secure,
        google_id: std::env::var("GOOGLE_CLIENT_ID").unwrap_or_default(),
        google_secret: std::env::var("GOOGLE_CLIENT_SECRET").unwrap_or_default(),
    };
    let db = database(&std::env::var("DATABASE_URL").unwrap_or("sqlite://data/coffee.db".into()))
        .await?;
    let s = state(db, config).await;
    auth::seed(&s).await?;
    let bind = std::env::var("BIND").unwrap_or("127.0.0.1:3000".into());
    let listener = tokio::net::TcpListener::bind(&bind).await?;
    tracing::info!(%bind,"Coffee Chat disponível");
    let shutdown = s.shutdown.clone();
    axum::serve(
        listener,
        router(s).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        stop_signal().await;
        let _ = shutdown.send(true);
    })
    .await?;
    Ok(())
}

async fn stop_signal() {
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .expect("SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {},
            _ = terminate.recv() => {},
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
