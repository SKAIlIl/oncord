#![allow(deprecated)]
//! Oncord Zero-Config P2P NAT-Traversal Media Mesh (`oncord-p2p`).
//!
//! Eliminates Radmin VPN, port forwarding, and manual IP/code entry:
//! - Uses **Iroh** (QUIC + STUN + UPnP + simultaneous UDP hole punching + free global relay fallback).
//! - Transmits **20 ms Opus Voice packets** over QUIC Unreliable Datagrams (with stream fallback) for < 30 ms latency.
//! - Transmits **Screen-Share (480p..4K) & Camera Video frames** over bounded-inflight QUIC unidirectional streams
//!   so frames NEVER suffer WebRTC ICE black-screen failures across Symmetric NAT / CGNAT!
//! - Stores an explicit `tokio::runtime::Handle` (`rt`) so every public method (`sync_room_peers`,
//!   `broadcast_voice_opus`, `broadcast_video_frame`, `leave_room`) is 100% safe to invoke from ANY OS thread
//!   (Win32 GUI thread, dedicated audio DSP thread, or Tokio worker) without ever panicking!

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use bytes::Bytes;
use iroh::{
    base::key::SecretKey,
    net::{endpoint::Connection, Endpoint, NodeAddr, NodeId},
};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::mpsc;

pub const ONCORD_MEDIA_ALPN: &[u8] = b"oncord/media/v3";

const FRAME_VOICE_OPUS: u8 = 0x01;
const FRAME_VIDEO_IMAGE: u8 = 0x02;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IncomingP2pVoicePacket {
    pub ssrc: u32,
    pub seq: u32,
    pub opus_data: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IncomingP2pVideoFrame {
    pub user_id: String,
    /// `"camera"` or `"screen"`
    pub source: String,
    pub width: u16,
    pub height: u16,
    /// Data URL (`data:image/webp;base64,...`) ready for immediate zero-black-screen rendering
    pub data_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoomPeerDescriptor {
    pub user_id: String,
    pub p2p_node_addr: String,
}

struct PeerLink {
    conn: Connection,
    inflight_video: Arc<AtomicUsize>,
}

struct DialSlotGuard {
    dialing: Arc<RwLock<HashSet<NodeId>>>,
    node_id: NodeId,
}

impl Drop for DialSlotGuard {
    fn drop(&mut self) {
        self.dialing.write().remove(&self.node_id);
    }
}

#[derive(Clone)]
pub struct OncordP2pMesh {
    rt: Handle,
    endpoint: Endpoint,
    active_peers: Arc<RwLock<HashMap<NodeId, PeerLink>>>,
    dialing_nodes: Arc<RwLock<HashSet<NodeId>>>,
    desired_room_nodes: Arc<RwLock<HashSet<NodeId>>>,
    muted_video_users: Arc<RwLock<HashSet<String>>>,
    voice_in_tx: mpsc::UnboundedSender<IncomingP2pVoicePacket>,
    video_in_tx: mpsc::UnboundedSender<IncomingP2pVideoFrame>,
}

impl OncordP2pMesh {
    /// Initializes a persistent Iroh P2P node with automatic NAT hole-punching and global relay fallback.
    pub async fn bind_persistent(
        secret_key_path: &Path,
        voice_in_tx: mpsc::UnboundedSender<IncomingP2pVoicePacket>,
        video_in_tx: mpsc::UnboundedSender<IncomingP2pVideoFrame>,
    ) -> Result<Self, String> {
        let rt = Handle::try_current()
            .map_err(|e| format!("Không tìm thấy Tokio runtime cho Iroh P2P: {e}"))?;
        let secret_key = load_or_create_secret_key(secret_key_path)?;

        let endpoint = Endpoint::builder()
            .secret_key(secret_key)
            .alpns(vec![ONCORD_MEDIA_ALPN.to_vec()])
            .bind()
            .await
            .map_err(|e| format!("Không thể khởi tạo mạng P2P Iroh: {e}"))?;

        let mesh = Self {
            rt,
            endpoint,
            active_peers: Arc::new(RwLock::new(HashMap::new())),
            dialing_nodes: Arc::new(RwLock::new(HashSet::new())),
            desired_room_nodes: Arc::new(RwLock::new(HashSet::new())),
            muted_video_users: Arc::new(RwLock::new(HashSet::new())),
            voice_in_tx,
            video_in_tx,
        };

        mesh.spawn_accept_loop();
        Ok(mesh)
    }

    pub fn node_id_string(&self) -> String {
        self.endpoint.node_id().to_string()
    }

    pub fn connected_peer_count(&self) -> usize {
        self.active_peers
            .read()
            .values()
            .filter(|l| l.conn.close_reason().is_none())
            .count()
    }

    /// Returns JSON-encoded `NodeAddr` (`node_id` + `relay_url` + direct UDP candidates)
    /// so peers across any ISP / 4G / Wi-Fi router can dial directly or via Iroh's APAC relay.
    pub async fn local_node_addr_json(&self) -> Result<String, String> {
        for _ in 0..12 {
            if self.endpoint.home_relay().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        let addr = self
            .endpoint
            .node_addr()
            .await
            .map_err(|e| format!("Lỗi đọc NodeAddr: {e}"))?;
        serde_json::to_string(&addr).map_err(|e| e.to_string())
    }

    fn is_peer_alive(&self, nid: &NodeId) -> bool {
        self.active_peers
            .read()
            .get(nid)
            .map(|l| l.conn.close_reason().is_none())
            .unwrap_or(false)
    }

    /// Synchronizes P2P connections with the exact list of participants currently in the active Voice/DM Call room.
    /// Safe to invoke from ANY thread (Win32 main UI thread, Tauri worker, or plain OS thread).
    pub fn sync_room_peers(&self, peers: Vec<RoomPeerDescriptor>) {
        let local_id = self.endpoint.node_id();
        let mut target_addrs: Vec<NodeAddr> = Vec::new();
        let mut desired_set = HashSet::new();

        for p in peers {
            if let Ok(addr) = serde_json::from_str::<NodeAddr>(&p.p2p_node_addr) {
                if addr.node_id != local_id {
                    if desired_set.insert(addr.node_id) {
                        target_addrs.push(addr);
                    }
                }
            }
        }

        // Disconnect peers who left the voice room & prune any closed connections
        {
            *self.desired_room_nodes.write() = desired_set.clone();
            let mut guard = self.active_peers.write();
            guard.retain(|nid, link| {
                let in_room = desired_set.contains(nid);
                if !in_room {
                    link.conn.close(0u32.into(), b"left-room");
                    return false;
                }
                link.conn.close_reason().is_none()
            });
        }

        // Dial any missing room peer automatically on our stored Tokio runtime handle (`self.rt.spawn`)
        for addr in target_addrs {
            if self.is_peer_alive(&addr.node_id) {
                continue;
            }
            if !self.dialing_nodes.write().insert(addr.node_id) {
                // Already dialing this peer; avoid duplicate concurrent dials on repeated WS state updates!
                continue;
            }

            let mesh_clone = self.clone();
            let dialing_map = Arc::clone(&self.dialing_nodes);
            let target_id = addr.node_id;
            let should_initiate_immediately = local_id.as_bytes() < target_id.as_bytes();

            self.rt.spawn(async move {
                let _slot_guard = DialSlotGuard {
                    dialing: dialing_map,
                    node_id: target_id,
                };

                if !should_initiate_immediately {
                    // Give the lower-NodeId peer 2.2s to complete NAT hole-punch / APAC relay dial first
                    tokio::time::sleep(Duration::from_millis(2200)).await;
                    if mesh_clone.is_peer_alive(&target_id) {
                        return;
                    }
                }

                if !mesh_clone.desired_room_nodes.read().contains(&target_id) {
                    return;
                }

                match mesh_clone
                    .endpoint
                    .connect(addr.clone(), ONCORD_MEDIA_ALPN)
                    .await
                {
                    Ok(conn) => {
                        mesh_clone.register_connection(target_id, conn);
                    }
                    Err(e) => {
                        tracing::warn!(
                            peer = %target_id,
                            "Kết nối Iroh P2P lần 1 chưa thông ({e}), thử lại sau 1.5s..."
                        );
                        tokio::time::sleep(Duration::from_millis(1500)).await;
                        if mesh_clone.desired_room_nodes.read().contains(&target_id)
                            && !mesh_clone.is_peer_alive(&target_id)
                        {
                            if let Ok(conn) = mesh_clone
                                .endpoint
                                .connect(addr.clone(), ONCORD_MEDIA_ALPN)
                                .await
                            {
                                mesh_clone.register_connection(target_id, conn);
                            }
                        }
                    }
                }
            });
        }
    }

    pub fn leave_room(&self) {
        self.desired_room_nodes.write().clear();
        self.dialing_nodes.write().clear();
        let mut guard = self.active_peers.write();
        for (_, link) in guard.drain() {
            link.conn.close(0u32.into(), b"leave");
        }
    }

    pub fn set_user_video_muted(&self, target_user_id: String, muted: bool) {
        let mut guard = self.muted_video_users.write();
        if muted {
            guard.insert(target_user_id);
        } else {
            guard.remove(&target_user_id);
        }
    }

    /// Broadcasts a 20 ms compressed Opus voice packet to all room peers with zero head-of-line blocking.
    /// Safe to invoke from dedicated real-time audio threads without a Tokio context!
    pub fn broadcast_voice_opus(&self, ssrc: u32, seq: u32, opus_bytes: &[u8]) {
        let mut pkt = Vec::with_capacity(9 + opus_bytes.len());
        pkt.push(FRAME_VOICE_OPUS);
        pkt.extend_from_slice(&ssrc.to_be_bytes());
        pkt.extend_from_slice(&seq.to_be_bytes());
        pkt.extend_from_slice(opus_bytes);
        let shared = Bytes::from(pkt);

        let conns: Vec<Connection> = self
            .active_peers
            .read()
            .values()
            .filter(|l| l.conn.close_reason().is_none())
            .map(|l| l.conn.clone())
            .collect();

        for conn in conns {
            if conn.max_datagram_size().is_some() {
                let _ = conn.send_datagram(shared.clone());
            } else {
                let payload = shared.clone();
                self.rt.spawn(async move {
                    if let Ok(mut send) = conn.open_uni().await {
                        let _ = send.write_all(&payload).await;
                        let _ = send.finish();
                    }
                });
            }
        }
    }

    /// Broadcasts a compressed Camera or Screen-Share frame (`image/webp` or `image/jpeg` data URL)
    /// over bounded-inflight QUIC unidirectional streams (max 2 frames in flight per viewer so voice NEVER lags!).
    /// Safe to invoke from ANY thread!
    pub fn broadcast_video_frame(
        &self,
        sender_user_id: &str,
        source: &str,
        width: u16,
        height: u16,
        data_url: &str,
    ) {
        let Some((prefix, b64_body)) = data_url.split_once(";base64,") else {
            return;
        };
        let mime = prefix.strip_prefix("data:").unwrap_or("image/webp");
        let Ok(raw_img) = BASE64.decode(b64_body) else {
            return;
        };
        if raw_img.is_empty() || raw_img.len() > 1_800_000 {
            return;
        }

        let src_byte: u8 = if source == "screen" { 2 } else { 1 };
        let uid_bytes = sender_user_id.as_bytes();
        let mime_bytes = mime.as_bytes();
        if uid_bytes.len() > 64 || mime_bytes.len() > 48 {
            return;
        }

        let mut wire = Vec::with_capacity(8 + uid_bytes.len() + mime_bytes.len() + raw_img.len());
        wire.push(FRAME_VIDEO_IMAGE);
        wire.push(src_byte);
        wire.extend_from_slice(&width.to_be_bytes());
        wire.extend_from_slice(&height.to_be_bytes());
        wire.push(uid_bytes.len() as u8);
        wire.extend_from_slice(uid_bytes);
        wire.push(mime_bytes.len() as u8);
        wire.extend_from_slice(mime_bytes);
        wire.extend_from_slice(&raw_img);
        let shared = Bytes::from(wire);

        let targets: Vec<(Connection, Arc<AtomicUsize>)> = self
            .active_peers
            .read()
            .values()
            .filter(|l| l.conn.close_reason().is_none())
            .map(|l| (l.conn.clone(), Arc::clone(&l.inflight_video)))
            .collect();

        for (conn, inflight) in targets {
            if inflight.load(Ordering::Relaxed) >= 2 {
                continue;
            }
            inflight.fetch_add(1, Ordering::Relaxed);
            let payload = shared.clone();
            self.rt.spawn(async move {
                if let Ok(mut send) = conn.open_uni().await {
                    let _ = tokio::time::timeout(Duration::from_secs(2), async {
                        let _ = send.write_all(&payload).await;
                        let _ = send.finish();
                    })
                    .await;
                }
                inflight.fetch_sub(1, Ordering::Relaxed);
            });
        }
    }

    fn spawn_accept_loop(&self) {
        let ep = self.endpoint.clone();
        let mesh = self.clone();
        let rt = self.rt.clone();
        self.rt.spawn(async move {
            while let Some(incoming) = ep.accept().await {
                let mesh_inner = mesh.clone();
                rt.spawn(async move {
                    if let Ok(conn) = incoming.await {
                        if let Ok(remote_id) = iroh::net::endpoint::get_remote_node_id(&conn) {
                            mesh_inner.register_connection(remote_id, conn);
                        }
                    }
                });
            }
        });
    }

    fn register_connection(&self, remote_id: NodeId, conn: Connection) {
        {
            let mut guard = self.active_peers.write();
            if let Some(existing) = guard.get(&remote_id) {
                if existing.conn.stable_id() == conn.stable_id() {
                    return;
                }
            }
            if let Some(prev) = guard.insert(
                remote_id,
                PeerLink {
                    conn: conn.clone(),
                    inflight_video: Arc::new(AtomicUsize::new(0)),
                },
            ) {
                if prev.conn.stable_id() != conn.stable_id() {
                    prev.conn.close(0u32.into(), b"replaced");
                }
            }
        }

        // 1. Reader for QUIC Voice Datagrams
        let conn_dgram = conn.clone();
        let voice_tx = self.voice_in_tx.clone();
        let peers_cleanup = Arc::clone(&self.active_peers);
        self.rt.spawn(async move {
            while let Ok(dgram) = conn_dgram.read_datagram().await {
                parse_and_dispatch_voice(&dgram, &voice_tx);
            }
            peers_cleanup
                .write()
                .retain(|_, l| l.conn.stable_id() != conn_dgram.stable_id());
        });

        // 2. Reader for QUIC Unidirectional Video / Screen-Share / Fallback-Voice Streams
        let conn_uni = conn;
        let voice_tx2 = self.voice_in_tx.clone();
        let video_tx = self.video_in_tx.clone();
        let muted_users = Arc::clone(&self.muted_video_users);
        let rt_uni = self.rt.clone();
        self.rt.spawn(async move {
            while let Ok(mut recv) = conn_uni.accept_uni().await {
                let v_tx = voice_tx2.clone();
                let vid_tx = video_tx.clone();
                let muted = Arc::clone(&muted_users);
                rt_uni.spawn(async move {
                    if let Ok(buf) = recv.read_to_end(2 * 1024 * 1024).await {
                        if buf.first() == Some(&FRAME_VOICE_OPUS) {
                            parse_and_dispatch_voice(&buf, &v_tx);
                        } else if buf.first() == Some(&FRAME_VIDEO_IMAGE) {
                            parse_and_dispatch_video(&buf, &muted, &vid_tx);
                        }
                    }
                });
            }
        });
    }
}

fn parse_and_dispatch_voice(
    buf: &[u8],
    tx: &mpsc::UnboundedSender<IncomingP2pVoicePacket>,
) {
    if buf.len() > 9 && buf[0] == FRAME_VOICE_OPUS {
        let ssrc = u32::from_be_bytes([buf[1], buf[2], buf[3], buf[4]]);
        let seq = u32::from_be_bytes([buf[5], buf[6], buf[7], buf[8]]);
        let _ = tx.send(IncomingP2pVoicePacket {
            ssrc,
            seq,
            opus_data: buf[9..].to_vec(),
        });
    }
}

fn parse_and_dispatch_video(
    buf: &[u8],
    muted_users: &RwLock<HashSet<String>>,
    tx: &mpsc::UnboundedSender<IncomingP2pVideoFrame>,
) {
    if buf.len() < 9 || buf[0] != FRAME_VIDEO_IMAGE {
        return;
    }
    let source = if buf[1] == 2 { "screen" } else { "camera" };
    let width = u16::from_be_bytes([buf[2], buf[3]]);
    let height = u16::from_be_bytes([buf[4], buf[5]]);
    let uid_len = buf[6] as usize;
    if buf.len() < 8 + uid_len {
        return;
    }
    let Ok(user_id) = std::str::from_utf8(&buf[7..7 + uid_len]) else {
        return;
    };
    if muted_users.read().contains(user_id) {
        return;
    }
    let mime_pos = 7 + uid_len;
    let mime_len = buf[mime_pos] as usize;
    let payload_pos = mime_pos + 1 + mime_len;
    if buf.len() <= payload_pos {
        return;
    }
    let mime = std::str::from_utf8(&buf[mime_pos + 1..payload_pos]).unwrap_or("image/webp");
    let b64 = BASE64.encode(&buf[payload_pos..]);
    let data_url = format!("data:{mime};base64,{b64}");

    let _ = tx.send(IncomingP2pVideoFrame {
        user_id: user_id.to_string(),
        source: source.to_string(),
        width,
        height,
        data_url,
    });
}

fn load_or_create_secret_key(path: &Path) -> Result<SecretKey, String> {
    if path.exists() {
        if let Ok(bytes) = std::fs::read(path) {
            if let Ok(arr) = <[u8; 32]>::try_from(bytes.as_slice()) {
                return Ok(SecretKey::from_bytes(&arr));
            }
        }
    }
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let key = SecretKey::generate();
    let _ = std::fs::write(path, key.to_bytes());
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn two_iroh_p2p_nodes_exchange_voice_opus_and_screen_share_frames_from_non_tokio_os_threads() {
        let dir = std::env::temp_dir().join("oncord_p2p_test_v031");
        let _ = std::fs::create_dir_all(&dir);
        let k1 = dir.join("peer_a.key");
        let k2 = dir.join("peer_b.key");
        let _ = std::fs::remove_file(&k1);
        let _ = std::fs::remove_file(&k2);

        let (v1_tx, _v1_rx) = mpsc::unbounded_channel();
        let (vid1_tx, _vid1_rx) = mpsc::unbounded_channel();
        let (v2_tx, mut v2_rx) = mpsc::unbounded_channel();
        let (vid2_tx, mut vid2_rx) = mpsc::unbounded_channel();

        let node_a = OncordP2pMesh::bind_persistent(&k1, v1_tx, vid1_tx)
            .await
            .expect("bind node A");
        let node_b = OncordP2pMesh::bind_persistent(&k2, v2_tx, vid2_tx)
            .await
            .expect("bind node B");

        let addr_a = node_a.local_node_addr_json().await.unwrap();
        let addr_b = node_b.local_node_addr_json().await.unwrap();

        // Simulate Tauri Win32 GUI thread (NO Tokio runtime entered!) calling sync_room_peers when 2 users join!
        let na_gui = node_a.clone();
        let nb_gui = node_b.clone();
        std::thread::spawn(move || {
            // Multiple rapid sync_room_peers calls (just like live WebSocket voice_room_state updates)
            for _ in 0..3 {
                na_gui.sync_room_peers(vec![RoomPeerDescriptor {
                    user_id: "user_b".into(),
                    p2p_node_addr: addr_b.clone(),
                }]);
                nb_gui.sync_room_peers(vec![RoomPeerDescriptor {
                    user_id: "user_a".into(),
                    p2p_node_addr: addr_a.clone(),
                }]);
            }
        })
        .join()
        .expect("Win32 non-Tokio thread MUST NOT panic in sync_room_peers!");

        // Wait for automatic Iroh QUIC link establishment
        for _ in 0..45 {
            if node_a.connected_peer_count() >= 1 && node_b.connected_peer_count() >= 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(node_a.connected_peer_count() >= 1);

        // Simulate non-Tokio audio & UI threads broadcasting Opus voice and 1080p Screen-Share frames
        let na_media = node_a.clone();
        let sample_webp =
            "data:image/webp;base64,UklGRh4AAABXRUJQVlA4TBEAAAAvAAAAAAfQ//73v/+BiOh/AAA=";
        std::thread::spawn(move || {
            na_media.broadcast_voice_opus(777, 1, b"opus-voice-payload");
            na_media.broadcast_video_frame("user_a", "screen", 1920, 1080, sample_webp);
        })
        .join()
        .expect("Non-Tokio audio/UI thread MUST NOT panic during voice/video broadcast!");

        let rx_voice = tokio::time::timeout(Duration::from_secs(3), v2_rx.recv())
            .await
            .expect("voice timeout")
            .expect("voice pkt");
        assert_eq!(rx_voice.ssrc, 777);
        assert_eq!(rx_voice.opus_data, b"opus-voice-payload");

        let rx_vid = tokio::time::timeout(Duration::from_secs(3), vid2_rx.recv())
            .await
            .expect("video timeout")
            .expect("video frame");
        assert_eq!(rx_vid.user_id, "user_a");
        assert_eq!(rx_vid.source, "screen");
        assert_eq!(rx_vid.width, 1920);
        assert_eq!(rx_vid.height, 1080);
        assert_eq!(rx_vid.data_url, sample_webp);

        node_a.leave_room();
        node_b.leave_room();
    }
}
