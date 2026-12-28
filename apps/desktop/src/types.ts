export type PresenceStatus = "online" | "idle" | "dnd" | "offline";
export type ChannelKind = "text" | "voice" | "meeting_video";
export type RelationshipKind = "pending_incoming" | "pending_outgoing" | "friend" | "blocked";
export type VoiceQualityPreset = "low_bandwidth" | "balanced" | "high_fidelity";
export type MediaOptimizationMode = "text_and_detail" | "balanced" | "resource_saver";

export const PermBits = {
  VIEW_CHANNEL: 1 << 0,
  SEND_MESSAGES: 1 << 1,
  ATTACH_FILES: 1 << 2,
  MANAGE_MESSAGES: 1 << 3,
  CREATE_INVITE: 1 << 4,
  MANAGE_CHANNELS: 1 << 5,
  MANAGE_ROLES: 1 << 6,
  CONNECT_VOICE: 1 << 7,
  SPEAK: 1 << 8,
  STREAM_VIDEO: 1 << 9,
  SHARE_SCREEN: 1 << 10,
  MUTE_MEMBERS: 1 << 11,
  MOVE_MEMBERS: 1 << 12,
  KICK_MEMBERS: 1 << 13,
  MANAGE_GUILD: 1 << 14,
} as const;

export interface UserProfile {
  id: string;
  username: string;
  display_name: string;
  email?: string | null;
  avatar_url?: string | null;
  status: PresenceStatus;
  custom_status?: string | null;
  active_voice_channel_id?: string | null;
  created_at: string;
}

export interface AuthResponse {
  access_token: string;
  refresh_token: string;
  expires_in_secs: number;
  recovery_code?: string | null;
  user: UserProfile;
}

export interface GuildDto {
  id: string;
  owner_id: string;
  name: string;
  description?: string | null;
  icon_url?: string | null;
  member_count: number;
  created_at: string;
}

export interface CategoryDto {
  id: string;
  guild_id: string;
  name: string;
  position: number;
}

export interface PermissionOverwrite {
  channel_id: string;
  target_kind: "role" | "member";
  target_id: string;
  allow_bits: number;
  deny_bits: number;
}

export interface ChannelDto {
  id: string;
  guild_id?: string | null;
  category_id?: string | null;
  kind: ChannelKind;
  name: string;
  topic?: string | null;
  position: number;
  is_private: boolean;
  bitrate_kbps: number;
  user_limit: number;
  overwrites: PermissionOverwrite[];
}

export interface RoleDto {
  id: string;
  guild_id: string;
  name: string;
  color: string;
  position: number;
  permissions_bits: number;
  is_everyone: boolean;
}

export interface GuildMemberDto {
  guild_id: string;
  user: UserProfile;
  nickname?: string | null;
  role_ids: string[];
  joined_at: string;
}

export interface VoiceParticipantState {
  user_id: string;
  username: string;
  display_name: string;
  channel_id: string;
  guild_id?: string | null;
  self_mute: boolean;
  self_deaf: boolean;
  server_mute: boolean;
  speaking: boolean;
  video_enabled: boolean;
  screen_sharing: boolean;
  screen_audio: boolean;
  screen_resolution?: string | null;
  screen_fps?: number | null;
  p2p_node_addr?: string | null;
}

export interface GuildDetailsDto {
  guild: GuildDto;
  categories: CategoryDto[];
  channels: ChannelDto[];
  roles: RoleDto[];
  members: GuildMemberDto[];
  voice_states: VoiceParticipantState[];
}

export interface AttachmentDto {
  id: string;
  filename: string;
  mime_type: string;
  size_bytes: number;
  url: string;
}

export interface MessageDto {
  id: string;
  channel_id: string;
  author_id: string;
  author_username: string;
  author_display_name: string;
  author_avatar_url?: string | null;
  reply_to_id?: string | null;
  content: string;
  mentions: string[];
  attachments: AttachmentDto[];
  client_nonce?: string | null;
  created_at: string;
  edited_at?: string | null;
  pending?: boolean;
  failed?: boolean;
}

export interface CursorPage<T> {
  items: T[];
  next_before_cursor?: string | null;
  has_more: boolean;
}

export interface ReadStateDto {
  channel_id: string;
  last_read_message_id?: string | null;
  unread_count: number;
  mention_count: number;
}

export interface RelationshipDto {
  target_user: UserProfile;
  kind: RelationshipKind;
  updated_at: string;
}

export interface DmChannelDto {
  id: string;
  name?: string | null;
  is_group: boolean;
  participants: UserProfile[];
  last_message_id?: string | null;
  created_at: string;
}

export interface ThemePreset {
  schema_version: number;
  id: string;
  name: string;
  mode: "dark" | "light" | "system";
  primary_color: string;
  accent_color: string;
  bg_primary: string;
  bg_secondary: string;
  bg_tertiary: string;
  text_primary: string;
  text_muted: string;
  radius_px: number;
  density: "compact" | "cozy" | "spacious";
  font_size_px: number;
  window_opacity: number;
  reduce_motion: boolean;
}

export interface AudioDspConfig {
  input_gain: number;
  output_gain: number;
  noise_suppression: boolean;
  echo_suppression: boolean;
  auto_gain_control: boolean;
  push_to_talk: boolean;
  vad_threshold: number;
}

export interface AudioDeviceInfo {
  id: string;
  name: string;
  is_default: boolean;
}

export interface AudioDeviceInventory {
  inputs: AudioDeviceInfo[];
  outputs: AudioDeviceInfo[];
}

export interface LiveVoiceTelemetry {
  connected: boolean;
  channel_id?: string | null;
  muted: boolean;
  deafened: boolean;
  speaking: boolean;
  mic_level_db: number;
  vad_probability: number;
  stats: {
    rtt_ms: number;
    jitter_ms: number;
    packet_loss_pct: number;
    audio_bitrate_kbps: number;
    video_bitrate_kbps: number;
    candidate_type: string;
  };
}

export interface SystemResourceSnapshot {
  os_caption: string;
  os_build: number;
  supports_per_app_audio_loopback: boolean;
  main_process_private_mb: number;
  main_process_working_set_mb: number;
  webview_children_count: number;
  webview_private_mb: number;
  webview_working_set_mb: number;
  total_private_mb: number;
  total_working_set_mb: number;
}

export interface UpdateNotice {
  version: string;
  notes: string;
  mandatory: boolean;
  manifest_url: string;
}
