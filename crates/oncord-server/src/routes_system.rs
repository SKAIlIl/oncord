use crate::db::now_iso;
use crate::security::{ApiError, AuthUser};
use crate::state::AppState;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use oncord_protocol::{
    PublishUpdateRequest, RtcSessionConfig, ServerWsEvent, UpdateManifest, UpdatePlatformAsset,
};
use oncord_sfu::build_client_rtc_config;
use rusqlite::{params, OptionalExtension};
use std::collections::BTreeMap;
use std::sync::{atomic::Ordering, Arc};

/// Public health check endpoint (`/healthz`) for load balancers, updater probes, and observability.
pub async fn healthz_handler(State(state): State<Arc<AppState>>) -> Result<Json<serde_json::Value>, ApiError> {
    let db_ok = state
        .db
        .with_read(|conn| {
            conn.query_row("SELECT 1", [], |r| r.get::<_, i32>(0))
                .map_err(|e| e.to_string())
        })
        .is_ok();

    Ok(Json(serde_json::json!({
        "status": if db_ok { "healthy" } else { "degraded" },
        "app": "Oncord Server",
        "version": env!("CARGO_PKG_VERSION"),
        "db_healthy": db_ok,
        "uptime_secs": state.started_at.elapsed().as_secs(),
        "voice_sfu_port": state.voice_sfu.local_addr().port(),
    })))
}

/// Authenticated observability & connection diagnostics snapshot (zero user content/audio recorded!).
pub async fn diagnostics_handler(
    State(state): State<Arc<AppState>>,
    _auth: AuthUser,
) -> Result<Json<serde_json::Value>, ApiError> {
    let active_voice_rooms = state.voice_rooms.read().len();
    let active_voice_participants: usize =
        state.voice_rooms.read().values().map(|m| m.len()).sum();

    Ok(Json(serde_json::json!({
        "server_version": env!("CARGO_PKG_VERSION"),
        "uptime_secs": state.started_at.elapsed().as_secs(),
        "online_users": state.online_user_count(),
        "active_voice_rooms": active_voice_rooms,
        "active_voice_participants": active_voice_participants,
        "voice_sfu_peers": state.voice_sfu.active_peer_count(),
        "voice_sfu_packets_routed": state.voice_sfu.total_packets_routed(),
        "video_sfu_rooms": state.video_sfu.active_room_count(),
        "ws_messages_processed": state.ws_messages_processed.load(Ordering::Relaxed),
        "server_errors_count": state.server_errors_count.load(Ordering::Relaxed),
        "max_attachment_bytes": state.config.max_attachment_bytes,
    })))
}

/// Returns ephemeral STUN/TURN WebRTC credentials tailored for the authenticated user.
pub async fn rtc_config_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> Result<Json<RtcSessionConfig>, ApiError> {
    Ok(Json(build_client_rtc_config(
        &state.config.ice_config,
        &auth.user_id,
    )))
}

/// Helper querying the latest published desktop version from SQLite `app_releases`.
pub fn load_latest_update_manifest(state: &AppState) -> Option<UpdateManifest> {
    state
        .db
        .with_read(|conn| {
            let latest_ver: Option<(String, String, bool, String)> = conn
                .query_row(
                    "SELECT version, notes, mandatory, published_at
                     FROM app_releases ORDER BY published_at DESC LIMIT 1",
                    [],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get::<_, i32>(2)? != 0,
                            r.get(3)?,
                        ))
                    },
                )
                .optional()
                .map_err(|e| e.to_string())?;

            let Some((ver, notes, mandatory, pub_date)) = latest_ver else {
                return Ok(None);
            };

            let mut stmt = conn
                .prepare_cached(
                    "SELECT platform, download_url, signature, sha256
                     FROM app_releases WHERE version = ?1",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([&ver], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        UpdatePlatformAsset {
                            url: r.get(1)?,
                            signature: r.get(2)?,
                            sha256: Some(r.get(3)?),
                        },
                    ))
                })
                .map_err(|e| e.to_string())?;

            let mut platforms = BTreeMap::new();
            for (plat, asset) in rows.flatten() {
                platforms.insert(plat, asset);
            }

            Ok(Some(UpdateManifest {
                version: ver,
                notes,
                pub_date,
                mandatory,
                platforms,
            }))
        })
        .ok()
        .flatten()
}

/// Tauri v2 Updater compatible JSON endpoint (`/api/v1/updates/latest.json`).
/// Returns `204 No Content` when no newer release is registered yet.
pub async fn latest_update_manifest_handler(State(state): State<Arc<AppState>>) -> Response {
    match load_latest_update_manifest(&state) {
        Some(manifest) => (StatusCode::OK, Json(manifest)).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    }
}

/// Protected Admin Release Publisher (`POST /api/v1/updates/publish` with header `X-Oncord-Release-Token`).
/// Persists the signed update manifest AND immediately pushes `SystemUpdateAvailable` live over WebSocket
/// to every connected Oncord client so users get an instant prompt to update!
pub async fn publish_update_handler(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<PublishUpdateRequest>,
) -> Result<Json<UpdateManifest>, ApiError> {
    let provided = headers
        .get("x-oncord-release-token")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");

    if provided.is_empty() || provided != state.config.admin_release_token {
        return Err(ApiError::unauthorized(
            "Mã xác thực phát hành bản cập nhật (X-Oncord-Release-Token) không hợp lệ.",
        ));
    }

    if req.version.trim().is_empty() || req.download_url.trim().is_empty() {
        return Err(ApiError::bad_request(
            "Phiên bản và đường dẫn tải bản cập nhật không được để trống.",
        ));
    }

    let pub_date = now_iso();
    state
        .db
        .with_write(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO app_releases
                 (version, platform, notes, mandatory, download_url, signature, sha256, published_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    req.version.trim(),
                    req.platform.trim(),
                    req.notes.trim(),
                    i32::from(req.mandatory),
                    req.download_url.trim(),
                    req.signature.trim(),
                    req.sha256.trim(),
                    pub_date
                ],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .map_err(ApiError::internal)?;

    let manifest = load_latest_update_manifest(&state)
        .ok_or_else(|| ApiError::internal("Không thể đọc lại manifest vừa phát hành."))?;

    // Push live update prompt to EVERY connected Oncord user immediately!
    state.broadcast_all(&ServerWsEvent::SystemUpdateAvailable {
        version: manifest.version.clone(),
        notes: manifest.notes.clone(),
        mandatory: manifest.mandatory,
        manifest_url: "/api/v1/updates/latest.json".into(),
    });

    tracing::info!(version = %manifest.version, "Phát hành bản cập nhật Oncord mới và thông báo tới toàn bộ người dùng");
    Ok(Json(manifest))
}
