use oncord_server::{build_app_router, config::ServerConfig, state::AppState};
use tokio::net::TcpListener;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,oncord_server=info,oncord_sfu=info")),
        )
        .with_target(false)
        .init();

    let cfg = ServerConfig::from_env()?;
    let http_bind = cfg.http_bind;
    let db_path = cfg.db_path.clone();

    let state = AppState::new(cfg).await?;
    let voice_port = state.voice_sfu.local_addr().port();

    let listener = TcpListener::bind(http_bind).await?;
    let actual_http = listener.local_addr()?;

    tracing::info!(
        http_api = %actual_http,
        voice_udp_sfu_port = voice_port,
        sqlite_db = ?db_path,
        "Oncord Server + SFU đã khởi động sẵn sàng"
    );

    let app = build_app_router(state);
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    tracing::info!("Oncord Server đã dừng an toàn.");
    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}
