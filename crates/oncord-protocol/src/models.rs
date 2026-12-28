use crate::permissions::{OverwriteTargetKind, PermissionOverwrite};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const APP_NAME: &str = "Oncord";
pub const APP_SLUG: &str = "oncord";
pub const PROTOCOL_VERSION: u32 = 1;

// ============================================================================
// Authentication & User Identity
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PresenceStatus {
    Online,
    Idle,
    Dnd,
    Offline,
}

impl Default for PresenceStatus {
    fn default() -> Self {
        Self::Offline
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterRequest {
    pub username: String,
    pub email: String,
    pub password: String,
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginRequest {
    pub login: String, // username or email
    pub password: String,
    pub device_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RefreshTokenRequest {
    pub refresh_token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasswordRecoveryRequest {
    pub email: String,
    pub recovery_code: String,
    pub new_password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthResponse {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in_secs: u64,
    /// One-time recovery backup code issued ONLY at registration time.
    pub recovery_code: Option<String>,
    pub user: UserProfile,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserProfile {
    pub id: String,
    pub username: String,
    pub display_name: String,
    pub email: Option<String>,
    pub avatar_url: Option<String>,
    pub status: PresenceStatus,
    pub custom_status: Option<String>,
    pub active_voice_channel_id: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateProfileRequest {
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
    pub status_pref: Option<PresenceStatus>,
    pub custom_status: Option<String>,
    pub allow_dms_from_strangers: Option<bool>,
}

// ============================================================================
// Guilds (Community Servers), Categories, Channels & Roles
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    Text,
    Voice,
    MeetingVideo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuildDto {
    pub id: String,
    pub owner_id: String,
    pub name: String,
    pub description: Option<String>,
    pub icon_url: Option<String>,
    pub member_count: u32,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateGuildRequest {
    pub name: String,
    pub description: Option<String>,
    pub icon_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateGuildRequest {
    pub name: Option<String>,
    pub description: Option<String>,
    pub icon_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferOwnershipRequest {
    pub new_owner_id: String,
    pub confirm_guild_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteGuildRequest {
    pub confirm_guild_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CategoryDto {
    pub id: String,
    pub guild_id: String,
    pub name: String,
    pub position: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateCategoryRequest {
    pub name: String,
    pub position: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelDto {
    pub id: String,
    pub guild_id: Option<String>, // None for DM / Group DM channels
    pub category_id: Option<String>,
    pub kind: ChannelKind,
    pub name: String,
    pub topic: Option<String>,
    pub position: i32,
    pub is_private: bool,
    pub bitrate_kbps: u32,
    pub user_limit: u32,
    pub overwrites: Vec<PermissionOverwrite>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateChannelRequest {
    pub category_id: Option<String>,
    pub kind: ChannelKind,
    pub name: String,
    pub topic: Option<String>,
    pub position: Option<i32>,
    pub is_private: Option<bool>,
    pub allowed_role_ids: Option<Vec<String>>,
    pub bitrate_kbps: Option<u32>,
    pub user_limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateChannelRequest {
    pub category_id: Option<Option<String>>,
    pub name: Option<String>,
    pub topic: Option<String>,
    pub position: Option<i32>,
    pub bitrate_kbps: Option<u32>,
    pub user_limit: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertOverwriteRequest {
    pub target_kind: OverwriteTargetKind,
    pub target_id: String,
    pub allow_bits: u64,
    pub deny_bits: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleDto {
    pub id: String,
    pub guild_id: String,
    pub name: String,
    pub color: String,
    pub position: i32,
    pub permissions_bits: u64,
    pub is_everyone: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateRoleRequest {
    pub name: String,
    pub color: Option<String>,
    pub permissions_bits: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateRoleRequest {
    pub name: Option<String>,
    pub color: Option<String>,
    pub position: Option<i32>,
    pub permissions_bits: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuildMemberDto {
    pub guild_id: String,
    pub user: UserProfile,
    pub nickname: Option<String>,
    pub role_ids: Vec<String>,
    pub joined_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InviteDto {
    pub code: String,
    pub guild_id: String,
    pub guild_name: String,
    pub creator_id: String,
    pub max_uses: Option<u32>,
    pub uses: u32,
    pub expires_at: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateInviteRequest {
    pub max_uses: Option<u32>,
    pub expires_in_hours: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuildDetailsDto {
    pub guild: GuildDto,
    pub categories: Vec<CategoryDto>,
    pub channels: Vec<ChannelDto>,
    pub roles: Vec<RoleDto>,
    pub members: Vec<GuildMemberDto>,
    pub voice_states: Vec<VoiceParticipantState>,
}

// ============================================================================
// Messaging (Channel, DM, Group DM, Local Pagination & Search)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachmentDto {
    pub id: String,
    pub filename: String,
    pub mime_type: String,
    pub size_bytes: u64,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageDto {
    pub id: String,
    pub channel_id: String,
    pub author_id: String,
    pub author_username: String,
    pub author_display_name: String,
    pub author_avatar_url: Option<String>,
    pub reply_to_id: Option<String>,
    pub content: String,
    pub mentions: Vec<String>,
    pub attachments: Vec<AttachmentDto>,
    pub client_nonce: Option<String>,
    pub created_at: String,
    pub edited_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendMessageRequest {
    pub content: String,
    pub reply_to_id: Option<String>,
    pub client_nonce: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditMessageRequest {
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CursorPage<T> {
    pub items: Vec<T>,
    pub next_before_cursor: Option<String>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReadStateDto {
    pub channel_id: String,
    pub last_read_message_id: Option<String>,
    pub unread_count: u32,
    pub mention_count: u32,
}

// ============================================================================
// Friends, Blocking & Direct / Group Messaging
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationshipKind {
    PendingIncoming,
    PendingOutgoing,
    Friend,
    Blocked,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelationshipDto {
    pub target_user: UserProfile,
    pub kind: RelationshipKind,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FriendRequestPayload {
    pub target_username: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DmChannelDto {
    pub id: String,
    pub name: Option<String>,
    pub is_group: bool,
    pub participants: Vec<UserProfile>,
    pub last_message_id: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateDmRequest {
    pub participant_ids: Vec<String>,
    pub group_name: Option<String>,
}

// ============================================================================
// Real-Time Voice, Video & Screen-Sharing Configurations
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceQualityPreset {
    LowBandwidth, // 16 kbps Opus, aggressive DTX/FEC
    Balanced,     // 32 kbps Opus, FEC enabled
    HighFidelity, // 64 kbps Opus, fullband crystal clear
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenShareResolution {
    P480,
    P720,
    P1080,
    P1440,
    P2160, // 4K
}

impl ScreenShareResolution {
    pub fn dimensions(self) -> (u32, u32) {
        match self {
            Self::P480 => (854, 480),
            Self::P720 => (1280, 720),
            Self::P1080 => (1920, 1080),
            Self::P1440 => (2560, 1440),
            Self::P2160 => (3840, 2160),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaOptimizationMode {
    /// Prioritizes sharp text/code clarity (`maintain-resolution`, `contentHint = detail`).
    TextAndDetail,
    /// Balanced resolution and frame rate.
    Balanced,
    /// Lowers CPU/GPU/bandwidth usage aggressively.
    ResourceSaver,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceParticipantState {
    pub user_id: String,
    pub username: String,
    pub display_name: String,
    pub channel_id: String,
    pub guild_id: Option<String>,
    pub self_mute: bool,
    pub self_deaf: bool,
    pub server_mute: bool,
    pub speaking: bool,
    pub video_enabled: bool,
    pub screen_sharing: bool,
    pub screen_audio: bool,
    pub screen_resolution: Option<String>,
    pub screen_fps: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IceServerConfig {
    pub urls: Vec<String>,
    pub username: Option<String>,
    pub credential: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RtcSessionConfig {
    pub ice_servers: Vec<IceServerConfig>,
    pub sfu_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionQualityStats {
    pub rtt_ms: f32,
    pub jitter_ms: f32,
    pub packet_loss_pct: f32,
    pub audio_bitrate_kbps: f32,
    pub video_bitrate_kbps: f32,
    pub candidate_type: String, // host | srflx | relay
}

// ============================================================================
// Custom Theme Engine (Design Tokens + WCAG Validation Schema)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThemePreset {
    pub schema_version: u32,
    pub id: String,
    pub name: String,
    pub mode: String, // dark | light | system
    pub primary_color: String,
    pub accent_color: String,
    pub bg_primary: String,
    pub bg_secondary: String,
    pub bg_tertiary: String,
    pub text_primary: String,
    pub text_muted: String,
    pub radius_px: u8,         // 0..=16
    pub density: String,       // compact | cozy | spacious
    pub font_size_px: u8,      // 12..=20
    pub window_opacity: f32,   // 0.80..=1.0
    pub reduce_motion: bool,
}

// ============================================================================
// Auto-Update System (Tauri v2 Compatible Signed Release Feed + Live Push)
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdatePlatformAsset {
    pub signature: String,
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateManifest {
    pub version: String,
    pub notes: String,
    pub pub_date: String,
    #[serde(default)]
    pub mandatory: bool,
    pub platforms: BTreeMap<String, UpdatePlatformAsset>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishUpdateRequest {
    pub version: String,
    pub notes: String,
    pub mandatory: bool,
    pub platform: String, // e.g. "windows-x86_64"
    pub download_url: String,
    pub signature: String,
    pub sha256: String,
}
