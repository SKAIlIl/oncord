use oncord_protocol::{validate_theme_preset, AttachmentDto, MessageDto, ThemePreset};
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const VAULT_MIGRATION: &str = include_str!("../migrations/0001_client_local_vault.sql");
/// Hard ceiling on locally cached text messages so client vault stays < 3 MB on disk and <= 1 MB RAM cache!
const MAX_CACHED_LOCAL_MESSAGES: i64 = 2_500;

#[derive(Clone)]
pub struct ClientLocalVault {
    conn: Arc<Mutex<Connection>>,
}

impl ClientLocalVault {
    pub fn open_default() -> Result<Self, String> {
        let dir = default_client_dir();
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("Không thể tạo thư mục dữ liệu client: {e}"))?;
        Self::open_at(&dir.join("local_messages.db"))
    }

    pub fn open_at(path: &Path) -> Result<Self, String> {
        let conn = Connection::open(path)
            .map_err(|e| format!("Không thể mở SQLite client vault {:?}: {e}", path))?;
        conn.execute_batch(VAULT_MIGRATION)
            .map_err(|e| format!("Lỗi khởi tạo schema client vault: {e}"))?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn cache_messages(&self, messages: &[MessageDto]) -> Result<(), String> {
        if messages.is_empty() {
            return Ok(());
        }
        let mut guard = self.conn.lock();
        let tx = guard.transaction().map_err(|e| e.to_string())?;
        for m in messages {
            let mentions_json = serde_json::to_string(&m.mentions).unwrap_or_else(|_| "[]".into());
            let att_json = serde_json::to_string(&m.attachments).unwrap_or_else(|_| "[]".into());
            tx.execute(
                "INSERT OR REPLACE INTO local_messages
                 (id, channel_id, author_id, author_username, author_display_name, reply_to_id,
                  content, mentions_json, attachments_meta_json, created_at, edited_at, synced)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 1)",
                params![
                    m.id,
                    m.channel_id,
                    m.author_id,
                    m.author_username,
                    m.author_display_name,
                    m.reply_to_id,
                    m.content,
                    mentions_json,
                    att_json,
                    m.created_at,
                    m.edited_at
                ],
            )
            .map_err(|e| e.to_string())?;
        }

        // Prune oldest excess messages automatically so local storage stays tiny ("chỉ tin nhắn vì tin nhắn chứa ít mb")
        tx.execute(
            "DELETE FROM local_messages WHERE id NOT IN (
                SELECT id FROM local_messages ORDER BY id DESC LIMIT ?1
            )",
            [MAX_CACHED_LOCAL_MESSAGES],
        )
        .map_err(|e| e.to_string())?;

        tx.commit().map_err(|e| e.to_string())
    }

    pub fn load_channel_messages(
        &self,
        channel_id: &str,
        limit: usize,
    ) -> Result<Vec<MessageDto>, String> {
        let capped = limit.clamp(1, 80) as i64;
        let guard = self.conn.lock();
        let mut stmt = guard
            .prepare_cached(
                "SELECT id, channel_id, author_id, author_username, author_display_name,
                        reply_to_id, content, mentions_json, attachments_meta_json, created_at, edited_at
                 FROM local_messages
                 WHERE channel_id = ?1
                 ORDER BY id DESC LIMIT ?2",
            )
            .map_err(|e| e.to_string())?;

        let rows = stmt
            .query_map(params![channel_id, capped], |r| {
                let mentions_str: String = r.get(7)?;
                let att_str: String = r.get(8)?;
                let mentions: Vec<String> = serde_json::from_str(&mentions_str).unwrap_or_default();
                let attachments: Vec<AttachmentDto> =
                    serde_json::from_str(&att_str).unwrap_or_default();
                Ok(MessageDto {
                    id: r.get(0)?,
                    channel_id: r.get(1)?,
                    author_id: r.get(2)?,
                    author_username: r.get(3)?,
                    author_display_name: r.get(4)?,
                    author_avatar_url: None,
                    reply_to_id: r.get(5)?,
                    content: r.get(6)?,
                    mentions,
                    attachments,
                    client_nonce: None,
                    created_at: r.get(9)?,
                    edited_at: r.get(10)?,
                })
            })
            .map_err(|e| e.to_string())?;

        let mut items: Vec<MessageDto> = rows.flatten().collect();
        items.reverse();
        Ok(items)
    }

    pub fn delete_message(&self, message_id: &str) -> Result<(), String> {
        let guard = self.conn.lock();
        guard
            .execute("DELETE FROM local_messages WHERE id = ?1", [message_id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn save_active_theme(&self, preset: &ThemePreset) -> Result<(), String> {
        validate_theme_preset(preset)?;
        let json = serde_json::to_string(preset).map_err(|e| e.to_string())?;
        let guard = self.conn.lock();
        guard
            .execute(
                "INSERT OR REPLACE INTO theme_presets (id, name, preset_json) VALUES (?1, ?2, ?3)",
                params![preset.id, preset.name, json],
            )
            .map_err(|e| e.to_string())?;
        guard
            .execute(
                "INSERT OR REPLACE INTO client_kv (key, value_json) VALUES ('active_theme', ?1)",
                [&json],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn load_active_theme(&self) -> Result<Option<ThemePreset>, String> {
        let guard = self.conn.lock();
        let raw: Option<String> = guard
            .query_row(
                "SELECT value_json FROM client_kv WHERE key = 'active_theme'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;

        let Some(json) = raw else {
            return Ok(None);
        };
        let preset: ThemePreset = serde_json::from_str(&json).map_err(|e| e.to_string())?;
        validate_theme_preset(&preset)?;
        Ok(Some(preset))
    }
}

fn default_client_dir() -> PathBuf {
    if let Ok(app_data) = std::env::var("LOCALAPPDATA") {
        PathBuf::from(app_data).join("Oncord").join("client")
    } else {
        PathBuf::from("./oncord-client-data")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_vault_stores_paginated_messages_and_themes_cleanly() {
        let tmp = std::env::temp_dir().join("oncord_vault_test.db");
        let _ = std::fs::remove_file(&tmp);
        let vault = ClientLocalVault::open_at(&tmp).expect("open vault");

        let msg = MessageDto {
            id: "01JTEST0001".into(),
            channel_id: "ch1".into(),
            author_id: "u1".into(),
            author_username: "minh".into(),
            author_display_name: "Minh".into(),
            author_avatar_url: None,
            reply_to_id: None,
            content: "Tin nhắn lưu cục bộ siêu nhẹ".into(),
            mentions: vec![],
            attachments: vec![],
            client_nonce: None,
            created_at: "2026-12-27T12:00:00Z".into(),
            edited_at: None,
        };
        vault.cache_messages(&[msg]).expect("cache");
        let loaded = vault.load_channel_messages("ch1", 20).expect("load");
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].content, "Tin nhắn lưu cục bộ siêu nhẹ");

        let dark = ThemePreset::default_dark();
        vault.save_active_theme(&dark).expect("save theme");
        let loaded_theme = vault.load_active_theme().expect("load theme").unwrap();
        assert_eq!(loaded_theme.id, "oncord-obsidian");

        let _ = std::fs::remove_file(&tmp);
    }
}
