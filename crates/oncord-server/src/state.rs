use crate::config::ServerConfig;
use crate::db::Database;
use crate::security::RateLimiter;
use oncord_protocol::{PresenceStatus, ServerWsEvent, VoiceParticipantState};
use oncord_sfu::{VideoWebrtcSfu, VoiceUdpSfu};
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};
use std::time::Instant;
use tokio::sync::mpsc;

/// Bounded per-client WebSocket sender (capacity 256 messages) preventing slow-consumer OOM!
pub type ClientTx = mpsc::Sender<ServerWsEvent>;

#[derive(Debug, Clone)]
pub struct LivePresenceEntry {
    pub status: PresenceStatus,
    pub custom_status: Option<String>,
    pub active_voice_channel_id: Option<String>,
    pub connection_count: usize,
}

pub struct AppState {
    pub config: ServerConfig,
    pub db: Database,
    pub rate_limiter: RateLimiter,
    pub voice_sfu: VoiceUdpSfu,
    pub video_sfu: VideoWebrtcSfu,
    pub started_at: Instant,
    /// `user_id -> (conn_id -> bounded sender)`
    pub connections: RwLock<HashMap<String, HashMap<String, ClientTx>>>,
    /// Live in-memory presence registry (never relies solely on stale DB values!).
    pub presence: RwLock<HashMap<String, LivePresenceEntry>>,
    /// `channel_id -> (user_id -> VoiceParticipantState)`
    pub voice_rooms: RwLock<HashMap<String, HashMap<String, VoiceParticipantState>>>,
    pub ws_messages_processed: AtomicU64,
    pub server_errors_count: AtomicU64,
}

impl AppState {
    pub async fn new(config: ServerConfig) -> Result<Arc<Self>, String> {
        let db = Database::open_and_migrate(&config.db_path)?;
        let voice_sfu = VoiceUdpSfu::bind(config.voice_udp_bind).await?;
        let video_sfu = VideoWebrtcSfu::new(config.ice_config.stun_urls.clone());

        Ok(Arc::new(Self {
            config,
            db,
            rate_limiter: RateLimiter::new(),
            voice_sfu,
            video_sfu,
            started_at: Instant::now(),
            connections: RwLock::new(HashMap::new()),
            presence: RwLock::new(HashMap::new()),
            voice_rooms: RwLock::new(HashMap::new()),
            ws_messages_processed: AtomicU64::new(0),
            server_errors_count: AtomicU64::new(0),
        }))
    }

    pub fn online_user_count(&self) -> usize {
        self.connections.read().len()
    }

    pub fn get_live_presence(&self, user_id: &str) -> (PresenceStatus, Option<String>) {
        if let Some(p) = self.presence.read().get(user_id) {
            if p.connection_count > 0 {
                return (p.status, p.active_voice_channel_id.clone());
            }
        }
        (PresenceStatus::Offline, None)
    }

    /// Sends an event to a specific user across all their active devices/tabs without blocking.
    pub fn send_to_user(&self, user_id: &str, event: &ServerWsEvent) {
        if let Some(conns) = self.connections.read().get(user_id) {
            for tx in conns.values() {
                let _ = tx.try_send(event.clone());
            }
        }
    }

    /// Sends an event to a set of user IDs (deduplicated).
    pub fn send_to_users<'a, I>(&self, user_ids: I, event: &ServerWsEvent)
    where
        I: IntoIterator<Item = &'a str>,
    {
        let unique: HashSet<&str> = user_ids.into_iter().collect();
        let guard = self.connections.read();
        for uid in unique {
            if let Some(conns) = guard.get(uid) {
                for tx in conns.values() {
                    let _ = tx.try_send(event.clone());
                }
            }
        }
    }

    /// Broadcasts a system-wide event (such as `SystemUpdateAvailable`) to every connected user!
    pub fn broadcast_all(&self, event: &ServerWsEvent) {
        let guard = self.connections.read();
        for conns in guard.values() {
            for tx in conns.values() {
                let _ = tx.try_send(event.clone());
            }
        }
    }

    /// Broadcasts an event to all members of a guild who are currently online.
    pub fn broadcast_guild(&self, guild_id: &str, event: &ServerWsEvent) {
        let member_ids: Vec<String> = self
            .db
            .with_read(|conn| {
                let mut stmt = conn
                    .prepare_cached("SELECT user_id FROM guild_members WHERE guild_id = ?1")
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map([guild_id], |r| r.get::<_, String>(0))
                    .map_err(|e| e.to_string())?;
                Ok(rows.flatten().collect())
            })
            .unwrap_or_default();

        let refs: Vec<&str> = member_ids.iter().map(String::as_str).collect();
        self.send_to_users(refs, event);
    }

    /// Broadcasts an event to all users permitted to view `channel_id` (handles both Guild channels with RBAC and DM channels!).
    pub fn broadcast_channel(&self, channel_id: &str, event: &ServerWsEvent) {
        let recipients = crate::rbac::list_channel_permitted_viewers(&self.db, channel_id)
            .unwrap_or_default();
        let refs: Vec<&str> = recipients.iter().map(String::as_str).collect();
        self.send_to_users(refs, event);
    }

    pub fn record_error(&self) {
        self.server_errors_count.fetch_add(1, Ordering::Relaxed);
    }
}
