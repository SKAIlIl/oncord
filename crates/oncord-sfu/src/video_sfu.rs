use oncord_protocol::{MediaTrackSource, RemoteTrackMapping, RtcPlane, ServerWsEvent};
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::sync::{broadcast, mpsc};
use webrtc::api::interceptor_registry::register_default_interceptors;
use webrtc::api::media_engine::MediaEngine;
use webrtc::api::APIBuilder;
use webrtc::ice_transport::ice_candidate::RTCIceCandidateInit;
use webrtc::ice_transport::ice_server::RTCIceServer;
use webrtc::interceptor::registry::Registry;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;
use webrtc::peer_connection::RTCPeerConnection;
use webrtc::rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication;
use webrtc::rtp::packet::Packet as RtpPacket;
use webrtc::rtp_transceiver::rtp_codec::RTCRtpCodecCapability;
use webrtc::track::track_local::track_local_static_rtp::TrackLocalStaticRTP;
use webrtc::track::track_local::{TrackLocal, TrackLocalWriter};

pub type WsNotifier = mpsc::UnboundedSender<ServerWsEvent>;

#[derive(Clone)]
struct PublishedTrack {
    owner_user_id: String,
    source: MediaTrackSource,
    stream_id: String,
    track_id: String,
    codec: RTCRtpCodecCapability,
    media_ssrc: u32,
    publisher_pc: Arc<RTCPeerConnection>,
    rtp_tx: broadcast::Sender<RtpPacket>,
}

struct VideoPeerSession {
    user_id: String,
    pc: Arc<RTCPeerConnection>,
    ws_tx: WsNotifier,
    /// `(owner_user_id, source)` subscriptions that are explicitly muted/disabled by this viewer.
    disabled_remote: HashSet<(String, MediaTrackSource)>,
    attached_tracks: HashSet<String>,
}

#[derive(Clone)]
pub struct VideoWebrtcSfu {
    /// `channel_id -> (user_id -> VideoPeerSession)`
    rooms: Arc<RwLock<HashMap<String, HashMap<String, Arc<RwLock<VideoPeerSession>>>>>>,
    /// `channel_id -> (track_key -> PublishedTrack)`
    published: Arc<RwLock<HashMap<String, HashMap<String, PublishedTrack>>>>,
    stun_urls: Vec<String>,
}

impl VideoWebrtcSfu {
    pub fn new(stun_urls: Vec<String>) -> Self {
        Self {
            rooms: Arc::new(RwLock::new(HashMap::new())),
            published: Arc::new(RwLock::new(HashMap::new())),
            stun_urls,
        }
    }

    pub fn active_room_count(&self) -> usize {
        self.rooms.read().len()
    }

    /// Handles a client's WebRTC SDP Offer for `RtcPlane::VideoWebview` (Camera, Screen-Share 480p-4K, System Audio).
    /// Creates or replaces the peer session, attaches subscribed room tracks, and returns the SDP Answer.
    pub async fn handle_offer(
        &self,
        channel_id: String,
        user_id: String,
        offer_sdp: String,
        ws_tx: WsNotifier,
    ) -> Result<String, String> {
        // If an existing PC already exists for this user in this room, reuse it for renegotiation!
        let existing_pc = {
            self.rooms
                .read()
                .get(&channel_id)
                .and_then(|m| m.get(&user_id))
                .cloned()
        };

        let session_arc = if let Some(existing) = existing_pc {
            existing
        } else {
            let mut m = MediaEngine::default();
            m.register_default_codecs()
                .map_err(|e| format!("MediaEngine error: {e}"))?;
            let mut registry = Registry::new();
            registry = register_default_interceptors(registry, &mut m)
                .map_err(|e| format!("Interceptor error: {e}"))?;
            let api = APIBuilder::new()
                .with_media_engine(m)
                .with_interceptor_registry(registry)
                .build();

            let ice_servers = if self.stun_urls.is_empty() {
                vec![]
            } else {
                vec![RTCIceServer {
                    urls: self.stun_urls.clone(),
                    ..Default::default()
                }]
            };

            let pc = Arc::new(
                api.new_peer_connection(RTCConfiguration {
                    ice_servers,
                    ..Default::default()
                })
                .await
                .map_err(|e| format!("Không thể tạo SFU PeerConnection: {e}"))?,
            );

            // Trickle ICE candidates back to client
            let ws_ice = ws_tx.clone();
            let ch_ice = channel_id.clone();
            pc.on_ice_candidate(Box::new(move |cand| {
                let ws_ice = ws_ice.clone();
                let ch_ice = ch_ice.clone();
                Box::pin(async move {
                    if let Some(c) = cand {
                        if let Ok(json) = c.to_json() {
                            let _ = ws_ice.send(ServerWsEvent::RtcIceCandidate {
                                channel_id: ch_ice,
                                plane: RtcPlane::VideoWebview,
                                candidate: json.candidate,
                                sdp_mid: json.sdp_mid,
                                sdp_mline_index: json.sdp_mline_index,
                            });
                        }
                    }
                })
            }));

            let session = Arc::new(RwLock::new(VideoPeerSession {
                user_id: user_id.clone(),
                pc: Arc::clone(&pc),
                ws_tx: ws_tx.clone(),
                disabled_remote: HashSet::new(),
                attached_tracks: HashSet::new(),
            }));

            self.rooms
                .write()
                .entry(channel_id.clone())
                .or_default()
                .insert(user_id.clone(), Arc::clone(&session));

            // Hook `on_track` whenever this sender starts Camera, Screen Share, or Screen Loopback Audio
            let sfu_clone = self.clone();
            let ch_track = channel_id.clone();
            let uid_track = user_id.clone();
            let pub_pc = Arc::clone(&pc);
            pc.on_track(Box::new(move |track, _receiver, _transceiver| {
                let sfu_inner = sfu_clone.clone();
                let ch = ch_track.clone();
                let uid = uid_track.clone();
                let pub_pc_inner = Arc::clone(&pub_pc);
                Box::pin(async move {
                    let stream_id = track.stream_id().to_owned();
                    let track_id = track.id().to_owned();
                    let source = classify_track_source(&stream_id, track.kind().to_string().as_str());
                    let key = format!("{uid}:{stream_id}:{track_id}");
                    // Bounded 128-packet ring buffer prevents unbounded memory growth under packet bursts
                    let (rtp_tx, _) = broadcast::channel::<RtpPacket>(128);

                    let pub_track = PublishedTrack {
                        owner_user_id: uid.clone(),
                        source,
                        stream_id: stream_id.clone(),
                        track_id: track_id.clone(),
                        codec: track.codec().capability,
                        media_ssrc: track.ssrc(),
                        publisher_pc: Arc::clone(&pub_pc_inner),
                        rtp_tx: rtp_tx.clone(),
                    };

                    sfu_inner
                        .published
                        .write()
                        .entry(ch.clone())
                        .or_default()
                        .insert(key.clone(), pub_track.clone());

                    // Attach this newly published track to all other peers currently in the room
                    sfu_inner.fanout_new_track_to_room(&ch, &key, &pub_track).await;

                    // Pump incoming RTP packets into the bounded broadcast bus until track ends
                    while let Ok((rtp_pkt, _attrs)) = track.read_rtp().await {
                        let _ = rtp_tx.send(rtp_pkt);
                    }

                    // Cleanup when sender stops camera or screen share
                    if let Some(room_pubs) = sfu_inner.published.write().get_mut(&ch) {
                        room_pubs.remove(&key);
                    }
                })
            }));

            // Attach already-active tracks from other participants in the room
            self.attach_existing_room_tracks(&channel_id, &session).await;

            session
        };

        let pc = { session_arc.read().pc.clone() };
        let offer = RTCSessionDescription::offer(offer_sdp)
            .map_err(|e| format!("SDP Offer không hợp lệ: {e}"))?;
        pc.set_remote_description(offer)
            .await
            .map_err(|e| format!("Lỗi set_remote_description: {e}"))?;

        let answer = pc
            .create_answer(None)
            .await
            .map_err(|e| format!("Lỗi create_answer: {e}"))?;
        pc.set_local_description(answer)
            .await
            .map_err(|e| format!("Lỗi set_local_description: {e}"))?;

        let local_desc = pc
            .local_description()
            .await
            .ok_or_else(|| "Thiếu local SDP answer".to_string())?;
        Ok(local_desc.sdp)
    }

    pub async fn handle_answer(
        &self,
        channel_id: &str,
        user_id: &str,
        answer_sdp: String,
    ) -> Result<(), String> {
        let pc = self
            .rooms
            .read()
            .get(channel_id)
            .and_then(|m| m.get(user_id))
            .map(|s| s.read().pc.clone())
            .ok_or_else(|| "Phiên Video SFU không tồn tại".to_string())?;

        let ans = RTCSessionDescription::answer(answer_sdp)
            .map_err(|e| format!("SDP Answer không hợp lệ: {e}"))?;
        pc.set_remote_description(ans)
            .await
            .map_err(|e| format!("Lỗi áp dụng SDP Answer: {e}"))
    }

    pub async fn handle_ice_candidate(
        &self,
        channel_id: &str,
        user_id: &str,
        candidate: String,
        sdp_mid: Option<String>,
        sdp_mline_index: Option<u16>,
    ) -> Result<(), String> {
        let pc = self
            .rooms
            .read()
            .get(channel_id)
            .and_then(|m| m.get(user_id))
            .map(|s| s.read().pc.clone());

        if let Some(pc) = pc {
            let init = RTCIceCandidateInit {
                candidate,
                sdp_mid,
                sdp_mline_index,
                username_fragment: None,
            };
            let _ = pc.add_ice_candidate(init).await;
        }
        Ok(())
    }

    /// Selective Video Subscription: immediately pauses/resumes RTP packet forwarding for a target user!
    /// When resumed, sends an RTCP PictureLossIndication (PLI) so the viewer gets an instant keyframe.
    pub async fn set_subscription(
        &self,
        channel_id: &str,
        viewer_user_id: &str,
        target_user_id: &str,
        receive_camera: bool,
        receive_screen: bool,
    ) {
        let session = self
            .rooms
            .read()
            .get(channel_id)
            .and_then(|m| m.get(viewer_user_id))
            .cloned();

        if let Some(sess) = session {
            {
                let mut g = sess.write();
                if receive_camera {
                    g.disabled_remote
                        .remove(&(target_user_id.to_string(), MediaTrackSource::CameraVideo));
                } else {
                    g.disabled_remote
                        .insert((target_user_id.to_string(), MediaTrackSource::CameraVideo));
                }

                if receive_screen {
                    g.disabled_remote
                        .remove(&(target_user_id.to_string(), MediaTrackSource::ScreenVideo));
                    g.disabled_remote
                        .remove(&(target_user_id.to_string(), MediaTrackSource::ScreenAudio));
                } else {
                    g.disabled_remote
                        .insert((target_user_id.to_string(), MediaTrackSource::ScreenVideo));
                    g.disabled_remote
                        .insert((target_user_id.to_string(), MediaTrackSource::ScreenAudio));
                }
            }

            // Request immediate keyframe (PLI) if re-subscribing
            if receive_camera || receive_screen {
                let pli_targets: Vec<(Arc<RTCPeerConnection>, u32)> = self
                    .published
                    .read()
                    .get(channel_id)
                    .map(|pubs| {
                        pubs.values()
                            .filter(|t| t.owner_user_id == target_user_id)
                            .map(|t| (Arc::clone(&t.publisher_pc), t.media_ssrc))
                            .collect()
                    })
                    .unwrap_or_default();

                for (pub_pc, media_ssrc) in pli_targets {
                    let _ = pub_pc
                        .write_rtcp(&[Box::new(PictureLossIndication {
                            sender_ssrc: 0,
                            media_ssrc,
                        })])
                        .await;
                }
            }
        }
    }

    /// Completely closes and frees a participant's WebRTC Video session (e.g., when switching to Mode A or leaving room).
    pub async fn remove_peer(&self, channel_id: &str, user_id: &str) {
        let removed = {
            let mut rooms = self.rooms.write();
            let res = rooms.get_mut(channel_id).and_then(|m| m.remove(user_id));
            if rooms.get(channel_id).map(|m| m.is_empty()).unwrap_or(false) {
                rooms.remove(channel_id);
            }
            res
        };

        {
            let mut pubs = self.published.write();
            if let Some(room_pubs) = pubs.get_mut(channel_id) {
                room_pubs.retain(|_, t| t.owner_user_id != user_id);
                if room_pubs.is_empty() {
                    pubs.remove(channel_id);
                }
            }
        }

        if let Some(sess) = removed {
            let pc = sess.read().pc.clone();
            let _ = pc.close().await;
        }
    }

    async fn attach_existing_room_tracks(
        &self,
        channel_id: &str,
        viewer_sess: &Arc<RwLock<VideoPeerSession>>,
    ) {
        let viewer_id = viewer_sess.read().user_id.clone();
        let existing_tracks: Vec<(String, PublishedTrack)> = self
            .published
            .read()
            .get(channel_id)
            .map(|m| {
                m.iter()
                    .filter(|(_, t)| t.owner_user_id != viewer_id)
                    .map(|(k, t)| (k.clone(), t.clone()))
                    .collect()
            })
            .unwrap_or_default();

        for (key, pub_track) in existing_tracks {
            self.bind_track_to_viewer(viewer_sess, &key, &pub_track).await;
        }
    }

    async fn fanout_new_track_to_room(
        &self,
        channel_id: &str,
        track_key: &str,
        pub_track: &PublishedTrack,
    ) {
        let peers: Vec<Arc<RwLock<VideoPeerSession>>> = self
            .rooms
            .read()
            .get(channel_id)
            .map(|m| {
                m.values()
                    .filter(|s| s.read().user_id != pub_track.owner_user_id)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();

        for viewer in peers {
            self.bind_track_to_viewer(&viewer, track_key, pub_track).await;
            self.renegotiate_viewer(channel_id, &viewer).await;
        }
    }

    async fn bind_track_to_viewer(
        &self,
        viewer: &Arc<RwLock<VideoPeerSession>>,
        track_key: &str,
        pub_track: &PublishedTrack,
    ) {
        let pc = {
            let mut g = viewer.write();
            if g.attached_tracks.contains(track_key) {
                return;
            }
            g.attached_tracks.insert(track_key.to_string());
            Arc::clone(&g.pc)
        };

        let local_track = Arc::new(TrackLocalStaticRTP::new(
            pub_track.codec.clone(),
            pub_track.track_id.clone(),
            pub_track.stream_id.clone(),
        ));

        if pc
            .add_track(Arc::clone(&local_track) as Arc<dyn TrackLocal + Send + Sync>)
            .await
            .is_err()
        {
            return;
        }

        // Request an immediate keyframe from the publisher so the new subscriber decodes right away
        let _ = pub_track
            .publisher_pc
            .write_rtcp(&[Box::new(PictureLossIndication {
                sender_ssrc: 0,
                media_ssrc: pub_track.media_ssrc,
            })])
            .await;

        let mut rtp_rx = pub_track.rtp_tx.subscribe();
        let viewer_weak = Arc::downgrade(viewer);
        let owner_id = pub_track.owner_user_id.clone();
        let source = pub_track.source;

        tokio::spawn(async move {
            loop {
                match rtp_rx.recv().await {
                    Ok(pkt) => {
                        let Some(v_arc) = viewer_weak.upgrade() else {
                            break;
                        };
                        let should_forward = !v_arc
                            .read()
                            .disabled_remote
                            .contains(&(owner_id.clone(), source));
                        if should_forward && local_track.write_rtp(&pkt).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    async fn renegotiate_viewer(&self, channel_id: &str, viewer: &Arc<RwLock<VideoPeerSession>>) {
        let (pc, ws_tx, viewer_id) = {
            let g = viewer.read();
            (Arc::clone(&g.pc), g.ws_tx.clone(), g.user_id.clone())
        };

        let track_owners: Vec<RemoteTrackMapping> = self
            .published
            .read()
            .get(channel_id)
            .map(|m| {
                m.values()
                    .filter(|t| t.owner_user_id != viewer_id)
                    .map(|t| RemoteTrackMapping {
                        stream_id: t.stream_id.clone(),
                        track_id: t.track_id.clone(),
                        user_id: t.owner_user_id.clone(),
                        source: t.source,
                    })
                    .collect()
            })
            .unwrap_or_default();

        if let Ok(offer) = pc.create_offer(None).await {
            if pc.set_local_description(offer.clone()).await.is_ok() {
                let _ = ws_tx.send(ServerWsEvent::RtcRenegotiateOffer {
                    channel_id: channel_id.to_string(),
                    plane: RtcPlane::VideoWebview,
                    sdp: offer.sdp,
                    track_owners,
                });
            }
        }
    }
}

fn classify_track_source(stream_id: &str, kind: &str) -> MediaTrackSource {
    if stream_id.contains("-scr-") || stream_id.starts_with("oncord-screen") {
        if kind == "audio" {
            MediaTrackSource::ScreenAudio
        } else {
            MediaTrackSource::ScreenVideo
        }
    } else if kind == "audio" {
        MediaTrackSource::ScreenAudio
    } else {
        MediaTrackSource::CameraVideo
    }
}
