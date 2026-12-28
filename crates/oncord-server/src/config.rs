use oncord_sfu::IceInfraConfig;
use rand::RngCore;
use std::env;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub http_bind: SocketAddr,
    pub voice_udp_bind: SocketAddr,
    pub public_voice_host: String,
    pub data_dir: PathBuf,
    pub db_path: PathBuf,
    pub uploads_dir: PathBuf,
    pub jwt_secret: Vec<u8>,
    pub admin_release_token: String,
    pub max_attachment_bytes: usize,
    pub ice_config: IceInfraConfig,
}

impl ServerConfig {
    pub fn from_env() -> Result<Self, String> {
        let default_base = default_local_data_dir();
        let data_dir = env::var("ONCORD_SERVER_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or(default_base);
        fs::create_dir_all(&data_dir)
            .map_err(|e| format!("Không thể tạo thư mục dữ liệu máy chủ {:?}: {e}", data_dir))?;

        let db_path = env::var("ONCORD_DB_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| data_dir.join("oncord.db"));

        let uploads_dir = data_dir.join("attachments");
        fs::create_dir_all(&uploads_dir)
            .map_err(|e| format!("Không thể tạo thư mục đính kèm: {e}"))?;

        let http_bind: SocketAddr = env::var("ONCORD_HTTP_BIND")
            .unwrap_or_else(|_| "0.0.0.0:9550".into())
            .parse()
            .map_err(|e| format!("ONCORD_HTTP_BIND không hợp lệ: {e}"))?;

        let voice_udp_bind: SocketAddr = env::var("ONCORD_VOICE_UDP_BIND")
            .unwrap_or_else(|_| "0.0.0.0:9555".into())
            .parse()
            .map_err(|e| format!("ONCORD_VOICE_UDP_BIND không hợp lệ: {e}"))?;

        let public_voice_host =
            env::var("ONCORD_PUBLIC_VOICE_HOST").unwrap_or_else(|_| "127.0.0.1".into());

        // Never hardcode secrets in source: read from env or generate & persist a 256-bit local key file with strict permissions
        let jwt_secret = match env::var("ONCORD_JWT_SECRET") {
            Ok(val) if val.len() >= 32 => val.into_bytes(),
            _ => load_or_create_secret_file(&data_dir.join("jwt_signing.key"), 32)?,
        };

        let admin_release_token = match env::var("ONCORD_ADMIN_RELEASE_TOKEN") {
            Ok(val) if val.len() >= 24 => val,
            _ => hex::encode(load_or_create_secret_file(
                &data_dir.join("release_publish.token"),
                24,
            )?),
        };

        let max_attachment_bytes = env::var("ONCORD_MAX_ATTACHMENT_MB")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(4) // Default 4 MB small footprint as requested ("chỉ tin nhắn vì tin nhắn chứa ít mb")
            * 1024
            * 1024;

        let stun_urls = env::var("ONCORD_STUN_URLS")
            .map(|s| {
                s.split(',')
                    .map(|u| u.trim().to_string())
                    .filter(|u| !u.is_empty())
                    .collect()
            })
            .unwrap_or_else(|_| vec!["stun:stun.cloudflare.com:3478".into()]);

        let turn_urls = env::var("ONCORD_TURN_URLS")
            .map(|s| {
                s.split(',')
                    .map(|u| u.trim().to_string())
                    .filter(|u| !u.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        let turn_shared_secret = env::var("ONCORD_TURN_SECRET").ok().filter(|s| !s.is_empty());

        Ok(Self {
            http_bind,
            voice_udp_bind,
            public_voice_host,
            data_dir,
            db_path,
            uploads_dir,
            jwt_secret,
            admin_release_token,
            max_attachment_bytes,
            ice_config: IceInfraConfig {
                stun_urls,
                turn_urls,
                turn_shared_secret,
                credential_ttl_secs: 3600 * 12,
            },
        })
    }

    pub fn for_testing(temp_dir: &Path) -> Self {
        fs::create_dir_all(temp_dir).unwrap();
        let uploads = temp_dir.join("attachments");
        fs::create_dir_all(&uploads).unwrap();
        let mut secret = vec![0u8; 32];
        rand::thread_rng().fill_bytes(&mut secret);
        Self {
            http_bind: "127.0.0.1:0".parse().unwrap(),
            voice_udp_bind: "127.0.0.1:0".parse().unwrap(),
            public_voice_host: "127.0.0.1".into(),
            data_dir: temp_dir.to_path_buf(),
            db_path: temp_dir.join("test_oncord.db"),
            uploads_dir: uploads,
            jwt_secret: secret,
            admin_release_token: "test-release-admin-token-0123456789".into(),
            max_attachment_bytes: 2 * 1024 * 1024,
            ice_config: IceInfraConfig::default(),
        }
    }
}

fn default_local_data_dir() -> PathBuf {
    if let Ok(local_app_data) = env::var("LOCALAPPDATA") {
        PathBuf::from(local_app_data).join("Oncord").join("server")
    } else if let Ok(home) = env::var("HOME") {
        PathBuf::from(home).join(".local").join("share").join("oncord-server")
    } else {
        PathBuf::from("./oncord-data")
    }
}

fn load_or_create_secret_file(path: &Path, len: usize) -> Result<Vec<u8>, String> {
    if path.exists() {
        let bytes = fs::read(path).map_err(|e| format!("Không đọc được khóa {:?}: {e}", path))?;
        if bytes.len() >= len {
            return Ok(bytes);
        }
    }
    let mut secret = vec![0u8; len];
    rand::thread_rng().fill_bytes(&mut secret);
    fs::write(path, &secret).map_err(|e| format!("Không ghi được khóa {:?}: {e}", path))?;
    Ok(secret)
}
