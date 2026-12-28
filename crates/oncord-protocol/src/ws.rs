use crate::models::{
    ChannelDto, ConnectionQualityStats, DmChannelDto, GuildDto, GuildMemberDto, MessageDto,
    PresenceStatus, ReadStateDto, RelationshipDto, RoleDto, VoiceParticipantState,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RtcPlane {
    /// Always-alive Native Rust Voice Peer (survives WebView2 destruction in Mode A).
    AudioNative,
    /// On-demand WebView2 Hardware Video & Screen-Share Peer (only active in Mode B).
    VideoWebview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaTrackSource {
    MicAudio,
    CameraVideo,
    ScreenVideo,
    ScreenAudio,
}

/// Client -> Server real-time WebSocket frames.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", content = "d", rename_all = "snake_case")]
pub enum ClientWsEvent {
    Ping {
        client_ts_ms: u64,
    },
    UpdatePresence {
        status: PresenceStatus,
        custom_status: Option<String>,
    },
    TypingStart {
        channel_id: String,
    },
    AckChannelRead {
        channel_id: String,
        last_read_message_id: String,
    },
    VoiceJoin {
        channel_id: String,
        self_mute: bool,
        self_deaf: bool,
    },
    VoiceLeave,
    VoiceUpdateState {
        self_mute: bool,
        self_deaf: bool,
        speaking: bool,
        video_enabled: bool,
        screen_sharing: bool,
        screen_audio: bool,
        screen_resolution: Option<String>,
        screen_fps: Option<u8>,
    },
    /// WebRTC SDP Offer from either `AudioNative` (Rust) or `VideoWebview` (Chromium).
    RtcOffer {
        channel_id: String,
        plane: RtcPlane,
        sdp: String,
    },
    /// WebRTC SDP Answer from client in response to a server renegotiation offer (when new remote tracks arrive).
    RtcAnswer {
        channel_id: String,
        plane: RtcPlane,
        sdp: String,
    },
    /// Trickle ICE candidate.
    RtcIceCandidate {
        channel_id: String,
        plane: RtcPlane,
        candidate: String,
        sdp_mid: Option<String>,
        sdp_mline_index: Option<u16>,
    },
    /// Selective SFU subscription control: tells the SFU to start/stop forwarding a remote user's video/screen RTP packets!
    SetVideoSubscription {
        target_user_id: String,
        receive_camera: bool,
        receive_screen: bool,
    },
    /// Periodic client telemetry snapshot for observability & adaptive routing.
    ReportConnectionStats {
        channel_id: String,
        stats: ConnectionQualityStats,
    },
}

/// Server -> Client real-time WebSocket frames.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", content = "d", rename_all = "snake_case")]
pub enum ServerWsEvent {
    Ready {
        user_id: String,
        session_id: String,
        server_version: String,
        latest_client_version: Option<String>,
    },
    Pong {
        client_ts_ms: u64,
        server_ts_ms: u64,
    },
    PresenceUpdated {
        user_id: String,
        status: PresenceStatus,
        custom_status: Option<String>,
        active_voice_channel_id: Option<String>,
    },
    TypingStarted {
        channel_id: String,
        user_id: String,
        display_name: String,
    },
    MessageCreated(MessageDto),
    MessageUpdated(MessageDto),
    MessageDeleted {
        channel_id: String,
        message_id: String,
    },
    ReadStateUpdated(ReadStateDto),
    GuildUpdated(GuildDto),
    GuildDeleted {
        guild_id: String,
    },
    ChannelCreated(ChannelDto),
    ChannelUpdated(ChannelDto),
    ChannelDeleted {
        guild_id: Option<String>,
        channel_id: String,
    },
    RoleUpserted(RoleDto),
    RoleDeleted {
        guild_id: String,
        role_id: String,
    },
    MemberUpserted(GuildMemberDto),
    MemberRemoved {
        guild_id: String,
        user_id: String,
    },
    RelationshipUpdated(RelationshipDto),
    RelationshipRemoved {
        target_user_id: String,
    },
    DmChannelCreated(DmChannelDto),
    VoiceRoomSnapshot {
        channel_id: String,
        participants: Vec<VoiceParticipantState>,
    },
    /// Delivered privately to the joining user with their 256-bit AEAD Voice SFU session key.
    VoiceSessionReady {
        channel_id: String,
        sfu_host: String,
        sfu_udp_port: u16,
        ssrc: u32,
        session_key_hex: String,
    },
    VoiceStateChanged(VoiceParticipantState),
    VoiceParticipantLeft {
        channel_id: String,
        user_id: String,
    },
    ForceVoiceModeration {
        channel_id: String,
        server_mute: bool,
        moved_to_channel_id: Option<String>,
    },
    RtcAnswer {
        channel_id: String,
        plane: RtcPlane,
        sdp: String,
    },
    RtcRenegotiateOffer {
        channel_id: String,
        plane: RtcPlane,
        sdp: String,
        track_owners: Vec<RemoteTrackMapping>,
    },
    RtcIceCandidate {
        channel_id: String,
        plane: RtcPlane,
        candidate: String,
        sdp_mid: Option<String>,
        sdp_mline_index: Option<u16>,
    },
    /// Broadcast immediately to all online Oncord clients whenever a new version is published!
    SystemUpdateAvailable {
        version: String,
        notes: String,
        mandatory: bool,
        manifest_url: String,
    },
    Error {
        code: String,
        message: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteTrackMapping {
    pub stream_id: String,
    pub track_id: String,
    pub user_id: String,
    pub source: MediaTrackSource,
}
