use std::time::Duration;

use reqwest::Client;
use tracing_subscriber::EnvFilter;

use jellint_server::api::{build_router, AppState};
use jellint_server::config::AppConfig;
use jellint_server::db::Database;
use jellint_server::engine::scheduler::spawn_background_jobs;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = AppConfig::from_env();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("jellint_server=info,tower_http=info")),
        )
        .init();

    let db = Database::connect(&config.db_path).await?;
    jellint_server::api::auth::ensure_env_bootstrap_user(&db).await;
    let http = Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(format!("Jellint/{}", env!("CARGO_PKG_VERSION")))
        .build()?;

    spawn_background_jobs(db.clone(), config.clone(), http.clone());

    let state = AppState::new(config.clone(), db, http);

    let app = build_router(state);
    let listener = tokio::net::TcpListener::bind(config.bind).await?;
    tracing::info!(addr = %config.bind, "Jellint server listening");

    axum::serve(listener, app).await?;
    Ok(())
}
