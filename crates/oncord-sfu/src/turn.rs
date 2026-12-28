use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use hmac::{Hmac, Mac};
use oncord_protocol::{IceServerConfig, RtcSessionConfig};
use sha1::Sha1;
use std::time::{SystemTime, UNIX_EPOCH};

type HmacSha1 = Hmac<Sha1>;

#[derive(Debug, Clone)]
pub struct IceInfraConfig {
    pub stun_urls: Vec<String>,
    pub turn_urls: Vec<String>,
    pub turn_shared_secret: Option<String>,
    pub credential_ttl_secs: u64,
}

impl Default for IceInfraConfig {
    fn default() -> Self {
        Self {
            stun_urls: vec!["stun:stun.cloudflare.com:3478".into()],
            turn_urls: Vec::new(),
            turn_shared_secret: None,
            credential_ttl_secs: 3600 * 12,
        }
    }
}

/// Generates time-limited ephemeral TURN credentials compatible with `coturn --use-auth-secret` (RFC 5389/5766 REST API).
/// Never exposes the static TURN shared secret to any frontend or client binary.
pub fn build_client_rtc_config(cfg: &IceInfraConfig, user_id: &str) -> RtcSessionConfig {
    let mut ice_servers = Vec::new();
    if !cfg.stun_urls.is_empty() {
        ice_servers.push(IceServerConfig {
            urls: cfg.stun_urls.clone(),
            username: None,
            credential: None,
        });
    }

    if !cfg.turn_urls.is_empty() {
        if let Some(secret) = &cfg.turn_shared_secret {
            let expiry = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
                + cfg.credential_ttl_secs;
            let username = format!("{expiry}:{user_id}");
            if let Ok(mut mac) = HmacSha1::new_from_slice(secret.as_bytes()) {
                mac.update(username.as_bytes());
                let credential = BASE64.encode(mac.finalize().into_bytes());
                ice_servers.push(IceServerConfig {
                    urls: cfg.turn_urls.clone(),
                    username: Some(username),
                    credential: Some(credential),
                });
            }
        }
    }

    RtcSessionConfig {
        ice_servers,
        sfu_enabled: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_ephemeral_coturn_hmac_credentials_without_leaking_secret() {
        let cfg = IceInfraConfig {
            stun_urls: vec!["stun:turn.example.com:3478".into()],
            turn_urls: vec![
                "turn:turn.example.com:3478?transport=udp".into(),
                "turns:turn.example.com:5349?transport=tcp".into(),
            ],
            turn_shared_secret: Some("super-secret-coturn-key".into()),
            credential_ttl_secs: 3600,
        };
        let rtc = build_client_rtc_config(&cfg, "01JUSER123");
        assert_eq!(rtc.ice_servers.len(), 2);
        let turn = &rtc.ice_servers[1];
        let uname = turn.username.as_ref().unwrap();
        let cred = turn.credential.as_ref().unwrap();
        assert!(uname.ends_with(":01JUSER123"));
        assert!(!cred.contains("super-secret"));
        assert!(cred.len() >= 24);
    }
}
