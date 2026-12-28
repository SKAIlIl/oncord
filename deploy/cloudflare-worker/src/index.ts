/**
 * ONCORD 24/7 GLOBAL CLOUD BACKEND & REAL-TIME GATEWAY
 * Runs 100% on Cloudflare Workers + D1 SQLite + Durable Objects ($0 Free Tier).
 *
 * Provides the complete Discord-like experience:
 * - Global Accounts (PBKDF2-SHA256 + Rotating Sessions + Recovery Codes)
 * - Global Friends, Blocking & 1-1 / Group DMs (including 1-click DM Voice/Screen Calls!)
 * - Community Servers (Guilds), Categories, Channels, 64-bit RBAC Roles, Invites & 1-Click Friend Invites
 * - Persistent Paginated Text Chat & Search
 * - Real-Time WebSocket Hub (`RealtimeHub` Durable Object) coordinating Live Presence &
 *   automatic Iroh P2P NodeAddr discovery so Voice, Video & Screen-Sharing connect
 *   directly across NAT/Internet with ZERO Radmin VPN and ZERO IP/code entry!
 */

export interface Env {
  DB: D1Database;
  REALTIME_HUB: DurableObjectNamespace;
  JWT_SECRET?: string;
  ADMIN_RELEASE_TOKEN?: string;
}

const CORS_HEADERS: Record<string, string> = {
  "Access-Control-Allow-Origin": "*",
  "Access-Control-Allow-Methods": "GET, POST, PUT, PATCH, DELETE, OPTIONS",
  "Access-Control-Allow-Headers": "Content-Type, Authorization, X-Oncord-Release-Token",
};

const Perm = {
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
  ADMINISTRATOR: 1 << 30,
} as const;

const DEFAULT_EVERYONE_PERMS =
  Perm.VIEW_CHANNEL |
  Perm.SEND_MESSAGES |
  Perm.ATTACH_FILES |
  Perm.CREATE_INVITE |
  Perm.CONNECT_VOICE |
  Perm.SPEAK |
  Perm.STREAM_VIDEO |
  Perm.SHARE_SCREEN;

// ============================================================================
// Utilities: Time-Ordered ULID, WebCrypto PBKDF2, HMAC-JWT, JSON Responses
// ============================================================================

const CROCKFORD = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

function newUlid(): string {
  let t = Date.now();
  let timeChars = "";
  for (let i = 9; i >= 0; i--) {
    timeChars = CROCKFORD[t % 32] + timeChars;
    t = Math.floor(t / 32);
  }
  const rnd = new Uint8Array(16);
  crypto.getRandomValues(rnd);
  let randChars = "";
  for (let i = 0; i < 16; i++) {
    randChars += CROCKFORD[rnd[i] & 31];
  }
  return timeChars + randChars;
}

function nowIso(): string {
  return new Date().toISOString();
}

function jsonResp(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), {
    status,
    headers: { "Content-Type": "application/json; charset=utf-8", ...CORS_HEADERS },
  });
}

function errResp(status: number, code: string, message: string): Response {
  return jsonResp({ error: { code, message } }, status);
}

function bufToHex(buf: ArrayBuffer | Uint8Array): string {
  const arr = buf instanceof Uint8Array ? buf : new Uint8Array(buf);
  let out = "";
  for (const b of arr) out += b.toString(16).padStart(2, "0");
  return out;
}

function hexToBuf(hex: string): Uint8Array {
  const arr = new Uint8Array(hex.length / 2);
  for (let i = 0; i < arr.length; i++) {
    arr[i] = parseInt(hex.slice(i * 2, i * 2 + 2), 16);
  }
  return arr;
}

function b64UrlEncode(bytes: Uint8Array): string {
  let bin = "";
  for (const b of bytes) bin += String.fromCharCode(b);
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

function b64UrlDecode(str: string): Uint8Array {
  const pad = str.length % 4 === 0 ? "" : "=".repeat(4 - (str.length % 4));
  const b64 = str.replace(/-/g, "+").replace(/_/g, "/") + pad;
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

async function sha256Hex(text: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text));
  return bufToHex(digest);
}

async function hashSecretPbkdf2(secret: string): Promise<string> {
  const salt = new Uint8Array(16);
  crypto.getRandomValues(salt);
  const keyMat = await crypto.subtle.importKey(
    "raw",
    new TextEncoder().encode(secret),
    { name: "PBKDF2" },
    false,
    ["deriveBits"]
  );
  const bits = await crypto.subtle.deriveBits(
    { name: "PBKDF2", salt, iterations: 100_000, hash: "SHA-256" },
    keyMat,
    256
  );
  return `pbkdf2$100000$${bufToHex(salt)}$${bufToHex(bits)}`;
}

async function verifySecretPbkdf2(secret: string, stored: string): Promise<boolean> {
  const parts = stored.split("$");
  if (parts.length !== 4 || parts[0] !== "pbkdf2") return false;
  const iters = parseInt(parts[1], 10);
  const salt = hexToBuf(parts[2]);
  const expectedHex = parts[3];
  const keyMat = await crypto.subtle.importKey(
    "raw",
    new TextEncoder().encode(secret),
    { name: "PBKDF2" },
    false,
    ["deriveBits"]
  );
  const bits = await crypto.subtle.deriveBits(
    { name: "PBKDF2", salt, iterations: iters, hash: "SHA-256" },
    keyMat,
    256
  );
  const actualHex = bufToHex(bits);
  if (actualHex.length !== expectedHex.length) return false;
  let diff = 0;
  for (let i = 0; i < actualHex.length; i++) {
    diff |= actualHex.charCodeAt(i) ^ expectedHex.charCodeAt(i);
  }
  return diff === 0;
}

async function getOrInitSystemSecret(env: Env, keyName: string): Promise<string> {
  if (keyName === "jwt_secret" && env.JWT_SECRET && env.JWT_SECRET.length >= 32) {
    return env.JWT_SECRET;
  }
  if (keyName === "release_token" && env.ADMIN_RELEASE_TOKEN && env.ADMIN_RELEASE_TOKEN.length >= 24) {
    return env.ADMIN_RELEASE_TOKEN;
  }
  const existing = await env.DB.prepare("SELECT v FROM system_kv WHERE k = ?1")
    .bind(keyName)
    .first<{ v: string }>();
  if (existing?.v) return existing.v;

  const rnd = new Uint8Array(32);
  crypto.getRandomValues(rnd);
  const generated = bufToHex(rnd);
  await env.DB.prepare("INSERT OR IGNORE INTO system_kv (k, v) VALUES (?1, ?2)")
    .bind(keyName, generated)
    .run();
  const finalRow = await env.DB.prepare("SELECT v FROM system_kv WHERE k = ?1")
    .bind(keyName)
    .first<{ v: string }>();
  return finalRow?.v ?? generated;
}

async function signJwt(userId: string, sessionId: string, secret: string): Promise<string> {
  const now = Math.floor(Date.now() / 1000);
  const header = b64UrlEncode(new TextEncoder().encode(JSON.stringify({ alg: "HS256", typ: "JWT" })));
  const payload = b64UrlEncode(
    new TextEncoder().encode(JSON.stringify({ sub: userId, sid: sessionId, iat: now, exp: now + 7200 }))
  );
  const input = `${header}.${payload}`;
  const key = await crypto.subtle.importKey(
    "raw",
    new TextEncoder().encode(secret),
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["sign"]
  );
  const sig = await crypto.subtle.sign("HMAC", key, new TextEncoder().encode(input));
  return `${input}.${b64UrlEncode(new Uint8Array(sig))}`;
}

async function verifyJwt(
  token: string,
  secret: string
): Promise<{ sub: string; sid: string } | null> {
  const parts = token.split(".");
  if (parts.length !== 3) return null;
  const input = `${parts[0]}.${parts[1]}`;
  const key = await crypto.subtle.importKey(
    "raw",
    new TextEncoder().encode(secret),
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["verify"]
  );
  const valid = await crypto.subtle.verify(
    "HMAC",
    key,
    b64UrlDecode(parts[2]),
    new TextEncoder().encode(input)
  );
  if (!valid) return null;
  const claims = JSON.parse(new TextDecoder().decode(b64UrlDecode(parts[1]))) as {
    sub: string;
    sid: string;
    exp: number;
  };
  if (claims.exp <= Math.floor(Date.now() / 1000)) return null;
  return { sub: claims.sub, sid: claims.sid };
}

async function authenticateRequest(
  req: Request,
  env: Env
): Promise<{ userId: string; sessionId: string } | Response> {
  const auth = req.headers.get("Authorization") || "";
  if (!auth.startsWith("Bearer ")) {
    return errResp(401, "unauthorized", "Thiếu thông tin xác thực Bearer token.");
  }
  const secret = await getOrInitSystemSecret(env, "jwt_secret");
  const claims = await verifyJwt(auth.slice(7).trim(), secret);
  if (!claims) {
    return errResp(401, "unauthorized", "Phiên đăng nhập không hợp lệ hoặc đã hết hạn.");
  }
  const sess = await env.DB.prepare(
    "SELECT id FROM auth_sessions WHERE id = ?1 AND user_id = ?2 AND revoked_at IS NULL"
  )
    .bind(claims.sid, claims.sub)
    .first();
  if (!sess) {
    return errResp(401, "unauthorized", "Phiên đăng nhập đã bị thu hồi.");
  }
  return { userId: claims.sub, sessionId: claims.sid };
}

// ============================================================================
// Hub Broadcast Helper (Worker -> Durable Object RealtimeHub)
// ============================================================================

async function hubBroadcast(
  env: Env,
  targetUserIds: string[] | "ALL",
  event: { op: string; d: unknown }
): Promise<void> {
  try {
    const id = env.REALTIME_HUB.idFromName("global-oncord-hub-v1");
    const stub = env.REALTIME_HUB.get(id);
    await stub.fetch("https://hub.internal/broadcast", {
      method: "POST",
      body: JSON.stringify({ targets: targetUserIds, event }),
    });
  } catch {
    // Non-fatal if no active WS listeners
  }
}

async function getLiveSnapshotFromHub(env: Env): Promise<{
  onlineUsers: Record<string, { status: string; custom_status: string | null; active_voice_channel_id: string | null }>;
  voiceRooms: Record<string, any[]>;
}> {
  try {
    const id = env.REALTIME_HUB.idFromName("global-oncord-hub-v1");
    const stub = env.REALTIME_HUB.get(id);
    const res = await stub.fetch("https://hub.internal/state");
    if (res.ok) return await res.json();
  } catch {
    // fallback empty
  }
  return { onlineUsers: {}, voiceRooms: {} };
}

// ============================================================================
// Domain Loaders & RBAC Helpers
// ============================================================================

async function loadUserProfile(
  env: Env,
  userId: string,
  includeEmail = false,
  onlineLookup?: Record<string, { status: string; custom_status: string | null; active_voice_channel_id: string | null }>
) {
  const row = await env.DB.prepare(
    "SELECT id, username, display_name, email, avatar_url, status_pref, custom_status, p2p_node_addr, created_at FROM users WHERE id = ?1"
  )
    .bind(userId)
    .first<any>();
  if (!row) return null;

  const live = onlineLookup ? onlineLookup[row.id] : undefined;
  return {
    id: row.id,
    username: row.username,
    display_name: row.display_name,
    email: includeEmail ? row.email : null,
    avatar_url: row.avatar_url,
    status: live ? live.status : "offline",
    custom_status: live?.custom_status ?? row.custom_status,
    active_voice_channel_id: live?.active_voice_channel_id ?? null,
    p2p_node_addr: row.p2p_node_addr ?? null,
    created_at: row.created_at,
  };
}

async function getChannelContextAndPerms(
  env: Env,
  channelId: string,
  userId: string
): Promise<{ guildId: string | null; kind: string; perms: number; memberIds: string[] } | null> {
  const ch = await env.DB.prepare("SELECT id, guild_id, kind, is_private FROM channels WHERE id = ?1")
    .bind(channelId)
    .first<any>();
  if (!ch) return null;

  if (!ch.guild_id) {
    const parts = await env.DB.prepare("SELECT user_id FROM dm_participants WHERE channel_id = ?1")
      .bind(channelId)
      .all<{ user_id: string }>();
    const pids = (parts.results || []).map((r) => r.user_id);
    if (!pids.includes(userId)) return null;

    // Check block in 1-1 DM
    let blocked = false;
    for (const oid of pids) {
      if (oid === userId) continue;
      const b = await env.DB.prepare(
        "SELECT 1 FROM relationships WHERE ((user_id = ?1 AND target_id = ?2) OR (user_id = ?2 AND target_id = ?1)) AND kind = 'blocked' LIMIT 1"
      )
        .bind(userId, oid)
        .first();
      if (b) blocked = true;
    }

    let dmPerms =
      Perm.VIEW_CHANNEL | Perm.CONNECT_VOICE | Perm.SPEAK | Perm.STREAM_VIDEO | Perm.SHARE_SCREEN;
    if (!blocked) dmPerms |= Perm.SEND_MESSAGES | Perm.ATTACH_FILES;
    return { guildId: null, kind: ch.kind, perms: dmPerms, memberIds: pids };
  }

  const guild = await env.DB.prepare("SELECT owner_id FROM guilds WHERE id = ?1")
    .bind(ch.guild_id)
    .first<{ owner_id: string }>();
  if (!guild) return null;

  const membersRes = await env.DB.prepare("SELECT user_id FROM guild_members WHERE guild_id = ?1")
    .bind(ch.guild_id)
    .all<{ user_id: string }>();
  const memberIds = (membersRes.results || []).map((m) => m.user_id);
  if (!memberIds.includes(userId)) return null;

  if (guild.owner_id === userId) {
    return { guildId: ch.guild_id, kind: ch.kind, perms: 0x7fffffff, memberIds };
  }

  const everyoneRole = await env.DB.prepare(
    "SELECT id, permissions_bits FROM roles WHERE guild_id = ?1 AND is_everyone = 1"
  )
    .bind(ch.guild_id)
    .first<{ id: string; permissions_bits: number }>();

  let bits = everyoneRole?.permissions_bits ?? DEFAULT_EVERYONE_PERMS;
  const userRoles = await env.DB.prepare(
    "SELECT r.id, r.permissions_bits FROM member_roles mr JOIN roles r ON r.id = mr.role_id WHERE mr.guild_id = ?1 AND mr.user_id = ?2"
  )
    .bind(ch.guild_id, userId)
    .all<{ id: string; permissions_bits: number }>();

  const myRoleIds = new Set<string>();
  for (const r of userRoles.results || []) {
    myRoleIds.add(r.id);
    bits |= r.permissions_bits;
  }
  if ((bits & Perm.ADMINISTRATOR) !== 0) {
    return { guildId: ch.guild_id, kind: ch.kind, perms: 0x7fffffff, memberIds };
  }

  const ows = await env.DB.prepare(
    "SELECT target_kind, target_id, allow_bits, deny_bits FROM channel_overwrites WHERE channel_id = ?1"
  )
    .bind(channelId)
    .all<any>();

  for (const ow of ows.results || []) {
    if (ow.target_kind === "role" && ow.target_id === everyoneRole?.id) {
      bits = (bits & ~ow.deny_bits) | ow.allow_bits;
    }
  }
  let rAllow = 0;
  let rDeny = 0;
  for (const ow of ows.results || []) {
    if (ow.target_kind === "role" && myRoleIds.has(ow.target_id)) {
      rAllow |= ow.allow_bits;
      rDeny |= ow.deny_bits;
    }
  }
  bits = (bits & ~rDeny) | rAllow;
  for (const ow of ows.results || []) {
    if (ow.target_kind === "member" && ow.target_id === userId) {
      bits = (bits & ~ow.deny_bits) | ow.allow_bits;
    }
  }

  return { guildId: ch.guild_id, kind: ch.kind, perms: bits, memberIds };
}

async function getGuildPerms(env: Env, guildId: string, userId: string): Promise<number | null> {
  const guild = await env.DB.prepare("SELECT owner_id FROM guilds WHERE id = ?1")
    .bind(guildId)
    .first<{ owner_id: string }>();
  if (!guild) return null;
  const mem = await env.DB.prepare(
    "SELECT 1 FROM guild_members WHERE guild_id = ?1 AND user_id = ?2"
  )
    .bind(guildId, userId)
    .first();
  if (!mem) return null;
  if (guild.owner_id === userId) return 0x7fffffff;

  const ev = await env.DB.prepare(
    "SELECT permissions_bits FROM roles WHERE guild_id = ?1 AND is_everyone = 1"
  )
    .bind(guildId)
    .first<{ permissions_bits: number }>();
  let bits = ev?.permissions_bits ?? DEFAULT_EVERYONE_PERMS;
  const rs = await env.DB.prepare(
    "SELECT r.permissions_bits FROM member_roles mr JOIN roles r ON r.id = mr.role_id WHERE mr.guild_id = ?1 AND mr.user_id = ?2"
  )
    .bind(guildId, userId)
    .all<{ permissions_bits: number }>();
  for (const r of rs.results || []) bits |= r.permissions_bits;
  if ((bits & Perm.ADMINISTRATOR) !== 0) return 0x7fffffff;
  return bits;
}

async function loadGuildDto(env: Env, guildId: string) {
  const g = await env.DB.prepare(
    "SELECT g.*, (SELECT COUNT(*) FROM guild_members gm WHERE gm.guild_id = g.id) AS member_count FROM guilds g WHERE g.id = ?1"
  )
    .bind(guildId)
    .first<any>();
  if (!g) return null;
  return {
    id: g.id,
    owner_id: g.owner_id,
    name: g.name,
    description: g.description,
    icon_url: g.icon_url,
    member_count: Number(g.member_count || 1),
    created_at: g.created_at,
  };
}

async function loadMessageDto(env: Env, messageId: string) {
  const m = await env.DB.prepare(
    `SELECT m.id, m.channel_id, m.author_id, u.username, u.display_name, u.avatar_url,
            m.reply_to_id, m.content, m.client_nonce, m.created_at, m.edited_at
     FROM messages m JOIN users u ON u.id = m.author_id
     WHERE m.id = ?1 AND m.deleted_at IS NULL`
  )
    .bind(messageId)
    .first<any>();
  if (!m) return null;
  const men = await env.DB.prepare(
    "SELECT mentioned_user_id FROM message_mentions WHERE message_id = ?1"
  )
    .bind(messageId)
    .all<{ mentioned_user_id: string }>();
  return {
    id: m.id,
    channel_id: m.channel_id,
    author_id: m.author_id,
    author_username: m.username,
    author_display_name: m.display_name,
    author_avatar_url: m.avatar_url,
    reply_to_id: m.reply_to_id,
    content: m.content,
    mentions: (men.results || []).map((x) => x.mentioned_user_id),
    attachments: [],
    client_nonce: m.client_nonce,
    created_at: m.created_at,
    edited_at: m.edited_at,
  };
}

// ============================================================================
// Main Worker HTTP & WebSocket Entry
// ============================================================================

export default {
  async fetch(req: Request, env: Env): Promise<Response> {
    if (req.method === "OPTIONS") {
      return new Response(null, { status: 204, headers: CORS_HEADERS });
    }

    const url = new URL(req.url);
    const path = url.pathname;

    try {
      // 1. Health Check
      if (path === "/healthz") {
        return jsonResp({
          status: "healthy",
          service: "Oncord Global Cloud (Cloudflare D1 + Durable Hub + Iroh P2P)",
          version: "0.3.0",
          ts: Math.floor(Date.now() / 1000),
        });
      }

      // 2. Real-Time WebSocket Upgrade (`/ws?token=...`)
      if (path === "/ws") {
        const token = url.searchParams.get("token") || "";
        const secret = await getOrInitSystemSecret(env, "jwt_secret");
        const claims = await verifyJwt(token.trim(), secret);
        if (!claims) return errResp(401, "unauthorized", "WebSocket token không hợp lệ.");

        const user = await env.DB.prepare(
          "SELECT id, username, display_name, status_pref, custom_status, p2p_node_addr FROM users WHERE id = ?1"
        )
          .bind(claims.sub)
          .first<any>();
        if (!user) return errResp(401, "unauthorized", "Người dùng không tồn tại.");

        const hubId = env.REALTIME_HUB.idFromName("global-oncord-hub-v1");
        const stub = env.REALTIME_HUB.get(hubId);
        const forwardHeaders = new Headers(req.headers);
        forwardHeaders.set("X-Oncord-User", encodeURIComponent(JSON.stringify(user)));
        forwardHeaders.set("X-Oncord-Session-Id", claims.sid);
        return stub.fetch(new Request("https://hub.internal/ws", { headers: forwardHeaders }));
      }

      // 3. Auto-Update Feed (`/api/v1/updates/latest.json` & `/api/v1/updates/publish`)
      if (path === "/api/v1/updates/latest.json" && req.method === "GET") {
        const latest = await env.DB.prepare(
          "SELECT * FROM app_releases ORDER BY published_at DESC LIMIT 1"
        ).first<any>();
        if (!latest) return new Response(null, { status: 204, headers: CORS_HEADERS });

        const rows = await env.DB.prepare("SELECT * FROM app_releases WHERE version = ?1")
          .bind(latest.version)
          .all<any>();
        const platforms: Record<string, any> = {};
        for (const r of rows.results || []) {
          platforms[r.platform] = {
            url: r.download_url,
            signature: r.signature,
            sha256: r.sha256,
          };
        }
        return jsonResp({
          version: latest.version,
          notes: latest.notes,
          pub_date: latest.published_at,
          mandatory: Boolean(latest.mandatory),
          platforms,
        });
      }

      if (path === "/api/v1/updates/publish" && req.method === "POST") {
        const expectedToken = await getOrInitSystemSecret(env, "release_token");
        const provided = req.headers.get("x-oncord-release-token") || "";
        if (!provided || provided !== expectedToken) {
          return errResp(401, "unauthorized", "Mã phát hành bản cập nhật không hợp lệ.");
        }
        const body = (await req.json()) as any;
        const pubDate = nowIso();
        await env.DB.prepare(
          `INSERT OR REPLACE INTO app_releases
           (version, platform, notes, mandatory, download_url, signature, sha256, published_at)
           VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)`
        )
          .bind(
            body.version,
            body.platform || "windows-x86_64",
            body.notes || "Bản cập nhật mới cho Oncord",
            body.mandatory ? 1 : 0,
            body.download_url,
            body.signature || "",
            body.sha256 || "",
            pubDate
          )
          .run();

        await hubBroadcast(env, "ALL", {
          op: "system_update_available",
          d: {
            version: body.version,
            notes: body.notes || "",
            mandatory: Boolean(body.mandatory),
            manifest_url: "/api/v1/updates/latest.json",
          },
        });
        return jsonResp({ ok: true, version: body.version, pub_date: pubDate });
      }

      // 4. Auth Endpoints (`register`, `login`, `refresh`, `recover`)
      if (path === "/api/v1/auth/register" && req.method === "POST") {
        const body = (await req.json()) as any;
        const username = String(body.username || "").trim();
        const email = String(body.email || "").trim().toLowerCase();
        const password = String(body.password || "");
        if (username.length < 3 || username.length > 28 || !/^[a-zA-Z0-9_.-]+$/.test(username)) {
          return errResp(400, "bad_request", "Tên người dùng phải từ 3-28 ký tự (chữ không dấu, số, _, ., -).");
        }
        if (!email.includes("@") || password.length < 8) {
          return errResp(400, "bad_request", "Email không hợp lệ hoặc mật khẩu dưới 8 ký tự.");
        }
        const dup = await env.DB.prepare(
          "SELECT 1 FROM users WHERE username = ?1 OR email = ?2 LIMIT 1"
        )
          .bind(username, email)
          .first();
        if (dup) {
          return errResp(409, "conflict", "Tên người dùng hoặc email này đã được đăng ký.");
        }

        const userId = newUlid();
        const displayName = String(body.display_name || username).trim().slice(0, 48) || username;
        const pwHash = await hashSecretPbkdf2(password);
        const rndRec = new Uint8Array(8);
        crypto.getRandomValues(rndRec);
        const recHex = bufToHex(rndRec).toUpperCase();
        const recoveryCode = `ONC-${recHex.slice(0, 4)}-${recHex.slice(4, 8)}-${recHex.slice(8, 12)}-${recHex.slice(12, 16)}`;
        const recHash = await hashSecretPbkdf2(recoveryCode);
        const now = nowIso();

        const sid = newUlid();
        const rawRefresh = b64UrlEncode(crypto.getRandomValues(new Uint8Array(32)));
        const refreshHash = await sha256Hex(rawRefresh);
        const expires = new Date(Date.now() + 30 * 86400 * 1000).toISOString();

        await env.DB.batch([
          env.DB.prepare(
            `INSERT INTO users (id, username, email, display_name, password_hash, recovery_code_hash, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)`
          ).bind(userId, username, email, displayName, pwHash, recHash, now),
          env.DB.prepare(
            `INSERT INTO auth_sessions (id, user_id, refresh_token_hash, device_name, created_at, expires_at)
             VALUES (?1, ?2, ?3, 'Oncord Desktop', ?4, ?5)`
          ).bind(sid, userId, refreshHash, now, expires),
        ]);

        const secret = await getOrInitSystemSecret(env, "jwt_secret");
        const accessToken = await signJwt(userId, sid, secret);
        const user = await loadUserProfile(env, userId, true);
        return jsonResp({
          access_token: accessToken,
          refresh_token: rawRefresh,
          expires_in_secs: 7200,
          recovery_code: recoveryCode,
          user,
        });
      }

      if (path === "/api/v1/auth/login" && req.method === "POST") {
        const body = (await req.json()) as any;
        const login = String(body.login || "").trim();
        const password = String(body.password || "");
        const row = await env.DB.prepare(
          "SELECT id, password_hash FROM users WHERE username = ?1 OR email = ?2"
        )
          .bind(login, login.toLowerCase())
          .first<{ id: string; password_hash: string }>();
        if (!row || !(await verifySecretPbkdf2(password, row.password_hash))) {
          return errResp(401, "unauthorized", "Tài khoản hoặc mật khẩu không chính xác.");
        }

        const sid = newUlid();
        const rawRefresh = b64UrlEncode(crypto.getRandomValues(new Uint8Array(32)));
        const refreshHash = await sha256Hex(rawRefresh);
        const now = nowIso();
        const expires = new Date(Date.now() + 30 * 86400 * 1000).toISOString();

        await env.DB.prepare(
          `INSERT INTO auth_sessions (id, user_id, refresh_token_hash, device_name, created_at, expires_at)
           VALUES (?1, ?2, ?3, ?4, ?5, ?6)`
        )
          .bind(sid, row.id, refreshHash, body.device_name || "Oncord Desktop", now, expires)
          .run();

        const secret = await getOrInitSystemSecret(env, "jwt_secret");
        const accessToken = await signJwt(row.id, sid, secret);
        const live = await getLiveSnapshotFromHub(env);
        const user = await loadUserProfile(env, row.id, true, live.onlineUsers);
        return jsonResp({
          access_token: accessToken,
          refresh_token: rawRefresh,
          expires_in_secs: 7200,
          recovery_code: null,
          user,
        });
      }

      if (path === "/api/v1/auth/refresh" && req.method === "POST") {
        const body = (await req.json()) as any;
        const oldHash = await sha256Hex(String(body.refresh_token || "").trim());
        const now = nowIso();
        const found = await env.DB.prepare(
          "SELECT id, user_id, device_name FROM auth_sessions WHERE refresh_token_hash = ?1 AND revoked_at IS NULL AND expires_at > ?2"
        )
          .bind(oldHash, now)
          .first<any>();
        if (!found) return errResp(401, "unauthorized", "Phiên đăng nhập đã hết hạn.");

        const newSid = newUlid();
        const newRaw = b64UrlEncode(crypto.getRandomValues(new Uint8Array(32)));
        const newHash = await sha256Hex(newRaw);
        const expires = new Date(Date.now() + 30 * 86400 * 1000).toISOString();

        await env.DB.batch([
          env.DB.prepare("UPDATE auth_sessions SET revoked_at = ?1 WHERE id = ?2").bind(now, found.id),
          env.DB.prepare(
            "INSERT INTO auth_sessions (id, user_id, refresh_token_hash, device_name, created_at, expires_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)"
          ).bind(newSid, found.user_id, newHash, found.device_name, now, expires),
        ]);

        const secret = await getOrInitSystemSecret(env, "jwt_secret");
        const accessToken = await signJwt(found.user_id, newSid, secret);
        const user = await loadUserProfile(env, found.user_id, true);
        return jsonResp({
          access_token: accessToken,
          refresh_token: newRaw,
          expires_in_secs: 7200,
          recovery_code: null,
          user,
        });
      }

      if (path === "/api/v1/auth/recover" && req.method === "POST") {
        const body = (await req.json()) as any;
        const email = String(body.email || "").trim().toLowerCase();
        const newPw = String(body.new_password || "");
        if (newPw.length < 8) return errResp(400, "bad_request", "Mật khẩu mới tối thiểu 8 ký tự.");

        const row = await env.DB.prepare(
          "SELECT id, recovery_code_hash FROM users WHERE email = ?1"
        )
          .bind(email)
          .first<{ id: string; recovery_code_hash: string }>();
        if (!row || !(await verifySecretPbkdf2(String(body.recovery_code || "").trim(), row.recovery_code_hash))) {
          return errResp(401, "unauthorized", "Email hoặc mã khôi phục không hợp lệ.");
        }

        const pwHash = await hashSecretPbkdf2(newPw);
        const rndRec = crypto.getRandomValues(new Uint8Array(8));
        const recHex = bufToHex(rndRec).toUpperCase();
        const nextRec = `ONC-${recHex.slice(0, 4)}-${recHex.slice(4, 8)}-${recHex.slice(8, 12)}-${recHex.slice(12, 16)}`;
        const recHash = await hashSecretPbkdf2(nextRec);
        const now = nowIso();

        await env.DB.batch([
          env.DB.prepare("UPDATE users SET password_hash = ?1, recovery_code_hash = ?2, updated_at = ?3 WHERE id = ?4")
            .bind(pwHash, recHash, now, row.id),
          env.DB.prepare("UPDATE auth_sessions SET revoked_at = ?1 WHERE user_id = ?2 AND revoked_at IS NULL")
            .bind(now, row.id),
        ]);
        return jsonResp({ ok: true, new_recovery_code: nextRec });
      }

      // ======================================================================
      // Authenticated Routes Below
      // ======================================================================
      const auth = await authenticateRequest(req, env);
      if (auth instanceof Response) return auth;
      const { userId, sessionId } = auth;

      if (path === "/api/v1/auth/logout" && req.method === "POST") {
        await env.DB.prepare("UPDATE auth_sessions SET revoked_at = ?1 WHERE id = ?2")
          .bind(nowIso(), sessionId)
          .run();
        return jsonResp({ ok: true });
      }

      if (path === "/api/v1/users/me" && req.method === "GET") {
        const live = await getLiveSnapshotFromHub(env);
        return jsonResp(await loadUserProfile(env, userId, true, live.onlineUsers));
      }

      if (path === "/api/v1/users/me" && req.method === "PATCH") {
        const body = (await req.json()) as any;
        const now = nowIso();
        if (typeof body.display_name === "string" && body.display_name.trim()) {
          await env.DB.prepare("UPDATE users SET display_name = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(body.display_name.trim().slice(0, 48), now, userId)
            .run();
        }
        if (typeof body.status_pref === "string") {
          await env.DB.prepare("UPDATE users SET status_pref = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(body.status_pref, now, userId)
            .run();
        }
        if (body.custom_status !== undefined) {
          const cs = String(body.custom_status || "").trim().slice(0, 100) || null;
          await env.DB.prepare("UPDATE users SET custom_status = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(cs, now, userId)
            .run();
        }
        if (typeof body.p2p_node_addr === "string") {
          await env.DB.prepare("UPDATE users SET p2p_node_addr = ?1, updated_at = ?2 WHERE id = ?3")
            .bind(body.p2p_node_addr, now, userId)
            .run();
        }
        const live = await getLiveSnapshotFromHub(env);
        return jsonResp(await loadUserProfile(env, userId, true, live.onlineUsers));
      }

      if (path === "/api/v1/users/search" && req.method === "GET") {
        const q = (url.searchParams.get("q") || "").trim();
        if (!q) return jsonResp([]);
        const like = `%${q.replace(/%/g, "")}%`;
        const rows = await env.DB.prepare(
          "SELECT id FROM users WHERE id != ?1 AND (username LIKE ?2 OR display_name LIKE ?2) LIMIT 20"
        )
          .bind(userId, like)
          .all<{ id: string }>();
        const live = await getLiveSnapshotFromHub(env);
        const profiles = [];
        for (const r of rows.results || []) {
          const p = await loadUserProfile(env, r.id, false, live.onlineUsers);
          if (p) profiles.push(p);
        }
        return jsonResp(profiles);
      }

      // Friends & Blocking
      if (path === "/api/v1/relationships" && req.method === "GET") {
        const rows = await env.DB.prepare(
          "SELECT target_id, kind, updated_at FROM relationships WHERE user_id = ?1 ORDER BY updated_at DESC"
        )
          .bind(userId)
          .all<any>();
        const live = await getLiveSnapshotFromHub(env);
        const out = [];
        for (const r of rows.results || []) {
          const u = await loadUserProfile(env, r.target_id, false, live.onlineUsers);
          if (u) out.push({ target_user: u, kind: r.kind, updated_at: r.updated_at });
        }
        return jsonResp(out);
      }

      if (path === "/api/v1/relationships" && req.method === "POST") {
        const body = (await req.json()) as any;
        const uname = String(body.target_username || "").trim();
        const target = await env.DB.prepare("SELECT id FROM users WHERE username = ?1")
          .bind(uname)
          .first<{ id: string }>();
        if (!target) return errResp(404, "not_found", `Không tìm thấy người dùng @${uname}.`);
        if (target.id === userId) return errResp(400, "bad_request", "Không thể kết bạn với chính mình.");

        const their = await env.DB.prepare(
          "SELECT kind FROM relationships WHERE user_id = ?1 AND target_id = ?2"
        )
          .bind(target.id, userId)
          .first<{ kind: string }>();
        if (their?.kind === "blocked") return errResp(403, "forbidden", "Không thể gửi lời mời tới người dùng này.");

        const mine = await env.DB.prepare(
          "SELECT kind FROM relationships WHERE user_id = ?1 AND target_id = ?2"
        )
          .bind(userId, target.id)
          .first<{ kind: string }>();

        const now = nowIso();
        let resultingKind = "pending_outgoing";
        if (mine?.kind === "friend") {
          resultingKind = "friend";
        } else if (mine?.kind === "pending_incoming") {
          resultingKind = "friend";
          await env.DB.batch([
            env.DB.prepare("UPDATE relationships SET kind = 'friend', updated_at = ?1 WHERE user_id = ?2 AND target_id = ?3").bind(now, userId, target.id),
            env.DB.prepare("UPDATE relationships SET kind = 'friend', updated_at = ?1 WHERE user_id = ?2 AND target_id = ?3").bind(now, target.id, userId),
          ]);
        } else {
          await env.DB.batch([
            env.DB.prepare("INSERT OR REPLACE INTO relationships (user_id, target_id, kind, updated_at) VALUES (?1, ?2, 'pending_outgoing', ?3)").bind(userId, target.id, now),
            env.DB.prepare("INSERT OR REPLACE INTO relationships (user_id, target_id, kind, updated_at) VALUES (?1, ?2, 'pending_incoming', ?3)").bind(target.id, userId, now),
          ]);
        }

        const live = await getLiveSnapshotFromHub(env);
        const myProfile = await loadUserProfile(env, userId, false, live.onlineUsers);
        const targetProfile = await loadUserProfile(env, target.id, false, live.onlineUsers);

        await hubBroadcast(env, [target.id], {
          op: "relationship_updated",
          d: {
            target_user: myProfile,
            kind: resultingKind === "friend" ? "friend" : "pending_incoming",
            updated_at: now,
          },
        });
        return jsonResp({ target_user: targetProfile, kind: resultingKind, updated_at: now });
      }

      const relAcceptMatch = path.match(/^\/api\/v1\/relationships\/([^/]+)\/accept$/);
      if (relAcceptMatch && req.method === "POST") {
        const targetId = relAcceptMatch[1];
        const now = nowIso();
        await env.DB.batch([
          env.DB.prepare("UPDATE relationships SET kind = 'friend', updated_at = ?1 WHERE user_id = ?2 AND target_id = ?3").bind(now, userId, targetId),
          env.DB.prepare("UPDATE relationships SET kind = 'friend', updated_at = ?1 WHERE user_id = ?2 AND target_id = ?3").bind(now, targetId, userId),
        ]);
        const live = await getLiveSnapshotFromHub(env);
        const myProfile = await loadUserProfile(env, userId, false, live.onlineUsers);
        const targetProfile = await loadUserProfile(env, targetId, false, live.onlineUsers);
        await hubBroadcast(env, [targetId], {
          op: "relationship_updated",
          d: { target_user: myProfile, kind: "friend", updated_at: now },
        });
        return jsonResp({ target_user: targetProfile, kind: "friend", updated_at: now });
      }

      const relBlockMatch = path.match(/^\/api\/v1\/relationships\/([^/]+)\/block$/);
      if (relBlockMatch && req.method === "POST") {
        const targetId = relBlockMatch[1];
        const now = nowIso();
        await env.DB.batch([
          env.DB.prepare("INSERT OR REPLACE INTO relationships (user_id, target_id, kind, updated_at) VALUES (?1, ?2, 'blocked', ?3)").bind(userId, targetId, now),
          env.DB.prepare("DELETE FROM relationships WHERE user_id = ?1 AND target_id = ?2 AND kind != 'blocked'").bind(targetId, userId),
        ]);
        await hubBroadcast(env, [targetId], {
          op: "relationship_removed",
          d: { target_user_id: userId },
        });
        const targetProfile = await loadUserProfile(env, targetId, false);
        return jsonResp({ target_user: targetProfile, kind: "blocked", updated_at: now });
      }

      const relDelMatch = path.match(/^\/api\/v1\/relationships\/([^/]+)$/);
      if (relDelMatch && req.method === "DELETE") {
        const targetId = relDelMatch[1];
        await env.DB.batch([
          env.DB.prepare("DELETE FROM relationships WHERE user_id = ?1 AND target_id = ?2").bind(userId, targetId),
          env.DB.prepare("DELETE FROM relationships WHERE user_id = ?1 AND target_id = ?2 AND kind != 'blocked'").bind(targetId, userId),
        ]);
        await hubBroadcast(env, [targetId], {
          op: "relationship_removed",
          d: { target_user_id: userId },
        });
        return jsonResp({ removed: true });
      }

      // Direct Messages & Group DMs
      if (path === "/api/v1/dms" && req.method === "GET") {
        const rows = await env.DB.prepare(
          "SELECT c.id, c.kind, c.name, c.created_at FROM dm_participants dp JOIN channels c ON c.id = dp.channel_id WHERE dp.user_id = ?1 ORDER BY c.id DESC"
        )
          .bind(userId)
          .all<any>();
        const live = await getLiveSnapshotFromHub(env);
        const out = [];
        for (const c of rows.results || []) {
          const ps = await env.DB.prepare("SELECT user_id FROM dm_participants WHERE channel_id = ?1")
            .bind(c.id)
            .all<{ user_id: string }>();
          const participants = [];
          for (const p of ps.results || []) {
            const u = await loadUserProfile(env, p.user_id, false, live.onlineUsers);
            if (u) participants.push(u);
          }
          out.push({
            id: c.id,
            name: c.kind === "group_dm" ? c.name : null,
            is_group: c.kind === "group_dm",
            participants,
            last_message_id: null,
            created_at: c.created_at,
          });
        }
        return jsonResp(out);
      }

      if (path === "/api/v1/dms" && req.method === "POST") {
        const body = (await req.json()) as any;
        const others: string[] = Array.from(
          new Set((body.participant_ids || []).filter((id: string) => id && id !== userId))
        );
        if (others.length === 0) return errResp(400, "bad_request", "Thiếu người nhận tin nhắn.");

        const isGroup = others.length > 1;
        let cid = "";
        if (!isGroup) {
          const existing = await env.DB.prepare(
            `SELECT c.id FROM channels c
             JOIN dm_participants p1 ON p1.channel_id = c.id AND p1.user_id = ?1
             JOIN dm_participants p2 ON p2.channel_id = c.id AND p2.user_id = ?2
             WHERE c.kind = 'dm' LIMIT 1`
          )
            .bind(userId, others[0])
            .first<{ id: string }>();
          if (existing) cid = existing.id;
        }

        const now = nowIso();
        if (!cid) {
          cid = newUlid();
          const stmts = [
            env.DB.prepare(
              "INSERT INTO channels (id, guild_id, kind, name, is_private, created_at) VALUES (?1, NULL, ?2, ?3, 1, ?4)"
            ).bind(cid, isGroup ? "group_dm" : "dm", body.group_name || (isGroup ? "Nhóm Trò Chuyện" : "DM"), now),
            env.DB.prepare("INSERT INTO dm_participants (channel_id, user_id, joined_at) VALUES (?1, ?2, ?3)").bind(cid, userId, now),
          ];
          for (const oid of others) {
            stmts.push(
              env.DB.prepare("INSERT INTO dm_participants (channel_id, user_id, joined_at) VALUES (?1, ?2, ?3)").bind(cid, oid, now)
            );
          }
          await env.DB.batch(stmts);
        }

        const live = await getLiveSnapshotFromHub(env);
        const allIds = [userId, ...others];
        const participants = [];
        for (const uid of allIds) {
          const u = await loadUserProfile(env, uid, false, live.onlineUsers);
          if (u) participants.push(u);
        }
        const dto = {
          id: cid,
          name: isGroup ? body.group_name || "Nhóm Trò Chuyện" : null,
          is_group: isGroup,
          participants,
          last_message_id: null,
          created_at: now,
        };
        await hubBroadcast(env, allIds, { op: "dm_channel_created", d: dto });
        return jsonResp(dto);
      }

      // Guilds (Community Servers)
      if (path === "/api/v1/guilds" && req.method === "GET") {
        const rows = await env.DB.prepare(
          "SELECT guild_id FROM guild_members WHERE user_id = ?1 ORDER BY joined_at ASC"
        )
          .bind(userId)
          .all<{ guild_id: string }>();
        const guilds = [];
        for (const r of rows.results || []) {
          const g = await loadGuildDto(env, r.guild_id);
          if (g) guilds.push(g);
        }
        return jsonResp(guilds);
      }

      if (path === "/api/v1/guilds" && req.method === "POST") {
        const body = (await req.json()) as any;
        const name = String(body.name || "").trim();
        if (name.length < 2 || name.length > 80) {
          return errResp(400, "bad_request", "Tên máy chủ phải từ 2 đến 80 ký tự.");
        }
        const guildId = newUlid();
        const roleId = newUlid();
        const cat1 = newUlid();
        const cat2 = newUlid();
        const chText = newUlid();
        const chVoice = newUlid();
        const now = nowIso();

        await env.DB.batch([
          env.DB.prepare("INSERT INTO guilds (id, owner_id, name, description, created_at) VALUES (?1, ?2, ?3, ?4, ?5)")
            .bind(guildId, userId, name, body.description || null, now),
          env.DB.prepare("INSERT INTO roles (id, guild_id, name, color, position, permissions_bits, is_everyone, created_at) VALUES (?1, ?2, '@everyone', '#94a3b8', 0, ?3, 1, ?4)")
            .bind(roleId, guildId, DEFAULT_EVERYONE_PERMS, now),
          env.DB.prepare("INSERT INTO guild_members (guild_id, user_id, joined_at) VALUES (?1, ?2, ?3)")
            .bind(guildId, userId, now),
          env.DB.prepare("INSERT INTO categories (id, guild_id, name, position) VALUES (?1, ?2, 'Kênh Văn Bản', 0)")
            .bind(cat1, guildId),
          env.DB.prepare("INSERT INTO categories (id, guild_id, name, position) VALUES (?1, ?2, 'Phòng Thoại & Chia Sẻ MH', 1)")
            .bind(cat2, guildId),
          env.DB.prepare("INSERT INTO channels (id, guild_id, category_id, kind, name, topic, position, created_at) VALUES (?1, ?2, ?3, 'text', 'chung', 'Kênh trò chuyện chung', 0, ?4)")
            .bind(chText, guildId, cat1, now),
          env.DB.prepare("INSERT INTO channels (id, guild_id, category_id, kind, name, position, bitrate_kbps, created_at) VALUES (?1, ?2, ?3, 'voice', 'Sảnh Thoại Chính', 0, 64, ?4)")
            .bind(chVoice, guildId, cat2, now),
        ]);

        return await respondGuildDetails(env, guildId, userId);
      }

      const guildDetailMatch = path.match(/^\/api\/v1\/guilds\/([^/]+)$/);
      if (guildDetailMatch && req.method === "GET") {
        return await respondGuildDetails(env, guildDetailMatch[1], userId);
      }

      if (guildDetailMatch && req.method === "DELETE") {
        const gid = guildDetailMatch[1];
        const body = (await req.json()) as any;
        const g = await loadGuildDto(env, gid);
        if (!g) return errResp(404, "not_found", "Máy chủ không tồn tại.");
        if (g.owner_id !== userId) return errResp(403, "forbidden", "Chỉ chủ sở hữu mới có quyền xóa máy chủ.");
        if (String(body.confirm_guild_name || "").trim() !== g.name) {
          return errResp(400, "bad_request", "Tên xác nhận xóa không khớp.");
        }
        const mems = await env.DB.prepare("SELECT user_id FROM guild_members WHERE guild_id = ?1").bind(gid).all<{ user_id: string }>();
        await env.DB.batch([
          env.DB.prepare("DELETE FROM messages WHERE channel_id IN (SELECT id FROM channels WHERE guild_id = ?1)").bind(gid),
          env.DB.prepare("DELETE FROM channels WHERE guild_id = ?1").bind(gid),
          env.DB.prepare("DELETE FROM categories WHERE guild_id = ?1").bind(gid),
          env.DB.prepare("DELETE FROM roles WHERE guild_id = ?1").bind(gid),
          env.DB.prepare("DELETE FROM guild_members WHERE guild_id = ?1").bind(gid),
          env.DB.prepare("DELETE FROM guilds WHERE id = ?1").bind(gid),
        ]);
        await hubBroadcast(env, (mems.results || []).map((m) => m.user_id), {
          op: "guild_deleted",
          d: { guild_id: gid },
        });
        return jsonResp({ deleted: true });
      }

      // 1-Click Direct Invite Friend into Server (Discord UX — Zero invite code copying!)
      const directAddFriendMatch = path.match(/^\/api\/v1\/guilds\/([^/]+)\/add-friend$/);
      if (directAddFriendMatch && req.method === "POST") {
        const gid = directAddFriendMatch[1];
        const perms = await getGuildPerms(env, gid, userId);
        if (perms === null || (perms & Perm.CREATE_INVITE) === 0) {
          return errResp(403, "forbidden", "Bạn không có quyền mời thành viên vào máy chủ này.");
        }
        const body = (await req.json()) as any;
        const targetId = String(body.target_user_id || "").trim();
        const now = nowIso();
        await env.DB.prepare(
          "INSERT OR IGNORE INTO guild_members (guild_id, user_id, joined_at) VALUES (?1, ?2, ?3)"
        )
          .bind(gid, targetId, now)
          .run();

        const guildDto = await loadGuildDto(env, gid);
        const live = await getLiveSnapshotFromHub(env);
        const addedUser = await loadUserProfile(env, targetId, false, live.onlineUsers);
        const allMems = await env.DB.prepare("SELECT user_id FROM guild_members WHERE guild_id = ?1")
          .bind(gid)
          .all<{ user_id: string }>();

        await hubBroadcast(env, [targetId], { op: "guild_updated", d: guildDto });
        await hubBroadcast(
          env,
          (allMems.results || []).map((m) => m.user_id),
          {
            op: "member_upserted",
            d: { guild_id: gid, user: addedUser, nickname: null, role_ids: [], joined_at: now },
          }
        );
        return jsonResp({ ok: true, guild: guildDto });
      }

      const leaveMatch = path.match(/^\/api\/v1\/guilds\/([^/]+)\/leave$/);
      if (leaveMatch && req.method === "POST") {
        const gid = leaveMatch[1];
        const g = await loadGuildDto(env, gid);
        if (!g) return errResp(404, "not_found", "Máy chủ không tồn tại.");
        if (g.owner_id === userId) return errResp(400, "bad_request", "Chủ sở hữu không thể tự rời máy chủ.");
        await env.DB.prepare("DELETE FROM guild_members WHERE guild_id = ?1 AND user_id = ?2")
          .bind(gid, userId)
          .run();
        return jsonResp({ left: true });
      }

      const createInvMatch = path.match(/^\/api\/v1\/guilds\/([^/]+)\/invites$/);
      if (createInvMatch && req.method === "POST") {
        const gid = createInvMatch[1];
        const perms = await getGuildPerms(env, gid, userId);
        if (perms === null || (perms & Perm.CREATE_INVITE) === 0) {
          return errResp(403, "forbidden", "Thiếu quyền tạo lời mời.");
        }
        let body: any = {};
        try {
          body = await req.json();
        } catch {
          body = {};
        }
        const maxUses =
          typeof body?.max_uses === "number" && body.max_uses > 0
            ? Math.min(Math.floor(body.max_uses), 10000)
            : 50;
        const expHours =
          typeof body?.expires_in_hours === "number" && body.expires_in_hours > 0
            ? Math.min(body.expires_in_hours, 24 * 30)
            : 48;
        const g = await loadGuildDto(env, gid);
        const chars = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
        const b = crypto.getRandomValues(new Uint8Array(6));
        let code = "";
        for (const x of b) code += chars[x % chars.length];
        const now = nowIso();
        const exp = new Date(Date.now() + expHours * 3600 * 1000).toISOString();
        await env.DB.prepare(
          "INSERT INTO invites (code, guild_id, creator_id, max_uses, uses, expires_at, created_at) VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6)"
        )
          .bind(code, gid, userId, maxUses, exp, now)
          .run();
        return jsonResp({
          code,
          guild_id: gid,
          guild_name: g?.name || "Server",
          creator_id: userId,
          max_uses: maxUses,
          uses: 0,
          expires_at: exp,
          created_at: now,
        });
      }

      const joinInvMatch = path.match(/^\/api\/v1\/invites\/([^/]+)\/join$/);
      if (joinInvMatch && req.method === "POST") {
        const code = decodeURIComponent(joinInvMatch[1]).trim().toUpperCase();
        const inv = await env.DB.prepare("SELECT * FROM invites WHERE UPPER(code) = ?1")
          .bind(code)
          .first<any>();
        if (!inv) return errResp(404, "not_found", "Lời mời không tồn tại hoặc đã hết hạn.");
        const now = nowIso();
        if (inv.expires_at && String(inv.expires_at) < now) {
          return errResp(410, "gone", "Mã mời này đã hết hạn.");
        }
        if (inv.max_uses && Number(inv.uses) >= Number(inv.max_uses)) {
          return errResp(410, "gone", "Mã mời này đã hết lượt sử dụng.");
        }
        await env.DB.batch([
          env.DB.prepare("INSERT OR IGNORE INTO guild_members (guild_id, user_id, joined_at) VALUES (?1, ?2, ?3)").bind(inv.guild_id, userId, now),
          env.DB.prepare("UPDATE invites SET uses = uses + 1 WHERE code = ?1").bind(inv.code),
        ]);
        return await respondGuildDetails(env, inv.guild_id, userId);
      }

      const createChMatch = path.match(/^\/api\/v1\/guilds\/([^/]+)\/channels$/);
      if (createChMatch && req.method === "POST") {
        const gid = createChMatch[1];
        const perms = await getGuildPerms(env, gid, userId);
        if (perms === null || (perms & Perm.MANAGE_CHANNELS) === 0) {
          return errResp(403, "forbidden", "Bạn không có quyền tạo kênh.");
        }
        const body = (await req.json()) as any;
        const cid = newUlid();
        const now = nowIso();
        const isPriv = body.is_private ? 1 : 0;
        const stmts = [
          env.DB.prepare(
            "INSERT INTO channels (id, guild_id, category_id, kind, name, topic, position, is_private, bitrate_kbps, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, 64, ?8)"
          ).bind(cid, gid, body.category_id || null, body.kind || "text", String(body.name || "kenh-moi").trim(), body.topic || null, isPriv, now),
        ];
        if (isPriv) {
          const ev = await env.DB.prepare("SELECT id FROM roles WHERE guild_id = ?1 AND is_everyone = 1").bind(gid).first<{ id: string }>();
          if (ev) {
            stmts.push(
              env.DB.prepare("INSERT INTO channel_overwrites (channel_id, target_kind, target_id, allow_bits, deny_bits) VALUES (?1, 'role', ?2, 0, ?3)")
                .bind(cid, ev.id, Perm.VIEW_CHANNEL)
            );
          }
        }
        await env.DB.batch(stmts);
        const dto = {
          id: cid,
          guild_id: gid,
          category_id: body.category_id || null,
          kind: body.kind || "text",
          name: String(body.name || "kenh-moi").trim(),
          topic: body.topic || null,
          position: 0,
          is_private: Boolean(isPriv),
          bitrate_kbps: 64,
          user_limit: 0,
          overwrites: [],
        };
        const mems = await env.DB.prepare("SELECT user_id FROM guild_members WHERE guild_id = ?1").bind(gid).all<{ user_id: string }>();
        await hubBroadcast(env, (mems.results || []).map((m) => m.user_id), { op: "channel_created", d: dto });
        return jsonResp(dto);
      }

      const createRoleMatch = path.match(/^\/api\/v1\/guilds\/([^/]+)\/roles$/);
      if (createRoleMatch && req.method === "POST") {
        const gid = createRoleMatch[1];
        const perms = await getGuildPerms(env, gid, userId);
        if (perms === null || (perms & Perm.MANAGE_ROLES) === 0) {
          return errResp(403, "forbidden", "Thiếu quyền quản lý vai trò.");
        }
        const body = (await req.json()) as any;
        const rid = newUlid();
        const reqBits = Number(body.permissions_bits || 0) & perms;
        await env.DB.prepare(
          "INSERT INTO roles (id, guild_id, name, color, position, permissions_bits, is_everyone, created_at) VALUES (?1, ?2, ?3, ?4, 1, ?5, 0, ?6)"
        )
          .bind(rid, gid, String(body.name || "Vai trò").trim(), body.color || "#38bdf8", reqBits, nowIso())
          .run();
        const dto = {
          id: rid,
          guild_id: gid,
          name: String(body.name || "Vai trò").trim(),
          color: body.color || "#38bdf8",
          position: 1,
          permissions_bits: reqBits,
          is_everyone: false,
        };
        return jsonResp(dto);
      }

      const kickMatch = path.match(/^\/api\/v1\/guilds\/([^/]+)\/members\/([^/]+)$/);
      if (kickMatch && req.method === "DELETE") {
        const [, gid, targetUid] = kickMatch;
        const perms = await getGuildPerms(env, gid, userId);
        if (perms === null || (perms & Perm.KICK_MEMBERS) === 0) {
          return errResp(403, "forbidden", "Thiếu quyền trục xuất thành viên.");
        }
        await env.DB.prepare("DELETE FROM guild_members WHERE guild_id = ?1 AND user_id = ?2")
          .bind(gid, targetUid)
          .run();
        return jsonResp({ kicked: true });
      }

      // Messages (List, Send, Edit, Delete, Search, Read States)
      const chMsgMatch = path.match(/^\/api\/v1\/channels\/([^/]+)\/messages$/);
      if (chMsgMatch && req.method === "GET") {
        const cid = chMsgMatch[1];
        const ctx = await getChannelContextAndPerms(env, cid, userId);
        if (!ctx || (ctx.perms & Perm.VIEW_CHANNEL) === 0) {
          return errResp(403, "forbidden", "Bạn không có quyền xem kênh này.");
        }
        const limit = Math.min(Math.max(parseInt(url.searchParams.get("limit") || "40", 10), 1), 80);
        const before = url.searchParams.get("before");
        const rows = before
          ? await env.DB.prepare(
              "SELECT id FROM messages WHERE channel_id = ?1 AND deleted_at IS NULL AND id < ?2 ORDER BY id DESC LIMIT ?3"
            )
              .bind(cid, before, limit + 1)
              .all<{ id: string }>()
          : await env.DB.prepare(
              "SELECT id FROM messages WHERE channel_id = ?1 AND deleted_at IS NULL ORDER BY id DESC LIMIT ?2"
            )
              .bind(cid, limit + 1)
              .all<{ id: string }>();

        const ids = (rows.results || []).map((r) => r.id);
        const hasMore = ids.length > limit;
        const slice = ids.slice(0, limit).reverse();
        const items = [];
        for (const mid of slice) {
          const dto = await loadMessageDto(env, mid);
          if (dto) items.push(dto);
        }
        return jsonResp({
          items,
          next_before_cursor: items[0]?.id ?? null,
          has_more: hasMore,
        });
      }

      if (chMsgMatch && req.method === "POST") {
        const cid = chMsgMatch[1];
        const ctx = await getChannelContextAndPerms(env, cid, userId);
        if (!ctx || (ctx.perms & (Perm.VIEW_CHANNEL | Perm.SEND_MESSAGES)) !== (Perm.VIEW_CHANNEL | Perm.SEND_MESSAGES)) {
          return errResp(403, "forbidden", "Bạn không có quyền gửi tin nhắn trong kênh này.");
        }
        const body = (await req.json()) as any;
        const content = String(body.content || "").trim();
        if (!content || content.length > 4000) {
          return errResp(400, "bad_request", "Nội dung tin nhắn phải từ 1-4000 ký tự.");
        }

        const mid = newUlid();
        const now = nowIso();
        await env.DB.prepare(
          "INSERT INTO messages (id, channel_id, author_id, reply_to_id, content, client_nonce, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)"
        )
          .bind(mid, cid, userId, body.reply_to_id || null, content, body.client_nonce || null, now)
          .run();

        // Extract @username mentions
        const tokens = content.split(/\s+/).filter((t) => t.startsWith("@") && t.length >= 4);
        for (const tok of tokens) {
          const uname = tok.slice(1).replace(/[^a-zA-Z0-9_.-]/g, "");
          const u = await env.DB.prepare("SELECT id FROM users WHERE username = ?1").bind(uname).first<{ id: string }>();
          if (u) {
            await env.DB.prepare("INSERT OR IGNORE INTO message_mentions (message_id, mentioned_user_id) VALUES (?1, ?2)")
              .bind(mid, u.id)
              .run();
          }
        }

        const dto = await loadMessageDto(env, mid);
        await hubBroadcast(env, ctx.memberIds, { op: "message_created", d: dto });
        return jsonResp(dto);
      }

      const msgItemMatch = path.match(/^\/api\/v1\/channels\/([^/]+)\/messages\/([^/]+)$/);
      if (msgItemMatch && req.method === "PATCH") {
        const [, cid, mid] = msgItemMatch;
        const body = (await req.json()) as any;
        const content = String(body.content || "").trim();
        const msg = await env.DB.prepare("SELECT author_id FROM messages WHERE id = ?1 AND channel_id = ?2")
          .bind(mid, cid)
          .first<{ author_id: string }>();
        if (!msg) return errResp(404, "not_found", "Tin nhắn không tồn tại.");
        if (msg.author_id !== userId) return errResp(403, "forbidden", "Chỉ tác giả mới có quyền sửa tin nhắn.");

        await env.DB.prepare("UPDATE messages SET content = ?1, edited_at = ?2 WHERE id = ?3")
          .bind(content, nowIso(), mid)
          .run();
        const dto = await loadMessageDto(env, mid);
        const ctx = await getChannelContextAndPerms(env, cid, userId);
        if (ctx) await hubBroadcast(env, ctx.memberIds, { op: "message_updated", d: dto });
        return jsonResp(dto);
      }

      if (msgItemMatch && req.method === "DELETE") {
        const [, cid, mid] = msgItemMatch;
        const ctx = await getChannelContextAndPerms(env, cid, userId);
        if (!ctx) return errResp(403, "forbidden", "Không có quyền truy cập.");
        const msg = await env.DB.prepare("SELECT author_id FROM messages WHERE id = ?1 AND channel_id = ?2")
          .bind(mid, cid)
          .first<{ author_id: string }>();
        if (!msg) return errResp(404, "not_found", "Tin nhắn không tồn tại.");
        if (msg.author_id !== userId && (ctx.perms & Perm.MANAGE_MESSAGES) === 0) {
          return errResp(403, "forbidden", "Bạn không có quyền xóa tin nhắn này.");
        }
        await env.DB.prepare("UPDATE messages SET deleted_at = ?1, content = '[đã xóa]' WHERE id = ?2")
          .bind(nowIso(), mid)
          .run();
        await hubBroadcast(env, ctx.memberIds, {
          op: "message_deleted",
          d: { channel_id: cid, message_id: mid },
        });
        return jsonResp({ deleted: true });
      }

      if (path === "/api/v1/messages/search" && req.method === "GET") {
        const q = (url.searchParams.get("q") || "").trim();
        if (!q) return jsonResp([]);
        const like = `%${q.replace(/%/g, "")}%`;
        const rows = await env.DB.prepare(
          "SELECT id, channel_id FROM messages WHERE deleted_at IS NULL AND content LIKE ?1 ORDER BY id DESC LIMIT 40"
        )
          .bind(like)
          .all<{ id: string; channel_id: string }>();
        const out = [];
        for (const r of rows.results || []) {
          const ctx = await getChannelContextAndPerms(env, r.channel_id, userId);
          if (ctx && (ctx.perms & Perm.VIEW_CHANNEL) !== 0) {
            const dto = await loadMessageDto(env, r.id);
            if (dto) out.push(dto);
          }
        }
        return jsonResp(out);
      }

      if (path === "/api/v1/read-states" && req.method === "GET") {
        return jsonResp([]);
      }

      if (path === "/api/v1/rtc/config" && req.method === "GET") {
        return jsonResp({
          ice_servers: [{ urls: ["stun:stun.cloudflare.com:3478"] }],
          sfu_enabled: false,
          p2p_iroh_enabled: true,
        });
      }

      if (path === "/api/v1/diagnostics" && req.method === "GET") {
        const live = await getLiveSnapshotFromHub(env);
        return jsonResp({
          backend: "Oncord Global Cloud (Cloudflare D1 + RealtimeHub DO + Iroh P2P)",
          online_users: Object.keys(live.onlineUsers).length,
          active_voice_rooms: Object.keys(live.voiceRooms).length,
          radmin_required: false,
          manual_ip_required: false,
        });
      }

      return errResp(404, "not_found", `Không tìm thấy đường dẫn ${path}`);
    } catch (err: any) {
      return errResp(500, "internal_error", String(err?.message || err));
    }
  },
};

async function respondGuildDetails(env: Env, guildId: string, userId: string): Promise<Response> {
  const perms = await getGuildPerms(env, guildId, userId);
  if (perms === null) return errResp(403, "forbidden", "Bạn không phải thành viên của máy chủ này.");
  const guild = await loadGuildDto(env, guildId);
  if (!guild) return errResp(404, "not_found", "Máy chủ không tồn tại.");

  const [catsRes, chsRes, rolesRes, memsRes, live] = await Promise.all([
    env.DB.prepare("SELECT * FROM categories WHERE guild_id = ?1 ORDER BY position ASC").bind(guildId).all<any>(),
    env.DB.prepare("SELECT * FROM channels WHERE guild_id = ?1 ORDER BY position ASC, id ASC").bind(guildId).all<any>(),
    env.DB.prepare("SELECT * FROM roles WHERE guild_id = ?1 ORDER BY position DESC").bind(guildId).all<any>(),
    env.DB.prepare("SELECT * FROM guild_members WHERE guild_id = ?1 ORDER BY joined_at ASC").bind(guildId).all<any>(),
    getLiveSnapshotFromHub(env),
  ]);

  const channels = [];
  for (const c of chsRes.results || []) {
    const ctx = await getChannelContextAndPerms(env, c.id, userId);
    if (ctx && (ctx.perms & Perm.VIEW_CHANNEL) !== 0) {
      channels.push({
        id: c.id,
        guild_id: c.guild_id,
        category_id: c.category_id,
        kind: c.kind,
        name: c.name,
        topic: c.topic,
        position: c.position,
        is_private: Boolean(c.is_private),
        bitrate_kbps: c.bitrate_kbps,
        user_limit: c.user_limit,
        overwrites: [],
      });
    }
  }

  const members = [];
  for (const m of memsRes.results || []) {
    const u = await loadUserProfile(env, m.user_id, false, live.onlineUsers);
    if (u) {
      members.push({
        guild_id: guildId,
        user: u,
        nickname: m.nickname,
        role_ids: [],
        joined_at: m.joined_at,
      });
    }
  }

  const visibleIds = new Set(channels.map((c) => c.id));
  const voiceStates: any[] = [];
  for (const [cid, list] of Object.entries(live.voiceRooms)) {
    if (visibleIds.has(cid)) voiceStates.push(...list);
  }

  return jsonResp({
    guild,
    categories: catsRes.results || [],
    channels,
    roles: (rolesRes.results || []).map((r) => ({ ...r, is_everyone: Boolean(r.is_everyone) })),
    members,
    voice_states: voiceStates,
  });
}

// ============================================================================
// Durable Object: Global Real-Time WebSocket Presence & P2P Voice Room Coordinator
// ============================================================================

interface SessionMeta {
  userId: string;
  username: string;
  displayName: string;
  status: string;
  customStatus: string | null;
  p2pNodeAddr: string | null;
  activeVoiceChannelId: string | null;
}

export class RealtimeHub {
  private state: DurableObjectState;
  private sessions = new Map<WebSocket, SessionMeta>();
  private voiceRooms = new Map<string, Map<string, any>>();

  constructor(state: DurableObjectState) {
    this.state = state;
  }

  async fetch(req: Request): Promise<Response> {
    const url = new URL(req.url);

    if (url.pathname === "/state") {
      const onlineUsers: Record<string, any> = {};
      for (const meta of this.sessions.values()) {
        onlineUsers[meta.userId] = {
          status: meta.status,
          custom_status: meta.customStatus,
          active_voice_channel_id: meta.activeVoiceChannelId,
        };
      }
      const rooms: Record<string, any[]> = {};
      for (const [cid, map] of this.voiceRooms.entries()) {
        rooms[cid] = Array.from(map.values());
      }
      return jsonResp({ onlineUsers, voiceRooms: rooms });
    }

    if (url.pathname === "/broadcast" && req.method === "POST") {
      const { targets, event } = (await req.json()) as {
        targets: string[] | "ALL";
        event: { op: string; d: unknown };
      };
      const raw = JSON.stringify(event);
      const targetSet = targets === "ALL" ? null : new Set(targets);
      for (const [ws, meta] of this.sessions.entries()) {
        if (!targetSet || targetSet.has(meta.userId)) {
          try {
            ws.send(raw);
          } catch {
            // dead socket cleaned on close
          }
        }
      }
      return jsonResp({ ok: true });
    }

    if (url.pathname === "/ws") {
      const userHeader = req.headers.get("X-Oncord-User");
      const sid = req.headers.get("X-Oncord-Session-Id") || "sess";
      if (!userHeader) return new Response("Missing user", { status: 400 });
      const user = JSON.parse(decodeURIComponent(userHeader));

      const pair = new WebSocketPair();
      const [client, server] = Object.values(pair);
      server.accept();

      const meta: SessionMeta = {
        userId: user.id,
        username: user.username,
        displayName: user.display_name,
        status: user.status_pref === "offline" ? "online" : user.status_pref || "online",
        customStatus: user.custom_status || null,
        p2pNodeAddr: user.p2p_node_addr || null,
        activeVoiceChannelId: null,
      };
      this.sessions.set(server, meta);

      server.send(
        JSON.stringify({
          op: "ready",
          d: {
            user_id: meta.userId,
            session_id: sid,
            server_version: "0.3.0-cloud",
            latest_client_version: null,
          },
        })
      );

      this.broadcastAll({
        op: "presence_updated",
        d: {
          user_id: meta.userId,
          status: meta.status,
          custom_status: meta.customStatus,
          active_voice_channel_id: null,
        },
      });

      server.addEventListener("message", (ev) => {
        try {
          const msg = JSON.parse(String(ev.data)) as { op: string; d: any };
          this.handleClientWsFrame(server, meta, msg);
        } catch {
          // ignore invalid JSON
        }
      });

      const cleanup = () => {
        this.sessions.delete(server);
        const stillOnline = Array.from(this.sessions.values()).some(
          (m) => m.userId === meta.userId
        );
        if (!stillOnline) {
          this.leaveVoice(meta);
          this.broadcastAll({
            op: "presence_updated",
            d: {
              user_id: meta.userId,
              status: "offline",
              custom_status: null,
              active_voice_channel_id: null,
            },
          });
        }
      };
      server.addEventListener("close", cleanup);
      server.addEventListener("error", cleanup);

      return new Response(null, { status: 101, webSocket: client });
    }

    return new Response("Not Found", { status: 404 });
  }

  private broadcastAll(payload: unknown): void {
    const raw = JSON.stringify(payload);
    for (const ws of this.sessions.keys()) {
      try {
        ws.send(raw);
      } catch {
        // ignore
      }
    }
  }

  private handleClientWsFrame(ws: WebSocket, meta: SessionMeta, msg: { op: string; d: any }): void {
    const { op, d } = msg;
    switch (op) {
      case "ping": {
        ws.send(
          JSON.stringify({
            op: "pong",
            d: { client_ts_ms: d?.client_ts_ms ?? Date.now(), server_ts_ms: Date.now() },
          })
        );
        break;
      }
      case "announce_p2p_node": {
        if (d?.p2p_node_addr) {
          meta.p2pNodeAddr = String(d.p2p_node_addr);
        }
        break;
      }
      case "update_presence": {
        meta.status = d?.status || "online";
        meta.customStatus = d?.custom_status ?? null;
        this.broadcastAll({
          op: "presence_updated",
          d: {
            user_id: meta.userId,
            status: meta.status,
            custom_status: meta.customStatus,
            active_voice_channel_id: meta.activeVoiceChannelId,
          },
        });
        break;
      }
      case "typing_start": {
        if (d?.channel_id) {
          this.broadcastAll({
            op: "typing_started",
            d: {
              channel_id: d.channel_id,
              user_id: meta.userId,
              display_name: meta.displayName,
            },
          });
        }
        break;
      }
      case "voice_join": {
        const channelId = String(d?.channel_id || "");
        if (!channelId) return;
        this.leaveVoice(meta);
        if (d?.p2p_node_addr) {
          meta.p2pNodeAddr = String(d.p2p_node_addr);
        }
        meta.activeVoiceChannelId = channelId;

        let room = this.voiceRooms.get(channelId);
        if (!room) {
          room = new Map();
          this.voiceRooms.set(channelId, room);
        }

        const participant = {
          user_id: meta.userId,
          username: meta.username,
          display_name: meta.displayName,
          channel_id: channelId,
          guild_id: d?.guild_id ?? null,
          self_mute: Boolean(d?.self_mute),
          self_deaf: Boolean(d?.self_deaf),
          server_mute: false,
          speaking: false,
          video_enabled: false,
          screen_sharing: false,
          screen_audio: false,
          screen_resolution: null,
          screen_fps: null,
          p2p_node_addr: meta.p2pNodeAddr,
        };
        room.set(meta.userId, participant);

        const participants = Array.from(room.values());
        ws.send(
          JSON.stringify({
            op: "voice_room_snapshot",
            d: { channel_id: channelId, participants },
          })
        );
        this.broadcastAll({ op: "voice_state_changed", d: participant });

        // Also ring incoming DM call banner if `is_dm_call` flag is passed!
        if (d?.is_dm_call) {
          this.broadcastAll({
            op: "incoming_call_ring",
            d: {
              channel_id: channelId,
              caller_id: meta.userId,
              caller_name: meta.displayName,
            },
          });
        }
        break;
      }
      case "voice_leave": {
        this.leaveVoice(meta);
        break;
      }
      case "voice_update_state": {
        const cid = meta.activeVoiceChannelId;
        if (!cid) return;
        const room = this.voiceRooms.get(cid);
        const cur = room?.get(meta.userId);
        if (!cur) return;
        if (d?.p2p_node_addr) cur.p2p_node_addr = String(d.p2p_node_addr);
        cur.self_mute = Boolean(d?.self_mute);
        cur.self_deaf = Boolean(d?.self_deaf);
        cur.speaking = Boolean(d?.speaking) && !cur.self_mute;
        cur.video_enabled = Boolean(d?.video_enabled);
        cur.screen_sharing = Boolean(d?.screen_sharing);
        cur.screen_audio = Boolean(d?.screen_audio);
        cur.screen_resolution = d?.screen_resolution ?? null;
        cur.screen_fps = d?.screen_fps ?? null;
        this.broadcastAll({ op: "voice_state_changed", d: cur });
        break;
      }
    }
  }

  private leaveVoice(meta: SessionMeta): void {
    const prev = meta.activeVoiceChannelId;
    if (!prev) return;
    meta.activeVoiceChannelId = null;
    const room = this.voiceRooms.get(prev);
    if (room) {
      room.delete(meta.userId);
      if (room.size === 0) this.voiceRooms.delete(prev);
    }
    this.broadcastAll({
      op: "voice_participant_left",
      d: { channel_id: prev, user_id: meta.userId },
    });
  }
}
