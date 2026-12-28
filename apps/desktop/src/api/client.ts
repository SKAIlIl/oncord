import {
  AuthResponse,
  ChannelDto,
  ChannelKind,
  CursorPage,
  DmChannelDto,
  GuildDetailsDto,
  GuildDto,
  MessageDto,
  PresenceStatus,
  ReadStateDto,
  RelationshipDto,
  RoleDto,
  UserProfile,
} from "../types";

export const DEFAULT_CLOUD_SERVER_URL = "https://oncord-signaling.oncord.workers.dev";

export class OncordApiClient {
  public baseUrl: string;
  public accessToken: string | null = null;
  public refreshToken: string | null = null;

  private ws: WebSocket | null = null;
  private reconnectTimer: number | null = null;
  private pingTimer: number | null = null;
  private reconnectAttempt = 0;
  private manualClose = false;
  public lastWsRttMs = 0;

  constructor(baseUrl = DEFAULT_CLOUD_SERVER_URL) {
    this.baseUrl = baseUrl.replace(/\/+$/, "");
  }

  setServerUrl(url: string): void {
    this.baseUrl = url.trim().replace(/\/+$/, "");
  }

  setTokens(access: string | null, refresh: string | null): void {
    this.accessToken = access;
    this.refreshToken = refresh;
  }

  private async request<T>(
    path: string,
    init: RequestInit = {},
    allowRefresh = true
  ): Promise<T> {
    const headers = new Headers(init.headers ?? {});
    if (this.accessToken) {
      headers.set("Authorization", `Bearer ${this.accessToken}`);
    }
    if (!(init.body instanceof FormData) && !headers.has("Content-Type") && init.body) {
      headers.set("Content-Type", "application/json");
    }

    const res = await fetch(`${this.baseUrl}${path}`, {
      ...init,
      headers,
    });

    if (res.status === 401 && allowRefresh && this.refreshToken) {
      const refreshed = await this.tryRefreshSession();
      if (refreshed) {
        return this.request<T>(path, init, false);
      }
    }

    if (!res.ok) {
      let msg = `Lỗi máy chủ (${res.status})`;
      try {
        const errBody = await res.json();
        if (errBody?.error?.message) msg = errBody.error.message;
      } catch {
        // fallback status message
      }
      throw new Error(msg);
    }

    if (res.status === 204) {
      return undefined as T;
    }
    return (await res.json()) as T;
  }

  private async tryRefreshSession(): Promise<boolean> {
    if (!this.refreshToken) return false;
    try {
      const res = await fetch(`${this.baseUrl}/api/v1/auth/refresh`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ refresh_token: this.refreshToken }),
      });
      if (!res.ok) return false;
      const data = (await res.json()) as AuthResponse;
      this.accessToken = data.access_token;
      this.refreshToken = data.refresh_token;
      localStorage.setItem("oncord_access_token", data.access_token);
      localStorage.setItem("oncord_refresh_token", data.refresh_token);
      return true;
    } catch {
      return false;
    }
  }

  // Auth & Profile
  register(payload: {
    username: string;
    email: string;
    password: string;
    display_name?: string;
  }): Promise<AuthResponse> {
    return this.request("/api/v1/auth/register", {
      method: "POST",
      body: JSON.stringify(payload),
    });
  }

  login(payload: { login: string; password: string }): Promise<AuthResponse> {
    return this.request("/api/v1/auth/login", {
      method: "POST",
      body: JSON.stringify({ ...payload, device_name: "Oncord Desktop Windows" }),
    });
  }

  recoverPassword(payload: {
    email: string;
    recovery_code: string;
    new_password: string;
  }): Promise<{ ok: boolean; new_recovery_code: string }> {
    return this.request("/api/v1/auth/recover", {
      method: "POST",
      body: JSON.stringify(payload),
    });
  }

  logout(): Promise<{ ok: boolean }> {
    return this.request("/api/v1/auth/logout", { method: "POST" });
  }

  getMe(): Promise<UserProfile> {
    return this.request("/api/v1/users/me");
  }

  updateMe(payload: {
    display_name?: string;
    status_pref?: PresenceStatus;
    custom_status?: string;
    allow_dms_from_strangers?: boolean;
    p2p_node_addr?: string;
  }): Promise<UserProfile> {
    return this.request("/api/v1/users/me", {
      method: "PATCH",
      body: JSON.stringify(payload),
    });
  }

  addFriendDirectlyToGuild(
    guildId: string,
    targetUserId: string
  ): Promise<{ ok: boolean; guild: GuildDto }> {
    return this.request(`/api/v1/guilds/${guildId}/add-friend`, {
      method: "POST",
      body: JSON.stringify({ target_user_id: targetUserId }),
    });
  }

  searchUsers(q: string): Promise<UserProfile[]> {
    return this.request(`/api/v1/users/search?q=${encodeURIComponent(q)}`);
  }

  // Guilds, Channels, Roles, Invites
  listGuilds(): Promise<GuildDto[]> {
    return this.request("/api/v1/guilds");
  }

  createGuild(name: string, description?: string): Promise<GuildDetailsDto> {
    return this.request("/api/v1/guilds", {
      method: "POST",
      body: JSON.stringify({ name, description }),
    });
  }

  getGuildDetails(guildId: string): Promise<GuildDetailsDto> {
    return this.request(`/api/v1/guilds/${guildId}`);
  }

  deleteGuild(guildId: string, confirmGuildName: string): Promise<{ deleted: boolean }> {
    return this.request(`/api/v1/guilds/${guildId}`, {
      method: "DELETE",
      body: JSON.stringify({ confirm_guild_name: confirmGuildName }),
    });
  }

  transferOwnership(
    guildId: string,
    newOwnerId: string,
    confirmGuildName: string
  ): Promise<GuildDto> {
    return this.request(`/api/v1/guilds/${guildId}/transfer-ownership`, {
      method: "POST",
      body: JSON.stringify({
        new_owner_id: newOwnerId,
        confirm_guild_name: confirmGuildName,
      }),
    });
  }

  leaveGuild(guildId: string): Promise<{ left: boolean }> {
    return this.request(`/api/v1/guilds/${guildId}/leave`, { method: "POST" });
  }

  createInvite(
    guildId: string,
    maxUses?: number,
    expiresInHours = 24
  ): Promise<{ code: string; guild_name: string }> {
    return this.request(`/api/v1/guilds/${guildId}/invites`, {
      method: "POST",
      body: JSON.stringify({
        max_uses: maxUses,
        expires_in_hours: expiresInHours,
      }),
    });
  }

  joinInvite(code: string): Promise<GuildDetailsDto> {
    return this.request(`/api/v1/invites/${encodeURIComponent(code.trim())}/join`, {
      method: "POST",
    });
  }

  createChannel(
    guildId: string,
    payload: {
      category_id?: string | null;
      kind: ChannelKind;
      name: string;
      topic?: string;
      is_private?: boolean;
      allowed_role_ids?: string[];
    }
  ): Promise<ChannelDto> {
    return this.request(`/api/v1/guilds/${guildId}/channels`, {
      method: "POST",
      body: JSON.stringify(payload),
    });
  }

  deleteChannel(channelId: string): Promise<{ deleted: boolean }> {
    return this.request(`/api/v1/channels/${channelId}`, { method: "DELETE" });
  }

  createRole(
    guildId: string,
    payload: { name: string; color: string; permissions_bits: number }
  ): Promise<RoleDto> {
    return this.request(`/api/v1/guilds/${guildId}/roles`, {
      method: "POST",
      body: JSON.stringify(payload),
    });
  }

  assignMemberRoles(
    guildId: string,
    targetUserId: string,
    roleIds: string[]
  ): Promise<{ ok: boolean }> {
    return this.request(`/api/v1/guilds/${guildId}/members/${targetUserId}/roles`, {
      method: "PUT",
      body: JSON.stringify({ role_ids: roleIds }),
    });
  }

  kickMember(guildId: string, targetUserId: string): Promise<{ kicked: boolean }> {
    return this.request(`/api/v1/guilds/${guildId}/members/${targetUserId}`, {
      method: "DELETE",
    });
  }

  moderateVoiceMember(
    guildId: string,
    targetUserId: string,
    serverMute?: boolean
  ): Promise<{ ok: boolean }> {
    return this.request(
      `/api/v1/guilds/${guildId}/members/${targetUserId}/voice-moderation`,
      {
        method: "POST",
        body: JSON.stringify({ server_mute: serverMute }),
      }
    );
  }

  // Messages & Search
  listMessages(
    channelId: string,
    before?: string | null,
    limit = 40
  ): Promise<CursorPage<MessageDto>> {
    const qs = new URLSearchParams({ limit: String(limit) });
    if (before) qs.set("before", before);
    return this.request(`/api/v1/channels/${channelId}/messages?${qs.toString()}`);
  }

  sendMessage(
    channelId: string,
    content: string,
    replyToId?: string | null,
    clientNonce?: string
  ): Promise<MessageDto> {
    return this.request(`/api/v1/channels/${channelId}/messages`, {
      method: "POST",
      body: JSON.stringify({
        content,
        reply_to_id: replyToId ?? null,
        client_nonce: clientNonce,
      }),
    });
  }

  editMessage(channelId: string, messageId: string, content: string): Promise<MessageDto> {
    return this.request(`/api/v1/channels/${channelId}/messages/${messageId}`, {
      method: "PATCH",
      body: JSON.stringify({ content }),
    });
  }

  deleteMessage(channelId: string, messageId: string): Promise<{ deleted: boolean }> {
    return this.request(`/api/v1/channels/${channelId}/messages/${messageId}`, {
      method: "DELETE",
    });
  }

  uploadAttachment(channelId: string, file: File, caption = ""): Promise<MessageDto> {
    const fd = new FormData();
    fd.append("file", file);
    if (caption) fd.append("content", caption);
    return this.request(`/api/v1/channels/${channelId}/attachments`, {
      method: "POST",
      body: fd,
    });
  }

  searchMessages(q: string, guildId?: string | null): Promise<MessageDto[]> {
    const qs = new URLSearchParams({ q });
    if (guildId) qs.set("guild_id", guildId);
    return this.request(`/api/v1/messages/search?${qs.toString()}`);
  }

  listReadStates(): Promise<ReadStateDto[]> {
    return this.request("/api/v1/read-states");
  }

  // Friends & DMs
  listRelationships(): Promise<RelationshipDto[]> {
    return this.request("/api/v1/relationships");
  }

  sendFriendRequest(targetUsername: string): Promise<RelationshipDto> {
    return this.request("/api/v1/relationships", {
      method: "POST",
      body: JSON.stringify({ target_username: targetUsername }),
    });
  }

  acceptFriend(targetUserId: string): Promise<RelationshipDto> {
    return this.request(`/api/v1/relationships/${targetUserId}/accept`, {
      method: "POST",
    });
  }

  blockUser(targetUserId: string): Promise<RelationshipDto> {
    return this.request(`/api/v1/relationships/${targetUserId}/block`, {
      method: "POST",
    });
  }

  removeRelationship(targetUserId: string): Promise<{ removed: boolean }> {
    return this.request(`/api/v1/relationships/${targetUserId}`, {
      method: "DELETE",
    });
  }

  listDms(): Promise<DmChannelDto[]> {
    return this.request("/api/v1/dms");
  }

  createDm(participantIds: string[], groupName?: string): Promise<DmChannelDto> {
    return this.request("/api/v1/dms", {
      method: "POST",
      body: JSON.stringify({
        participant_ids: participantIds,
        group_name: groupName,
      }),
    });
  }

  // System, ICE & Diagnostics
  getRtcConfig(): Promise<{ ice_servers: RTCIceServer[]; sfu_enabled: boolean }> {
    return this.request("/api/v1/rtc/config");
  }

  getServerDiagnostics(): Promise<Record<string, unknown>> {
    return this.request("/api/v1/diagnostics");
  }

  // Real-Time WebSocket with Bounded Exponential Backoff Reconnect & Heartbeat
  connectWebSocket(
    onEvent: (ev: { op: string; d: any }) => void,
    onStateChange: (connected: boolean, rttMs: number) => void
  ): void {
    this.disconnectWebSocket();
    if (!this.accessToken) return;
    this.manualClose = false;

    const wsBase = this.baseUrl.replace(/^http/, "ws");
    const ws = new WebSocket(`${wsBase}/ws?token=${encodeURIComponent(this.accessToken)}`);
    this.ws = ws;

    ws.onopen = () => {
      this.reconnectAttempt = 0;
      onStateChange(true, this.lastWsRttMs);
      this.sendWs({ op: "ping", d: { client_ts_ms: Date.now() } });

      this.pingTimer = window.setInterval(() => {
        this.sendWs({ op: "ping", d: { client_ts_ms: Date.now() } });
      }, 25_000);
    };

    ws.onmessage = (msgEv) => {
      try {
        const parsed = JSON.parse(String(msgEv.data)) as { op: string; d: any };
        if (parsed.op === "pong" && parsed.d?.client_ts_ms) {
          this.lastWsRttMs = Math.max(0, Date.now() - Number(parsed.d.client_ts_ms));
          onStateChange(true, this.lastWsRttMs);
          return;
        }
        onEvent(parsed);
      } catch {
        // ignore malformed frame
      }
    };

    ws.onclose = () => {
      if (this.pingTimer !== null) {
        clearInterval(this.pingTimer);
        this.pingTimer = null;
      }
      onStateChange(false, this.lastWsRttMs);
      if (!this.manualClose && this.accessToken) {
        const delayMs = Math.min(15_000, 1000 * Math.pow(1.8, this.reconnectAttempt));
        this.reconnectAttempt += 1;
        this.reconnectTimer = window.setTimeout(() => {
          this.connectWebSocket(onEvent, onStateChange);
        }, delayMs);
      }
    };
  }

  sendWs(payload: unknown): void {
    if (this.ws && this.ws.readyState === WebSocket.OPEN) {
      this.ws.send(JSON.stringify(payload));
    }
  }

  disconnectWebSocket(): void {
    this.manualClose = true;
    if (this.reconnectTimer !== null) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    if (this.pingTimer !== null) {
      clearInterval(this.pingTimer);
      this.pingTimer = null;
    }
    if (this.ws) {
      this.ws.close();
      this.ws = null;
    }
  }
}

/**
 * Enforces a hard ceiling on in-memory chat messages per active channel view
 * so scrolling or chatting for 12+ hours never bloats JS heap memory!
 */
export const MAX_ACTIVE_CHANNEL_MESSAGES_IN_RAM = 80;

export function trimMessageSlidingWindow(messages: MessageDto[]): MessageDto[] {
  if (messages.length <= MAX_ACTIVE_CHANNEL_MESSAGES_IN_RAM) {
    return messages;
  }
  return messages.slice(messages.length - MAX_ACTIVE_CHANNEL_MESSAGES_IN_RAM);
}
