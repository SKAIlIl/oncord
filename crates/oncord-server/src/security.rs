use crate::state::AppState;
use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Algorithm, Argon2, Params, Version,
};
use axum::{
    async_trait,
    extract::FromRequestParts,
    http::{header::AUTHORIZATION, request::Parts, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use hmac::{Hmac, Mac};
use parking_lot::Mutex;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

type HmacSha256 = Hmac<Sha256>;

pub const ACCESS_TOKEN_TTL_SECS: u64 = 3600; // 1 hour
pub const REFRESH_TOKEN_TTL_DAYS: i64 = 30;

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
}

impl ApiError {
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code: "bad_request",
            message: msg.into(),
        }
    }

    pub fn unauthorized(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            code: "unauthorized",
            message: msg.into(),
        }
    }

    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            code: "forbidden",
            message: msg.into(),
        }
    }

    pub fn not_found(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code: "not_found",
            message: msg.into(),
        }
    }

    pub fn conflict(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code: "conflict",
            message: msg.into(),
        }
    }

    pub fn rate_limited(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::TOO_MANY_REQUESTS,
            code: "rate_limited",
            message: msg.into(),
        }
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: "internal_error",
            message: msg.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = serde_json::json!({
            "error": {
                "code": self.code,
                "message": self.message,
            }
        });
        (self.status, Json(body)).into_response()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JwtClaims {
    pub sub: String, // user_id
    pub sid: String, // auth_session_id
    pub iat: u64,
    pub exp: u64,
}

fn argon2_instance() -> Argon2<'static> {
    // Balanced Argon2id parameters: 19 MiB memory, 2 iterations, 1 lane (OWASP recommended minimum)
    let params = Params::new(19 * 1024, 2, 1, None).unwrap_or_default();
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

pub fn hash_secret_argon2id(secret: &str) -> Result<String, ApiError> {
    let salt = SaltString::generate(&mut OsRng);
    argon2_instance()
        .hash_password(secret.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|_| ApiError::internal("Lỗi băm mật khẩu Argon2id"))
}

pub fn verify_secret_argon2id(secret: &str, phc_hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(phc_hash) else {
        return false;
    };
    argon2_instance()
        .verify_password(secret.as_bytes(), &parsed)
        .is_ok()
}

pub fn issue_access_jwt(user_id: &str, session_id: &str, secret: &[u8]) -> Result<String, ApiError> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let claims = JwtClaims {
        sub: user_id.to_string(),
        sid: session_id.to_string(),
        iat: now,
        exp: now + ACCESS_TOKEN_TTL_SECS,
    };
    let header_b64 = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let claims_bytes =
        serde_json::to_vec(&claims).map_err(|_| ApiError::internal("JWT serialize error"))?;
    let claims_b64 = URL_SAFE_NO_PAD.encode(&claims_bytes);
    let signing_input = format!("{header_b64}.{claims_b64}");

    let mut mac =
        HmacSha256::new_from_slice(secret).map_err(|_| ApiError::internal("JWT key error"))?;
    mac.update(signing_input.as_bytes());
    let sig_b64 = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());

    Ok(format!("{signing_input}.{sig_b64}"))
}

pub fn verify_access_jwt(token: &str, secret: &[u8]) -> Result<JwtClaims, ApiError> {
    let mut parts = token.split('.');
    let (Some(header_b64), Some(claims_b64), Some(sig_b64), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(ApiError::unauthorized("Định dạng token không hợp lệ"));
    };

    let sig_bytes = URL_SAFE_NO_PAD
        .decode(sig_b64)
        .map_err(|_| ApiError::unauthorized("Chữ ký token không hợp lệ"))?;

    let signing_input = format!("{header_b64}.{claims_b64}");
    let mut mac =
        HmacSha256::new_from_slice(secret).map_err(|_| ApiError::internal("JWT key error"))?;
    mac.update(signing_input.as_bytes());
    mac.verify_slice(&sig_bytes)
        .map_err(|_| ApiError::unauthorized("Xác thực chữ ký token thất bại"))?;

    let claims_json = URL_SAFE_NO_PAD
        .decode(claims_b64)
        .map_err(|_| ApiError::unauthorized("Payload token không hợp lệ"))?;
    let claims: JwtClaims = serde_json::from_slice(&claims_json)
        .map_err(|_| ApiError::unauthorized("Cấu trúc claims không hợp lệ"))?;

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    if claims.exp <= now {
        return Err(ApiError::unauthorized("Phiên đăng nhập đã hết hạn"));
    }

    Ok(claims)
}

pub fn generate_opaque_token(num_bytes: usize) -> String {
    let mut buf = vec![0u8; num_bytes];
    rand::thread_rng().fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(&buf)
}

pub fn generate_recovery_code() -> String {
    let mut buf = [0u8; 10];
    rand::thread_rng().fill_bytes(&mut buf);
    let hex_str = hex::encode_upper(buf);
    format!(
        "ONC-{}-{}-{}-{}",
        &hex_str[0..5],
        &hex_str[5..10],
        &hex_str[10..15],
        &hex_str[15..20]
    )
}

pub fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

/// Extracted authenticated user context for Axum handlers.
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub user_id: String,
    pub session_id: String,
}

#[async_trait]
impl FromRequestParts<Arc<AppState>> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let auth_header = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| ApiError::unauthorized("Thiếu header Authorization"))?;

        let token = auth_header
            .strip_prefix("Bearer ")
            .ok_or_else(|| ApiError::unauthorized("Yêu cầu chuẩn Bearer token"))?;

        let claims = verify_access_jwt(token, &state.config.jwt_secret)?;

        // Verify session has not been revoked in database
        let is_active = state
            .db
            .with_read(|conn| {
                let mut stmt = conn
                    .prepare_cached(
                        "SELECT 1 FROM auth_sessions WHERE id = ?1 AND user_id = ?2 AND revoked_at IS NULL",
                    )
                    .map_err(|e| e.to_string())?;
                Ok(stmt.exists([&claims.sid, &claims.sub]).unwrap_or(false))
            })
            .map_err(ApiError::internal)?;

        if !is_active {
            return Err(ApiError::unauthorized("Phiên đăng nhập đã bị thu hồi"));
        }

        Ok(Self {
            user_id: claims.sub,
            session_id: claims.sid,
        })
    }
}

/// Bounded sliding-window rate limiter preventing brute-force, spam, and memory leaks.
pub struct RateLimiter {
    buckets: Mutex<HashMap<String, (u32, Instant)>>,
    last_gc: Mutex<Instant>,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self {
            buckets: Mutex::new(HashMap::new()),
            last_gc: Mutex::new(Instant::now()),
        }
    }

    pub fn check(&self, key: &str, max_requests: u32, window: Duration) -> Result<(), ApiError> {
        let now = Instant::now();
        let mut guard = self.buckets.lock();

        // Periodic GC every 60s or when > 4096 keys so limiter never grows unbounded
        {
            let mut gc_guard = self.last_gc.lock();
            if guard.len() > 4096 || now.duration_since(*gc_guard) > Duration::from_secs(60) {
                guard.retain(|_, (_, started)| now.duration_since(*started) < Duration::from_secs(300));
                *gc_guard = now;
            }
        }

        let entry = guard.entry(key.to_string()).or_insert((0, now));
        if now.duration_since(entry.1) >= window {
            *entry = (1, now);
            return Ok(());
        }
        if entry.0 >= max_requests {
            return Err(ApiError::rate_limited(
                "Bạn thao tác quá nhanh, vui lòng thử lại sau giây lát.",
            ));
        }
        entry.0 += 1;
        Ok(())
    }
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new()
    }
}

pub fn validate_username(username: &str) -> Result<String, ApiError> {
    let trimmed = username.trim();
    if trimmed.len() < 3 || trimmed.len() > 28 {
        return Err(ApiError::bad_request("Tên người dùng phải từ 3 đến 28 ký tự."));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-')
    {
        return Err(ApiError::bad_request(
            "Tên người dùng chỉ được chứa chữ cái không dấu, chữ số và ký tự '_', '.', '-'.",
        ));
    }
    Ok(trimmed.to_string())
}

pub fn validate_email(email: &str) -> Result<String, ApiError> {
    let trimmed = email.trim().to_lowercase();
    if trimmed.len() < 5 || trimmed.len() > 128 || !trimmed.contains('@') || !trimmed.contains('.')
    {
        return Err(ApiError::bad_request("Địa chỉ email không hợp lệ."));
    }
    Ok(trimmed)
}

pub fn validate_password(password: &str) -> Result<(), ApiError> {
    if password.chars().count() < 8 || password.len() > 128 {
        return Err(ApiError::bad_request("Mật khẩu phải từ 8 đến 128 ký tự."));
    }
    Ok(())
}

pub fn sanitize_filename(raw: &str) -> String {
    let base = raw
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("attachment.bin")
        .trim();
    let cleaned: String = base
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
        .take(120)
        .collect();
    if cleaned.is_empty() {
        "attachment.bin".into()
    } else {
        cleaned
    }
}
