use crate::db::now_iso;
use crate::rbac::{channel_permissions_for_user, require_channel_permission};
use crate::routes_auth::{load_user_profile, parse_status_str, status_to_str};
use crate::routes_messages::compute_read_state;
use crate::routes_system::load_latest_update_manifest;
use crate::security::{verify_access_jwt, ApiError};
use crate::state::{AppState, LivePresenceEntry};
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Query, State,
    },
    response::IntoResponse,
};
use futures_util::{SinkExt, StreamExt};
use oncord_protocol::{
    ClientWsEvent, Permissions, PresenceStatus, RtcPlane, ServerWsEvent, VoiceParticipantState,
};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use std::sync::{atomic::Ordering, Arc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;

#[derive(Debug, Deserialize)]
pub struct WsAuthQuery {
    pub token: String,
}

pub async fn ws_upgrade_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
    Query(q): Query<WsAuthQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let claims = verify_access_jwt(q.token.trim(), &state.config.jwt_secret)?;

    let valid_session = state
        .db
        .with_read(|conn| {
            conn.query_row(
                "SELECT 1 FROM auth_sessions WHERE id = ?1 AND user_id = ?2 AND revoked_at IS NULL",
                params![claims.sid, claims.sub],
                |_| Ok(true),
            )
            .optional()
            .map_err(|e| e.to_string())
        })
        .map_err(ApiError::internal)?
        .unwrap_or(false);

    if !valid_session {
        return Err(ApiError::unauthorized("Phiên WebSocket đã bị thu hồi."));
    }

    Ok(ws.on_upgrade(move |socket| handle_ws_connection(socket, state, claims.sub, claims.sid)))
}

async fn handle_ws_connection(
    socket: WebSocket,
    state: Arc<AppState>,
    user_id: String,
    session_id: String,
) {
    let conn_id = crate::db::new_ulid();
    // Bounded 256-slot outbound queue guarantees slow or stalled clients never exhaust server RAM
    let (tx, mut rx) = mpsc::channel::<ServerWsEvent>(256);

    // Bridge unbounded notifier needed by WebRTC SFU callbacks into the bounded client queue
    let (sfu_unbounded_tx, mut sfu_unbounded_rx) = mpsc::unbounded_channel::<ServerWsEvent>();
    let tx_for_sfu = tx.clone();
    tokio::spawn(async move {
        while let Some(ev) = sfu_unbounded_rx.recv().await {
            if tx_for_sfu.send(ev).await.is_err() {
                break;
            }
        }
    });

    // Load user's preferred status from DB
    let (pref_status, pref_custom) = state
        .db
        .with_read(|conn| {
            conn.query_row(
                "SELECT status_pref, custom_status FROM users WHERE id = ?1",
                [&user_id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())
        })
        .ok()
        .flatten()
        .unwrap_or_else(|| ("online".into(), None));

    let initial_status = {
        let parsed = parse_status_str(&pref_status, PresenceStatus::Online);
        if parsed == PresenceStatus::Offline {
            PresenceStatus::Online
        } else {
            parsed
        }
    };

    // Register connection & live presence
    let became_online = {
        state
            .connections
            .write()
            .entry(user_id.clone())
            .or_default()
            .insert(conn_id.clone(), tx.clone());

        let mut p_guard = state.presence.write();
        let entry = p_guard.entry(user_id.clone()).or_insert(LivePresenceEntry {
            status: initial_status,
            custom_status: pref_custom.clone(),
            active_voice_channel_id: None,
            connection_count: 0,
        });
        entry.connection_count += 1;
        entry.connection_count == 1
    };

    if became_online {
        state.broadcast_all(&ServerWsEvent::PresenceUpdated {
            user_id: user_id.clone(),
            status: initial_status,
            custom_status: pref_custom,
            active_voice_channel_id: None,
        });
    }

    // Send initial Ready + optional SystemUpdateAvailable prompt if a release exists
    let latest_manifest = load_latest_update_manifest(&state);
    let _ = tx.try_send(ServerWsEvent::Ready {
        user_id: user_id.clone(),
        session_id,
        server_version: env!("CARGO_PKG_VERSION").to_string(),
        latest_client_version: latest_manifest.as_ref().map(|m| m.version.clone()),
    });

    if let Some(m) = latest_manifest {
        let _ = tx.try_send(ServerWsEvent::SystemUpdateAvailable {
            version: m.version,
            notes: m.notes,
            mandatory: m.mandatory,
            manifest_url: "/api/v1/updates/latest.json".into(),
        });
    }

    let (mut ws_sink, mut ws_stream) = socket.split();

    // Outbound writer task with 15s send timeout
    let writer_task = tokio::spawn(async move {
        while let Some(ev) = rx.recv().await {
            if let Ok(text) = serde_json::to_string(&ev) {
                if tokio::time::timeout(
                    Duration::from_secs(15),
                    ws_sink.send(Message::Text(text)),
                )
                .await
                .map(|r| r.is_err())
                .unwrap_or(true)
                {
                    break;
                }
            }
        }
    });

    // Inbound reader loop with 75s heartbeat idle timeout
    loop {
        let next_msg = tokio::time::timeout(Duration::from_secs(75), ws_stream.next()).await;
        let Some(Ok(msg)) = (match next_msg {
            Ok(m) => m,
            Err(_) => {
                // Client heartbeat timed out
                break;
            }
        }) else {
            break;
        };

        match msg {
            Message::Text(raw) => {
                if raw.len() > 65_536 {
                    let _ = tx.try_send(ServerWsEvent::Error {
                        code: "frame_too_large".into(),
                        message: "Khung dữ liệu WebSocket vượt quá giới hạn 64 KB.".into(),
                    });
                    continue;
                }
                state.ws_messages_processed.fetch_add(1, Ordering::Relaxed);
                let Ok(client_ev) = serde_json::from_str::<ClientWsEvent>(&raw) else {
                    let _ = tx.try_send(ServerWsEvent::Error {
                        code: "invalid_frame".into(),
                        message: "Cú pháp khung sự kiện WebSocket không hợp lệ.".into(),
                    });
                    continue;
                };

                process_client_ws_event(
                    &state,
                    &user_id,
                    client_ev,
                    &tx,
                    &sfu_unbounded_tx,
                )
                .await;
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    writer_task.abort();

    // Clean up connection; if this was the user's last active connection, clean up voice room & mark Offline!
    let went_completely_offline = {
        let mut c_guard = state.connections.write();
        if let Some(map) = c_guard.get_mut(&user_id) {
            map.remove(&conn_id);
            if map.is_empty() {
                c_guard.remove(&user_id);
            }
        }

        let mut p_guard = state.presence.write();
        if let Some(entry) = p_guard.get_mut(&user_id) {
            entry.connection_count = entry.connection_count.saturating_sub(1);
            if entry.connection_count == 0 {
                p_guard.remove(&user_id);
                true
            } else {
                false
            }
        } else {
            true
        }
    };

    if went_completely_offline {
        leave_active_voice_room(&state, &user_id).await;
        state.broadcast_all(&ServerWsEvent::PresenceUpdated {
            user_id,
            status: PresenceStatus::Offline,
            custom_status: None,
            active_voice_channel_id: None,
        });
    }
}

async fn process_client_ws_event(
    state: &Arc<AppState>,
    user_id: &str,
    ev: ClientWsEvent,
    tx: &mpsc::Sender<ServerWsEvent>,
    sfu_ws_tx: &mpsc::UnboundedSender<ServerWsEvent>,
) {
    match ev {
        ClientWsEvent::Ping { client_ts_ms } => {
            let server_ts_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let _ = tx.try_send(ServerWsEvent::Pong {
                client_ts_ms,
                server_ts_ms,
            });
        }
        ClientWsEvent::UpdatePresence {
            status,
            custom_status,
        } => {
            let now_str = now_iso();
            let _ = state.db.with_write(|conn| {
                conn.execute(
                    "UPDATE users SET status_pref = ?1, custom_status = ?2, updated_at = ?3 WHERE id = ?4",
                    params![status_to_str(status), custom_status, now_str, user_id],
                )
                .map_err(|e| e.to_string())?;
                Ok(())
            });

            let active_voice = {
                let mut guard = state.presence.write();
                if let Some(entry) = guard.get_mut(user_id) {
                    entry.status = status;
                    entry.custom_status = custom_status.clone();
                    entry.active_voice_channel_id.clone()
                } else {
                    None
                }
            };

            state.broadcast_all(&ServerWsEvent::PresenceUpdated {
                user_id: user_id.to_string(),
                status,
                custom_status,
                active_voice_channel_id: active_voice,
            });
        }
        ClientWsEvent::TypingStart { channel_id } => {
            if let Ok((_, _, perms)) = channel_permissions_for_user(&state.db, &channel_id, user_id)
            {
                if perms.has(Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES) {
                    if let Ok(profile) = load_user_profile(state, user_id, false) {
                        state.broadcast_channel(
                            &channel_id,
                            &ServerWsEvent::TypingStarted {
                                channel_id: channel_id.clone(),
                                user_id: user_id.to_string(),
                                display_name: profile.display_name,
                            },
                        );
                    }
                }
            }
        }
        ClientWsEvent::AckChannelRead {
            channel_id,
            last_read_message_id,
        } => {
            let now_str = now_iso();
            let _ = state.db.with_write(|conn| {
                conn.execute(
                    "INSERT INTO read_states (user_id, channel_id, last_read_message_id, mention_count, updated_at)
                     VALUES (?1, ?2, ?3, 0, ?4)
                     ON CONFLICT(user_id, channel_id) DO UPDATE SET last_read_message_id = ?3, mention_count = 0, updated_at = ?4",
                    params![user_id, channel_id, last_read_message_id, now_str],
                )
                .map_err(|e| e.to_string())?;
                Ok(())
            });
            if let Ok(rs) = compute_read_state(state, user_id, &channel_id) {
                let _ = tx.try_send(ServerWsEvent::ReadStateUpdated(rs));
            }
        }
        ClientWsEvent::VoiceJoin {
            channel_id,
            self_mute,
            self_deaf,
        } => {
            let Ok((guild_id, kind, perms)) = require_channel_permission(
                &state.db,
                &channel_id,
                user_id,
                Permissions::CONNECT_VOICE,
            ) else {
                let _ = tx.try_send(ServerWsEvent::Error {
                    code: "forbidden_voice".into(),
                    message: "Bạn không có quyền tham gia phòng thoại này.".into(),
                });
                return;
            };

            if !matches!(kind.as_str(), "voice" | "meeting_video" | "dm" | "group_dm") {
                let _ = tx.try_send(ServerWsEvent::Error {
                    code: "invalid_voice_channel".into(),
                    message: "Kênh này không hỗ trợ đàm thoại.".into(),
                });
                return;
            }

            // Leave any previous voice room cleanly first
            leave_active_voice_room(state, user_id).await;

            let Ok(profile) = load_user_profile(state, user_id, false) else {
                return;
            };

            let can_speak = perms.has(Permissions::SPEAK);
            let ticket = state.voice_sfu.register_participant(
                user_id.to_string(),
                channel_id.clone(),
                can_speak,
                self_deaf,
            );

            let participant_state = VoiceParticipantState {
                user_id: user_id.to_string(),
                username: profile.username,
                display_name: profile.display_name,
                channel_id: channel_id.clone(),
                guild_id,
                self_mute,
                self_deaf,
                server_mute: false,
                speaking: false,
                video_enabled: false,
                screen_sharing: false,
                screen_audio: false,
                screen_resolution: None,
                screen_fps: None,
            };

            let snapshot: Vec<VoiceParticipantState> = {
                let mut rooms = state.voice_rooms.write();
                let room = rooms.entry(channel_id.clone()).or_default();
                room.insert(user_id.to_string(), participant_state.clone());
                room.values().cloned().collect()
            };

            {
                let mut p_guard = state.presence.write();
                if let Some(entry) = p_guard.get_mut(user_id) {
                    entry.active_voice_channel_id = Some(channel_id.clone());
                }
            }

            // Deliver private AEAD Voice SFU session ticket to joining client
            let _ = tx.try_send(ServerWsEvent::VoiceSessionReady {
                channel_id: channel_id.clone(),
                sfu_host: state.config.public_voice_host.clone(),
                sfu_udp_port: ticket.udp_port,
                ssrc: ticket.ssrc,
                session_key_hex: hex::encode(ticket.session_key),
            });

            let _ = tx.try_send(ServerWsEvent::VoiceRoomSnapshot {
                channel_id: channel_id.clone(),
                participants: snapshot,
            });

            state.broadcast_channel(&channel_id, &ServerWsEvent::VoiceStateChanged(participant_state));
        }
        ClientWsEvent::VoiceLeave => {
            leave_active_voice_room(state, user_id).await;
        }
        ClientWsEvent::VoiceUpdateState {
            self_mute,
            self_deaf,
            speaking,
            video_enabled,
            screen_sharing,
            screen_audio,
            screen_resolution,
            screen_fps,
        } => {
            let active_ch = state
                .presence
                .read()
                .get(user_id)
                .and_then(|p| p.active_voice_channel_id.clone());

            let Some(channel_id) = active_ch else {
                return;
            };

            // Enforce RBAC for video & screen sharing server-side!
            let (_, _, perms) =
                match channel_permissions_for_user(&state.db, &channel_id, user_id) {
                    Ok(p) => p,
                    Err(_) => return,
                };

            let allowed_video = video_enabled && perms.has(Permissions::STREAM_VIDEO);
            let allowed_screen = screen_sharing && perms.has(Permissions::SHARE_SCREEN);

            state
                .voice_sfu
                .update_participant_flags(user_id, Some(self_deaf), None, None);

            let updated = {
                let mut rooms = state.voice_rooms.write();
                rooms.get_mut(&channel_id).and_then(|room| {
                    room.get_mut(user_id).map(|p| {
                        p.self_mute = self_mute;
                        p.self_deaf = self_deaf;
                        p.speaking = speaking && !self_mute && !p.server_mute;
                        p.video_enabled = allowed_video;
                        p.screen_sharing = allowed_screen;
                        p.screen_audio = screen_audio && allowed_screen;
                        p.screen_resolution = if allowed_screen { screen_resolution } else { None };
                        p.screen_fps = if allowed_screen { screen_fps } else { None };
                        p.clone()
                    })
                })
            };

            if let Some(vp) = updated {
                state.broadcast_channel(&channel_id, &ServerWsEvent::VoiceStateChanged(vp));
            }
        }
        ClientWsEvent::RtcOffer {
            channel_id,
            plane: RtcPlane::VideoWebview,
            sdp,
        } => {
            // Verify user is permitted in the room before opening a WebRTC Video SFU peer!
            if require_channel_permission(&state.db, &channel_id, user_id, Permissions::CONNECT_VOICE)
                .is_err()
            {
                let _ = tx.try_send(ServerWsEvent::Error {
                    code: "forbidden_rtc".into(),
                    message: "Không có quyền kết nối Video SFU.".into(),
                });
                return;
            }

            match state
                .video_sfu
                .handle_offer(
                    channel_id.clone(),
                    user_id.to_string(),
                    sdp,
                    sfu_ws_tx.clone(),
                )
                .await
            {
                Ok(answer_sdp) => {
                    let _ = tx.try_send(ServerWsEvent::RtcAnswer {
                        channel_id,
                        plane: RtcPlane::VideoWebview,
                        sdp: answer_sdp,
                    });
                }
                Err(e) => {
                    state.record_error();
                    let _ = tx.try_send(ServerWsEvent::Error {
                        code: "rtc_offer_failed".into(),
                        message: e,
                    });
                }
            }
        }
        ClientWsEvent::RtcAnswer {
            channel_id,
            plane: RtcPlane::VideoWebview,
            sdp,
        } => {
            if let Err(e) = state.video_sfu.handle_answer(&channel_id, user_id, sdp).await {
                tracing::warn!(user_id = %user_id, "Lỗi xử lý RtcAnswer: {e}");
            }
        }
        ClientWsEvent::RtcIceCandidate {
            channel_id,
            plane: RtcPlane::VideoWebview,
            candidate,
            sdp_mid,
            sdp_mline_index,
        } => {
            let _ = state
                .video_sfu
                .handle_ice_candidate(&channel_id, user_id, candidate, sdp_mid, sdp_mline_index)
                .await;
        }
        ClientWsEvent::SetVideoSubscription {
            target_user_id,
            receive_camera,
            receive_screen,
        } => {
            let active_ch = state
                .presence
                .read()
                .get(user_id)
                .and_then(|p| p.active_voice_channel_id.clone());
            if let Some(ch) = active_ch {
                state
                    .video_sfu
                    .set_subscription(&ch, user_id, &target_user_id, receive_camera, receive_screen)
                    .await;
            }
        }
        ClientWsEvent::ReportConnectionStats { .. }
        | ClientWsEvent::RtcOffer {
            plane: RtcPlane::AudioNative,
            ..
        }
        | ClientWsEvent::RtcAnswer {
            plane: RtcPlane::AudioNative,
            ..
        }
        | ClientWsEvent::RtcIceCandidate {
            plane: RtcPlane::AudioNative,
            ..
        } => {}
    }
}

async fn leave_active_voice_room(state: &Arc<AppState>, user_id: &str) {
    state.voice_sfu.remove_participant(user_id);

    let prev_channels: Vec<String> = {
        let mut rooms = state.voice_rooms.write();
        let mut left = Vec::new();
        rooms.retain(|cid, map| {
            if map.remove(user_id).is_some() {
                left.push(cid.clone());
            }
            // Free empty room map immediately so closed rooms consume 0 bytes!
            !map.is_empty()
        });
        left
    };

    {
        let mut p_guard = state.presence.write();
        if let Some(entry) = p_guard.get_mut(user_id) {
            entry.active_voice_channel_id = None;
        }
    }

    for cid in prev_channels {
        state.video_sfu.remove_peer(&cid, user_id).await;
        state.broadcast_channel(
            &cid,
            &ServerWsEvent::VoiceParticipantLeft {
                channel_id: cid.clone(),
                user_id: user_id.to_string(),
            },
        );
    }
}
