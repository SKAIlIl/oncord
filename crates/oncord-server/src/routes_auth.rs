use crate::db::{new_ulid, now_iso, Database};
use crate::security::{
    generate_opaque_token, generate_recovery_code, hash_secret_argon2id, issue_access_jwt,
    sha256_hex, validate_email, validate_password, validate_username, verify_secret_argon2id,
    ApiError, AuthUser, ACCESS_TOKEN_TTL_SECS, REFRESH_TOKEN_TTL_DAYS,
};
use crate::state::AppState;
use axum::{
    extract::{Query, State},
    Json,
};
use chrono::{Duration as ChronoDuration, Utc};
use oncord_protocol::{
    AuthResponse, LoginRequest, PasswordRecoveryRequest, PresenceStatus, RefreshTokenRequest,
    RegisterRequest, ServerWsEvent, UpdateProfileRequest, UserProfile,
};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Deserialize)]
pub struct UserSearchQuery {
    pub q: String,
}

pub fn load_user_profile(
    state: &AppState,
    user_id: &str,
    include_email: bool,
) -> Result<UserProfile, ApiError> {
    let row = state
        .db
        .with_read(|conn| {
            conn.query_row(
                "SELECT id, username, display_name, email, avatar_url, status_pref, custom_status, created_at
                 FROM users WHERE id = ?1",
                [user_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, Option<String>>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, Option<String>>(6)?,
                        r.get::<_, String>(7)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| e.to_string())
        })
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Người dùng không tồn tại."))?;

    let (live_status, active_voice_ch) = state.get_live_presence(&row.0);
    // Live presence comes strictly from active WebSocket sessions, never falsely reporting Online when disconnected!
    let effective_status = if live_status == PresenceStatus::Offline {
        PresenceStatus::Offline
    } else {
        parse_status_str(&row.5, live_status)
    };

    Ok(UserProfile {
        id: row.0,
        username: row.1,
        display_name: row.2,
        email: if include_email { Some(row.3) } else { None },
        avatar_url: row.4,
        status: effective_status,
        custom_status: row.6,
        active_voice_channel_id: active_voice_ch,
        created_at: row.7,
    })
}

pub fn parse_status_str(s: &str, fallback: PresenceStatus) -> PresenceStatus {
    match s {
        "online" => PresenceStatus::Online,
        "idle" => PresenceStatus::Idle,
        "dnd" => PresenceStatus::Dnd,
        "offline" => PresenceStatus::Offline,
        _ => fallback,
    }
}

pub fn status_to_str(s: PresenceStatus) -> &'static str {
    match s {
        PresenceStatus::Online => "online",
        PresenceStatus::Idle => "idle",
        PresenceStatus::Dnd => "dnd",
        PresenceStatus::Offline => "offline",
    }
}

fn create_session_and_tokens(
    db: &Database,
    jwt_secret: &[u8],
    user_id: &str,
    device_name: Option<&str>,
) -> Result<(String, String), ApiError> {
    let session_id = new_ulid();
    let refresh_raw = generate_opaque_token(32);
    let refresh_hash = sha256_hex(&refresh_raw);
    let expires_at = (Utc::now() + ChronoDuration::days(REFRESH_TOKEN_TTL_DAYS))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

    db.with_write(|conn| {
        conn.execute(
            "INSERT INTO auth_sessions (id, user_id, refresh_token_hash, device_name, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![session_id, user_id, refresh_hash, device_name, expires_at],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })
    .map_err(ApiError::internal)?;

    let access_token = issue_access_jwt(user_id, &session_id, jwt_secret)?;
    Ok((access_token, refresh_raw))
}

pub async fn register_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<RegisterRequest>,
) -> Result<Json<AuthResponse>, ApiError> {
    let username = validate_username(&req.username)?;
    let email = validate_email(&req.email)?;
    validate_password(&req.password)?;

    state
        .rate_limiter
        .check(&format!("register:{email}"), 5, Duration::from_secs(60))?;

    let display_name = req
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&username)
        .chars()
        .take(48)
        .collect::<String>();

    let password_hash = hash_secret_argon2id(&req.password)?;
    let recovery_code = generate_recovery_code();
    let recovery_hash = hash_secret_argon2id(&recovery_code)?;
    let user_id = new_ulid();

    state
        .db
        .with_write(|conn| {
            let exists: bool = conn
                .query_row(
                    "SELECT 1 FROM users WHERE username = ?1 OR email = ?2",
                    params![username, email],
                    |_| Ok(true),
                )
                .optional()
                .map_err(|e| e.to_string())?
                .unwrap_or(false);
            if exists {
                return Err("CONFLICT".into());
            }

            conn.execute(
                "INSERT INTO users (id, username, email, display_name, password_hash, recovery_code_hash)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![user_id, username, email, display_name, password_hash, recovery_hash],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .map_err(|e| {
            if e == "CONFLICT" {
                ApiError::conflict("Tên người dùng hoặc email đã được sử dụng.")
            } else {
                ApiError::internal(e)
            }
        })?;

    let (access_token, refresh_token) =
        create_session_and_tokens(&state.db, &state.config.jwt_secret, &user_id, Some("Desktop"))?;
    let user = load_user_profile(&state, &user_id, true)?;

    tracing::info!(user_id = %user.id, username = %user.username, "Tài khoản Oncord mới được đăng ký");

    Ok(Json(AuthResponse {
        access_token,
        refresh_token,
        expires_in_secs: ACCESS_TOKEN_TTL_SECS,
        recovery_code: Some(recovery_code),
        user,
    }))
}

pub async fn login_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<LoginRequest>,
) -> Result<Json<AuthResponse>, ApiError> {
    let login = req.login.trim();
    if login.is_empty() || req.password.is_empty() {
        return Err(ApiError::bad_request("Vui lòng nhập tài khoản và mật khẩu."));
    }

    state.rate_limiter.check(
        &format!("login:{}", login.to_lowercase()),
        10,
        Duration::from_secs(60),
    )?;

    let row = state
        .db
        .with_read(|conn| {
            conn.query_row(
                "SELECT id, password_hash FROM users WHERE username = ?1 OR email = ?1",
                [login],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())
        })
        .map_err(ApiError::internal)?;

    let Some((user_id, password_hash)) = row else {
        return Err(ApiError::unauthorized("Thông tin đăng nhập không chính xác."));
    };

    if !verify_secret_argon2id(&req.password, &password_hash) {
        return Err(ApiError::unauthorized("Thông tin đăng nhập không chính xác."));
    }

    let (access_token, refresh_token) = create_session_and_tokens(
        &state.db,
        &state.config.jwt_secret,
        &user_id,
        req.device_name.as_deref(),
    )?;
    let user = load_user_profile(&state, &user_id, true)?;

    tracing::info!(user_id = %user.id, "Đăng nhập Oncord thành công");

    Ok(Json(AuthResponse {
        access_token,
        refresh_token,
        expires_in_secs: ACCESS_TOKEN_TTL_SECS,
        recovery_code: None,
        user,
    }))
}

pub async fn refresh_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<RefreshTokenRequest>,
) -> Result<Json<AuthResponse>, ApiError> {
    if req.refresh_token.trim().is_empty() {
        return Err(ApiError::bad_request("Thiếu refresh token."));
    }

    let old_hash = sha256_hex(req.refresh_token.trim());
    let now_str = now_iso();

    // Rotate refresh token atomically
    let (user_id, new_session_id, new_refresh_raw) = state
        .db
        .with_write(|conn| {
            let found: Option<(String, String, Option<String>)> = conn
                .query_row(
                    "SELECT id, user_id, device_name FROM auth_sessions
                     WHERE refresh_token_hash = ?1 AND revoked_at IS NULL AND expires_at > ?2",
                    params![old_hash, now_str],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(|e| e.to_string())?;

            let Some((old_sid, uid, device_name)) = found else {
                return Err("INVALID_REFRESH".into());
            };

            conn.execute(
                "UPDATE auth_sessions SET revoked_at = ?1 WHERE id = ?2",
                params![now_str, old_sid],
            )
            .map_err(|e| e.to_string())?;

            let new_sid = new_ulid();
            let new_raw = generate_opaque_token(32);
            let new_hash = sha256_hex(&new_raw);
            let expires_at = (Utc::now() + ChronoDuration::days(REFRESH_TOKEN_TTL_DAYS))
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

            conn.execute(
                "INSERT INTO auth_sessions (id, user_id, refresh_token_hash, device_name, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![new_sid, uid, new_hash, device_name, expires_at],
            )
            .map_err(|e| e.to_string())?;

            Ok((uid, new_sid, new_raw))
        })
        .map_err(|e| {
            if e == "INVALID_REFRESH" {
                ApiError::unauthorized("Refresh token không hợp lệ hoặc đã hết hạn.")
            } else {
                ApiError::internal(e)
            }
        })?;

    let access_token = issue_access_jwt(&user_id, &new_session_id, &state.config.jwt_secret)?;
    let user = load_user_profile(&state, &user_id, true)?;

    Ok(Json(AuthResponse {
        access_token,
        refresh_token: new_refresh_raw,
        expires_in_secs: ACCESS_TOKEN_TTL_SECS,
        recovery_code: None,
        user,
    }))
}

pub async fn logout_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> Result<Json<serde_json::Value>, ApiError> {
    let now_str = now_iso();
    state
        .db
        .with_write(|conn| {
            conn.execute(
                "UPDATE auth_sessions SET revoked_at = ?1 WHERE id = ?2 AND user_id = ?3",
                params![now_str, auth.session_id, auth.user_id],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .map_err(ApiError::internal)?;

    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn recover_password_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PasswordRecoveryRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let email = validate_email(&req.email)?;
    validate_password(&req.new_password)?;

    state
        .rate_limiter
        .check(&format!("recover:{email}"), 5, Duration::from_secs(300))?;

    let row = state
        .db
        .with_read(|conn| {
            conn.query_row(
                "SELECT id, recovery_code_hash FROM users WHERE email = ?1",
                [&email],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())
        })
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::unauthorized("Email hoặc mã khôi phục không hợp lệ."))?;

    if !verify_secret_argon2id(req.recovery_code.trim(), &row.1) {
        return Err(ApiError::unauthorized(
            "Email hoặc mã khôi phục không hợp lệ.",
        ));
    }

    let new_pw_hash = hash_secret_argon2id(&req.new_password)?;
    let next_recovery_code = generate_recovery_code();
    let next_recovery_hash = hash_secret_argon2id(&next_recovery_code)?;
    let now_str = now_iso();

    state
        .db
        .with_write(|conn| {
            conn.execute(
                "UPDATE users SET password_hash = ?1, recovery_code_hash = ?2, updated_at = ?3 WHERE id = ?4",
                params![new_pw_hash, next_recovery_hash, now_str, row.0],
            )
            .map_err(|e| e.to_string())?;
            // Revoke all old sessions after password recovery
            conn.execute(
                "UPDATE auth_sessions SET revoked_at = ?1 WHERE user_id = ?2 AND revoked_at IS NULL",
                params![now_str, row.0],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .map_err(ApiError::internal)?;

    Ok(Json(serde_json::json!({
        "ok": true,
        "new_recovery_code": next_recovery_code
    })))
}

pub async fn get_me_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> Result<Json<UserProfile>, ApiError> {
    Ok(Json(load_user_profile(&state, &auth.user_id, true)?))
}

pub async fn update_me_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Json(req): Json<UpdateProfileRequest>,
) -> Result<Json<UserProfile>, ApiError> {
    let now_str = now_iso();
    state
        .db
        .with_write(|conn| {
            if let Some(dn) = &req.display_name {
                let clean: String = dn.trim().chars().take(48).collect();
                if !clean.is_empty() {
                    conn.execute(
                        "UPDATE users SET display_name = ?1, updated_at = ?2 WHERE id = ?3",
                        params![clean, now_str, auth.user_id],
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
            if let Some(av) = &req.avatar_url {
                conn.execute(
                    "UPDATE users SET avatar_url = ?1, updated_at = ?2 WHERE id = ?3",
                    params![av.trim(), now_str, auth.user_id],
                )
                .map_err(|e| e.to_string())?;
            }
            if let Some(st) = req.status_pref {
                conn.execute(
                    "UPDATE users SET status_pref = ?1, updated_at = ?2 WHERE id = ?3",
                    params![status_to_str(st), now_str, auth.user_id],
                )
                .map_err(|e| e.to_string())?;
            }
            if let Some(cs) = &req.custom_status {
                let clean: String = cs.trim().chars().take(100).collect();
                let opt = if clean.is_empty() { None } else { Some(clean) };
                conn.execute(
                    "UPDATE users SET custom_status = ?1, updated_at = ?2 WHERE id = ?3",
                    params![opt, now_str, auth.user_id],
                )
                .map_err(|e| e.to_string())?;
            }
            if let Some(allow_dms) = req.allow_dms_from_strangers {
                conn.execute(
                    "UPDATE users SET allow_dms_from_strangers = ?1, updated_at = ?2 WHERE id = ?3",
                    params![i32::from(allow_dms), now_str, auth.user_id],
                )
                .map_err(|e| e.to_string())?;
            }
            Ok(())
        })
        .map_err(ApiError::internal)?;

    // Sync live presence entry if user is currently online
    if req.status_pref.is_some() || req.custom_status.is_some() {
        let mut active_voice = None;
        let mut new_status = PresenceStatus::Online;
        let mut new_custom = None;
        let is_online = {
            let mut guard = state.presence.write();
            if let Some(entry) = guard.get_mut(&auth.user_id) {
                if let Some(st) = req.status_pref {
                    entry.status = st;
                }
                if let Some(cs) = &req.custom_status {
                    let clean = cs.trim().to_string();
                    entry.custom_status = if clean.is_empty() { None } else { Some(clean) };
                }
                new_status = if entry.status == PresenceStatus::Offline {
                    PresenceStatus::Offline
                } else {
                    entry.status
                };
                new_custom = entry.custom_status.clone();
                active_voice = entry.active_voice_channel_id.clone();
                entry.connection_count > 0
            } else {
                false
            }
        };
        if is_online {
            state.broadcast_all(&ServerWsEvent::PresenceUpdated {
                user_id: auth.user_id.clone(),
                status: new_status,
                custom_status: new_custom,
                active_voice_channel_id: active_voice,
            });
        }
    }

    Ok(Json(load_user_profile(&state, &auth.user_id, true)?))
}

pub async fn search_users_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Query(query): Query<UserSearchQuery>,
) -> Result<Json<Vec<UserProfile>>, ApiError> {
    let q = query.q.trim();
    if q.is_empty() {
        return Ok(Json(Vec::new()));
    }
    let pattern = format!("%{}%", q.replace('%', ""));
    let ids: Vec<String> = state
        .db
        .with_read(|conn| {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT id FROM users
                     WHERE id != ?1 AND (username LIKE ?2 OR display_name LIKE ?2)
                     ORDER BY username ASC LIMIT 20",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![auth.user_id, pattern], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?;
            Ok(rows.flatten().collect())
        })
        .map_err(ApiError::internal)?;

    let mut out = Vec::with_capacity(ids.len());
    for uid in ids {
        if let Ok(p) = load_user_profile(&state, &uid, false) {
            out.push(p);
        }
    }
    Ok(Json(out))
}
