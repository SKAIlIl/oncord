use oncord_audio::transport::{
    decrypt_voice_packet, encrypt_voice_packet, VoicePacketHeader, PKT_AUDIO_OPUS, PKT_PING,
    PKT_PONG,
};
use parking_lot::RwLock;
use rand::RngCore;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{
    atomic::{AtomicU32, AtomicU64, Ordering},
    Arc,
};
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;

#[derive(Debug)]
struct VoicePeerEntry {
    user_id: String,
    channel_id: String,
    ssrc: u32,
    session_key: [u8; 32],
    udp_addr: Option<SocketAddr>,
    can_speak: bool,
    server_mute: bool,
    self_deaf: bool,
    highest_seq: u32,
    last_seen: Instant,
    packets_forwarded: u64,
}

#[derive(Clone)]
pub struct VoiceUdpSfu {
    peers_by_ssrc: Arc<RwLock<HashMap<u32, VoicePeerEntry>>>,
    ssrc_by_user: Arc<RwLock<HashMap<String, u32>>>,
    next_ssrc: Arc<AtomicU32>,
    total_packets_routed: Arc<AtomicU64>,
    bound_addr: SocketAddr,
}

#[derive(Debug, Clone)]
pub struct VoiceSessionTicket {
    pub ssrc: u32,
    pub session_key: [u8; 32],
    pub udp_port: u16,
}

impl VoiceUdpSfu {
    pub async fn bind(bind_addr: SocketAddr) -> Result<Self, String> {
        let sock = Arc::new(
            UdpSocket::bind(bind_addr)
                .await
                .map_err(|e| format!("Không thể bind UDP Voice SFU tại {bind_addr}: {e}"))?,
        );
        let local_addr = sock
            .local_addr()
            .map_err(|e| format!("Không lấy được địa chỉ Voice SFU: {e}"))?;

        let sfu = Self {
            peers_by_ssrc: Arc::new(RwLock::new(HashMap::new())),
            ssrc_by_user: Arc::new(RwLock::new(HashMap::new())),
            next_ssrc: Arc::new(AtomicU32::new(10_000)),
            total_packets_routed: Arc::new(AtomicU64::new(0)),
            bound_addr: local_addr,
        };

        sfu.spawn_router_loop(sock);
        sfu.spawn_reaper_loop();
        Ok(sfu)
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.bound_addr
    }

    pub fn active_peer_count(&self) -> usize {
        self.peers_by_ssrc.read().len()
    }

    pub fn total_packets_routed(&self) -> u64 {
        self.total_packets_routed.load(Ordering::Relaxed)
    }

    /// Registers or moves a participant into a voice room with a fresh 256-bit AEAD session key.
    pub fn register_participant(
        &self,
        user_id: String,
        channel_id: String,
        can_speak: bool,
        self_deaf: bool,
    ) -> VoiceSessionTicket {
        self.remove_participant(&user_id);

        let ssrc = self.next_ssrc.fetch_add(1, Ordering::Relaxed);
        let mut session_key = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut session_key);

        let entry = VoicePeerEntry {
            user_id: user_id.clone(),
            channel_id,
            ssrc,
            session_key,
            udp_addr: None,
            can_speak,
            server_mute: false,
            self_deaf,
            highest_seq: 0,
            last_seen: Instant::now(),
            packets_forwarded: 0,
        };

        self.peers_by_ssrc.write().insert(ssrc, entry);
        self.ssrc_by_user.write().insert(user_id, ssrc);

        VoiceSessionTicket {
            ssrc,
            session_key,
            udp_port: self.bound_addr.port(),
        }
    }

    pub fn update_participant_flags(
        &self,
        user_id: &str,
        self_deaf: Option<bool>,
        server_mute: Option<bool>,
        can_speak: Option<bool>,
    ) {
        let ssrc = self.ssrc_by_user.read().get(user_id).copied();
        if let Some(ssrc) = ssrc {
            if let Some(peer) = self.peers_by_ssrc.write().get_mut(&ssrc) {
                if let Some(d) = self_deaf {
                    peer.self_deaf = d;
                }
                if let Some(m) = server_mute {
                    peer.server_mute = m;
                }
                if let Some(s) = can_speak {
                    peer.can_speak = s;
                }
            }
        }
    }

    pub fn remove_participant(&self, user_id: &str) {
        if let Some(ssrc) = self.ssrc_by_user.write().remove(user_id) {
            self.peers_by_ssrc.write().remove(&ssrc);
        }
    }

    fn spawn_router_loop(&self, sock: Arc<UdpSocket>) {
        let peers = Arc::clone(&self.peers_by_ssrc);
        let routed_counter = Arc::clone(&self.total_packets_routed);

        tokio::spawn(async move {
            let mut buf = [0u8; 1500];
            while let Ok((len, src_addr)) = sock.recv_from(&mut buf).await {
                let datagram = &buf[..len];
                let Some(hdr) = VoicePacketHeader::decode(datagram) else {
                    continue;
                };

                // 1. Lookup sender key and verify state
                let sender_ctx = {
                    let guard = peers.read();
                    guard.get(&hdr.ssrc).map(|p| {
                        (
                            p.session_key,
                            p.channel_id.clone(),
                            p.can_speak && !p.server_mute,
                            p.highest_seq,
                        )
                    })
                };

                let Some((sender_key, channel_id, allowed_to_speak, highest_seq)) = sender_ctx
                else {
                    continue;
                };

                // Authenticate & decrypt with sender's 256-bit ChaCha20-Poly1305 key
                let Ok((verified_hdr, opus_plaintext)) = decrypt_voice_packet(&sender_key, datagram)
                else {
                    continue;
                };

                // Update NAT UDP endpoint & replay tracking
                {
                    let mut guard = peers.write();
                    if let Some(p) = guard.get_mut(&hdr.ssrc) {
                        if verified_hdr.seq <= highest_seq
                            && highest_seq.wrapping_sub(verified_hdr.seq) < 10_000
                            && verified_hdr.pkt_type == PKT_AUDIO_OPUS
                        {
                            // Replay or duplicate old packet — drop
                            continue;
                        }
                        if verified_hdr.seq > p.highest_seq {
                            p.highest_seq = verified_hdr.seq;
                        }
                        p.udp_addr = Some(src_addr);
                        p.last_seen = Instant::now();
                        p.packets_forwarded += 1;
                    }
                }

                match verified_hdr.pkt_type {
                    PKT_PING => {
                        let pong_hdr = VoicePacketHeader {
                            pkt_type: PKT_PONG,
                            flags: 0,
                            ssrc: verified_hdr.ssrc,
                            seq: verified_hdr.seq,
                            timestamp: verified_hdr.timestamp,
                        };
                        if let Ok(reply) =
                            encrypt_voice_packet(&sender_key, &pong_hdr, &opus_plaintext)
                        {
                            let _ = sock.send_to(&reply, src_addr).await;
                        }
                    }
                    PKT_AUDIO_OPUS if allowed_to_speak => {
                        // Collect target listeners in the exact same voice channel who aren't deafened
                        let targets: Vec<(SocketAddr, [u8; 32])> = {
                            let guard = peers.read();
                            guard
                                .values()
                                .filter(|p| {
                                    p.ssrc != verified_hdr.ssrc
                                        && p.channel_id == channel_id
                                        && !p.self_deaf
                                })
                                .filter_map(|p| p.udp_addr.map(|addr| (addr, p.session_key)))
                                .collect()
                        };

                        for (dst_addr, dst_key) in targets {
                            if let Ok(re_encrypted) =
                                encrypt_voice_packet(&dst_key, &verified_hdr, &opus_plaintext)
                            {
                                if sock.send_to(&re_encrypted, dst_addr).await.is_ok() {
                                    routed_counter.fetch_add(1, Ordering::Relaxed);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        });
    }

    /// Reaps ghost peers who haven't sent any packet/heartbeat for > 45 seconds so memory never leaks.
    fn spawn_reaper_loop(&self) {
        let peers = Arc::clone(&self.peers_by_ssrc);
        let users = Arc::clone(&self.ssrc_by_user);

        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(15));
            loop {
                interval.tick().await;
                let now = Instant::now();
                let stale: Vec<(u32, String)> = {
                    let guard = peers.read();
                    guard
                        .values()
                        .filter(|p| now.duration_since(p.last_seen) > Duration::from_secs(45))
                        .map(|p| (p.ssrc, p.user_id.clone()))
                        .collect()
                };
                if !stale.is_empty() {
                    let mut p_guard = peers.write();
                    let mut u_guard = users.write();
                    for (ssrc, uid) in stale {
                        p_guard.remove(&ssrc);
                        u_guard.remove(&uid);
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn voice_sfu_authenticates_decrypts_and_selectively_forwards_opus_packets() {
        let sfu = VoiceUdpSfu::bind("127.0.0.1:0".parse().unwrap())
            .await
            .expect("bind sfu");
        let sfu_addr = sfu.local_addr();

        let t_alice = sfu.register_participant("alice".into(), "room1".into(), true, false);
        let t_bob = sfu.register_participant("bob".into(), "room1".into(), true, false);
        let t_charlie_deaf =
            sfu.register_participant("charlie".into(), "room1".into(), true, true);

        let sock_alice = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let sock_bob = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let sock_charlie = UdpSocket::bind("127.0.0.1:0").await.unwrap();

        // Bob & Charlie send initial hole-punch PING so SFU registers their UDP sockets
        for (sock, ticket) in [(&sock_bob, &t_bob), (&sock_charlie, &t_charlie_deaf)] {
            let ping = VoicePacketHeader {
                pkt_type: PKT_PING,
                flags: 0,
                ssrc: ticket.ssrc,
                seq: 1,
                timestamp: 0,
            };
            let pkt = encrypt_voice_packet(&ticket.session_key, &ping, &[1, 2, 3, 4, 5, 6, 7, 8])
                .unwrap();
            sock.send_to(&pkt, sfu_addr).await.unwrap();
            let mut pong_buf = [0u8; 256];
            let (len, _) = tokio::time::timeout(Duration::from_secs(1), sock.recv_from(&mut pong_buf))
                .await
                .unwrap()
                .unwrap();
            let (hdr, _) = decrypt_voice_packet(&ticket.session_key, &pong_buf[..len]).unwrap();
            assert_eq!(hdr.pkt_type, PKT_PONG);
        }

        // Alice transmits an encrypted Opus packet
        let audio_hdr = VoicePacketHeader {
            pkt_type: PKT_AUDIO_OPUS,
            flags: 1,
            ssrc: t_alice.ssrc,
            seq: 10,
            timestamp: 9600,
        };
        let fake_opus = b"opus-20ms-compressed-voice-frame";
        let alice_pkt =
            encrypt_voice_packet(&t_alice.session_key, &audio_hdr, fake_opus).unwrap();
        sock_alice.send_to(&alice_pkt, sfu_addr).await.unwrap();

        // Bob receives Alice's frame encrypted under Bob's own session key!
        let mut bob_buf = [0u8; 256];
        let (len, _) = tokio::time::timeout(Duration::from_secs(1), sock_bob.recv_from(&mut bob_buf))
            .await
            .unwrap()
            .unwrap();
        let (rx_hdr, rx_opus) = decrypt_voice_packet(&t_bob.session_key, &bob_buf[..len]).unwrap();
        assert_eq!(rx_hdr.ssrc, t_alice.ssrc);
        assert_eq!(rx_hdr.seq, 10);
        assert_eq!(rx_opus, fake_opus);

        // Deafened Charlie receives 0 packets!
        let mut charlie_buf = [0u8; 256];
        let charlie_rx = tokio::time::timeout(
            Duration::from_millis(80),
            sock_charlie.recv_from(&mut charlie_buf),
        )
        .await;
        assert!(charlie_rx.is_err());
    }
}
