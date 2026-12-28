-- Oncord Cloud Production PostgreSQL 16+ Schema
-- Equivalent relational model with GIN Full-Text Search for large multi-server deployments.

CREATE TABLE IF NOT EXISTS users (
    id VARCHAR(26) PRIMARY KEY,
    username CITEXT NOT NULL UNIQUE,
    email CITEXT NOT NULL UNIQUE,
    display_name VARCHAR(64) NOT NULL,
    password_hash TEXT NOT NULL,
    recovery_code_hash TEXT NOT NULL,
    avatar_url TEXT,
    status_pref VARCHAR(16) NOT NULL DEFAULT 'online' CHECK (status_pref IN ('online', 'idle', 'dnd', 'offline')),
    custom_status VARCHAR(128),
    allow_dms_from_strangers BOOLEAN NOT NULL DEFAULT TRUE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS auth_sessions (
    id VARCHAR(26) PRIMARY KEY,
    user_id VARCHAR(26) NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    refresh_token_hash CHAR(64) NOT NULL UNIQUE,
    device_name VARCHAR(128),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    expires_at TIMESTAMPTZ NOT NULL,
    revoked_at TIMESTAMPTZ
);

CREATE TABLE IF NOT EXISTS relationships (
    user_id VARCHAR(26) NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    target_id VARCHAR(26) NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    kind VARCHAR(24) NOT NULL CHECK (kind IN ('pending_incoming', 'pending_outgoing', 'friend', 'blocked')),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, target_id),
    CHECK (user_id <> target_id)
);

CREATE TABLE IF NOT EXISTS guilds (
    id VARCHAR(26) PRIMARY KEY,
    owner_id VARCHAR(26) NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    name VARCHAR(100) NOT NULL,
    description TEXT,
    icon_url TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS roles (
    id VARCHAR(26) PRIMARY KEY,
    guild_id VARCHAR(26) NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    name VARCHAR(64) NOT NULL,
    color VARCHAR(16) NOT NULL DEFAULT '#94a3b8',
    position INTEGER NOT NULL DEFAULT 0,
    permissions_bits BIGINT NOT NULL DEFAULT 0,
    is_everyone BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS guild_members (
    guild_id VARCHAR(26) NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    user_id VARCHAR(26) NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    nickname VARCHAR(64),
    notify_level VARCHAR(16) NOT NULL DEFAULT 'all' CHECK (notify_level IN ('all', 'mentions', 'muted')),
    joined_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (guild_id, user_id)
);

CREATE TABLE IF NOT EXISTS member_roles (
    guild_id VARCHAR(26) NOT NULL,
    user_id VARCHAR(26) NOT NULL,
    role_id VARCHAR(26) NOT NULL REFERENCES roles(id) ON DELETE CASCADE,
    PRIMARY KEY (guild_id, user_id, role_id),
    FOREIGN KEY (guild_id, user_id) REFERENCES guild_members(guild_id, user_id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS categories (
    id VARCHAR(26) PRIMARY KEY,
    guild_id VARCHAR(26) NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    name VARCHAR(64) NOT NULL,
    position INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS channels (
    id VARCHAR(26) PRIMARY KEY,
    guild_id VARCHAR(26) REFERENCES guilds(id) ON DELETE CASCADE,
    category_id VARCHAR(26) REFERENCES categories(id) ON DELETE SET NULL,
    kind VARCHAR(24) NOT NULL CHECK (kind IN ('text', 'voice', 'meeting_video', 'dm', 'group_dm')),
    name VARCHAR(100) NOT NULL,
    topic VARCHAR(512),
    position INTEGER NOT NULL DEFAULT 0,
    is_private BOOLEAN NOT NULL DEFAULT FALSE,
    bitrate_kbps INTEGER NOT NULL DEFAULT 64,
    user_limit INTEGER NOT NULL DEFAULT 0,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS dm_participants (
    channel_id VARCHAR(26) NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    user_id VARCHAR(26) NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    joined_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (channel_id, user_id)
);

CREATE TABLE IF NOT EXISTS channel_overwrites (
    channel_id VARCHAR(26) NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    target_kind VARCHAR(16) NOT NULL CHECK (target_kind IN ('role', 'member')),
    target_id VARCHAR(26) NOT NULL,
    allow_bits BIGINT NOT NULL DEFAULT 0,
    deny_bits BIGINT NOT NULL DEFAULT 0,
    PRIMARY KEY (channel_id, target_kind, target_id)
);

CREATE TABLE IF NOT EXISTS invites (
    code VARCHAR(16) PRIMARY KEY,
    guild_id VARCHAR(26) NOT NULL REFERENCES guilds(id) ON DELETE CASCADE,
    creator_id VARCHAR(26) NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    max_uses INTEGER,
    uses INTEGER NOT NULL DEFAULT 0,
    expires_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS messages (
    id VARCHAR(26) PRIMARY KEY,
    channel_id VARCHAR(26) NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    author_id VARCHAR(26) NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    reply_to_id VARCHAR(26) REFERENCES messages(id) ON DELETE SET NULL,
    content TEXT NOT NULL,
    client_nonce VARCHAR(64),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    edited_at TIMESTAMPTZ,
    deleted_at TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS idx_messages_channel_cursor ON messages(channel_id, id DESC);
CREATE INDEX IF NOT EXISTS idx_messages_fts_gin ON messages USING GIN (to_tsvector('simple', content));

CREATE TABLE IF NOT EXISTS message_mentions (
    message_id VARCHAR(26) NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    mentioned_user_id VARCHAR(26) NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY (message_id, mentioned_user_id)
);

CREATE TABLE IF NOT EXISTS attachments (
    id VARCHAR(26) PRIMARY KEY,
    message_id VARCHAR(26) NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    filename VARCHAR(255) NOT NULL,
    mime_type VARCHAR(128) NOT NULL,
    size_bytes BIGINT NOT NULL,
    storage_key TEXT NOT NULL,
    sha256 CHAR(64) NOT NULL,
    expires_at TIMESTAMPTZ
);

CREATE TABLE IF NOT EXISTS read_states (
    user_id VARCHAR(26) NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    channel_id VARCHAR(26) NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    last_read_message_id VARCHAR(26),
    mention_count INTEGER NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (user_id, channel_id)
);

CREATE TABLE IF NOT EXISTS audit_logs (
    id VARCHAR(26) PRIMARY KEY,
    guild_id VARCHAR(26) REFERENCES guilds(id) ON DELETE CASCADE,
    actor_id VARCHAR(26) REFERENCES users(id) ON DELETE SET NULL,
    action VARCHAR(64) NOT NULL,
    target_id VARCHAR(26),
    metadata_json JSONB,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS app_releases (
    version VARCHAR(32) NOT NULL,
    platform VARCHAR(32) NOT NULL,
    notes TEXT NOT NULL,
    mandatory BOOLEAN NOT NULL DEFAULT FALSE,
    download_url TEXT NOT NULL,
    signature TEXT NOT NULL,
    sha256 CHAR(64) NOT NULL,
    published_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    PRIMARY KEY (version, platform)
);
