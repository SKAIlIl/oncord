-- Oncord Desktop Client Local Text Message Vault & Preferences
-- Strict memory budget: PRAGMA cache_size = -1024 (~1 MB RAM max!).
-- Stores ONLY lightweight text messages, theme presets, and local device configs on disk
-- so history never bloats JS heap or disk with heavy media blobs.

PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA cache_size = -1024;
PRAGMA temp_store = FILE;

CREATE TABLE IF NOT EXISTS client_kv (
    key TEXT PRIMARY KEY,
    value_json TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE IF NOT EXISTS local_messages (
    id TEXT PRIMARY KEY,
    channel_id TEXT NOT NULL,
    author_id TEXT NOT NULL,
    author_username TEXT NOT NULL,
    author_display_name TEXT NOT NULL,
    reply_to_id TEXT,
    content TEXT NOT NULL,
    mentions_json TEXT NOT NULL DEFAULT '[]',
    attachments_meta_json TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL,
    edited_at TEXT,
    synced INTEGER NOT NULL DEFAULT 1
);

CREATE INDEX IF NOT EXISTS idx_local_messages_channel_cursor
    ON local_messages(channel_id, id DESC);

CREATE VIRTUAL TABLE IF NOT EXISTS local_messages_fts USING fts5(
    message_id UNINDEXED,
    channel_id UNINDEXED,
    content
);

CREATE TRIGGER IF NOT EXISTS trg_local_msg_ai AFTER INSERT ON local_messages BEGIN
    INSERT INTO local_messages_fts(message_id, channel_id, content)
    VALUES (new.id, new.channel_id, new.content);
END;

CREATE TRIGGER IF NOT EXISTS trg_local_msg_au AFTER UPDATE ON local_messages BEGIN
    DELETE FROM local_messages_fts WHERE message_id = old.id;
    INSERT INTO local_messages_fts(message_id, channel_id, content)
    VALUES (new.id, new.channel_id, new.content);
END;

CREATE TRIGGER IF NOT EXISTS trg_local_msg_ad AFTER DELETE ON local_messages BEGIN
    DELETE FROM local_messages_fts WHERE message_id = old.id;
END;

CREATE TABLE IF NOT EXISTS theme_presets (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    preset_json TEXT NOT NULL,
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
