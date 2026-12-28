use crate::db::{new_ulid, now_iso};
use crate::rbac::{
    channel_permissions_for_user, list_channel_permitted_viewers, require_channel_permission,
};
use crate::security::{sanitize_filename, ApiError, AuthUser};
use crate::state::AppState;
use axum::{
    body::Body,
    extract::{Multipart, Path, Query, State},
    http::{
        header::{CONTENT_DISPOSITION, CONTENT_TYPE},
        HeaderMap, HeaderValue,
    },
    response::IntoResponse,
    Json,
};
use oncord_protocol::{
    AttachmentDto, CursorPage, EditMessageRequest, MessageDto, Permissions, ReadStateDto,
    SendMessageRequest, ServerWsEvent,
};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Deserialize)]
pub struct HistoryQuery {
    pub before: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    pub q: String,
    pub channel_id: Option<String>,
    pub guild_id: Option<String>,
    pub limit: Option<usize>,
}

pub fn load_message_dto(state: &AppState, message_id: &str) -> Result<MessageDto, ApiError> {
    state
        .db
        .with_read(|conn| {
            let row = conn
                .query_row(
                    "SELECT m.id, m.channel_id, m.author_id, u.username, u.display_name, u.avatar_url,
                            m.reply_to_id, m.content, m.client_nonce, m.created_at, m.edited_at
                     FROM messages m
                     JOIN users u ON u.id = m.author_id
                     WHERE m.id = ?1 AND m.deleted_at IS NULL",
                    [message_id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, Option<String>>(5)?,
                            r.get::<_, Option<String>>(6)?,
                            r.get::<_, String>(7)?,
                            r.get::<_, Option<String>>(8)?,
                            r.get::<_, String>(9)?,
                            r.get::<_, Option<String>>(10)?,
                        ))
                    },
                )
                .optional()
                .map_err(|e| e.to_string())?;

            let Some(r) = row else {
                return Ok(None);
            };

            let mut stmt_men = conn
                .prepare_cached(
                    "SELECT mentioned_user_id FROM message_mentions WHERE message_id = ?1",
                )
                .map_err(|e| e.to_string())?;
            let mentions: Vec<String> = stmt_men
                .query_map([message_id], |m| m.get::<_, String>(0))
                .map_err(|e| e.to_string())?
                .flatten()
                .collect();

            let mut stmt_att = conn
                .prepare_cached(
                    "SELECT id, filename, mime_type, size_bytes FROM attachments WHERE message_id = ?1",
                )
                .map_err(|e| e.to_string())?;
            let attachments: Vec<AttachmentDto> = stmt_att
                .query_map([message_id], |a| {
                    let aid: String = a.get(0)?;
                    let fname: String = a.get(1)?;
                    Ok(AttachmentDto {
                        url: format!("/api/v1/attachments/{aid}/{fname}"),
                        id: aid,
                        filename: fname,
                        mime_type: a.get(2)?,
                        size_bytes: a.get::<_, i64>(3)? as u64,
                    })
                })
                .map_err(|e| e.to_string())?
                .flatten()
                .collect();

            Ok(Some(MessageDto {
                id: r.0,
                channel_id: r.1,
                author_id: r.2,
                author_username: r.3,
                author_display_name: r.4,
                author_avatar_url: r.5,
                reply_to_id: r.6,
                content: r.7,
                mentions,
                attachments,
                client_nonce: r.8,
                created_at: r.9,
                edited_at: r.10,
            }))
        })
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Tin nhắn không tồn tại."))
}

/// Extracts `@username` mentions from text and resolves them to user IDs.
fn extract_mentioned_user_ids(conn: &rusqlite::Connection, content: &str) -> Vec<String> {
    let mut usernames = Vec::new();
    for token in content.split_whitespace() {
        if let Some(rest) = token.strip_prefix('@') {
            let clean: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '.' || *c == '-')
                .collect();
            if clean.len() >= 3 && !usernames.contains(&clean) {
                usernames.push(clean);
            }
        }
    }

    let mut ids = Vec::new();
    for uname in usernames {
        if let Ok(Some(uid)) = conn
            .query_row("SELECT id FROM users WHERE username = ?1", [&uname], |r| {
                r.get::<_, String>(0)
            })
            .optional()
        {
            ids.push(uid);
        }
    }
    ids
}

pub async fn list_messages_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(channel_id): Path<String>,
    Query(query): Query<HistoryQuery>,
) -> Result<Json<CursorPage<MessageDto>>, ApiError> {
    require_channel_permission(&state.db, &channel_id, &auth.user_id, Permissions::VIEW_CHANNEL)?;

    // Strict page size limit (default 40, max 80) so server & client never load massive history into RAM!
    let limit = query.limit.unwrap_or(40).clamp(1, 80);

    let msg_ids: Vec<String> = state
        .db
        .with_read(|conn| {
            let mut ids = Vec::new();
            if let Some(cursor) = &query.before {
                let mut stmt = conn
                    .prepare_cached(
                        "SELECT id FROM messages
                         WHERE channel_id = ?1 AND deleted_at IS NULL AND id < ?2
                         ORDER BY id DESC LIMIT ?3",
                    )
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map(params![channel_id, cursor, (limit + 1) as i64], |r| {
                        r.get::<_, String>(0)
                    })
                    .map_err(|e| e.to_string())?;
                ids.extend(rows.flatten());
            } else {
                let mut stmt = conn
                    .prepare_cached(
                        "SELECT id FROM messages
                         WHERE channel_id = ?1 AND deleted_at IS NULL
                         ORDER BY id DESC LIMIT ?2",
                    )
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map(params![channel_id, (limit + 1) as i64], |r| {
                        r.get::<_, String>(0)
                    })
                    .map_err(|e| e.to_string())?;
                ids.extend(rows.flatten());
            }
            Ok(ids)
        })
        .map_err(ApiError::internal)?;

    let has_more = msg_ids.len() > limit;
    let slice = &msg_ids[..msg_ids.len().min(limit)];
    let mut items = Vec::with_capacity(slice.len());
    // Reverse to chronological ascending order for chat display while keeping cursor at oldest fetched ID
    for mid in slice.iter().rev() {
        if let Ok(dto) = load_message_dto(&state, mid) {
            items.push(dto);
        }
    }
    let next_before_cursor = items.first().map(|m| m.id.clone());

    Ok(Json(CursorPage {
        items,
        next_before_cursor,
        has_more,
    }))
}

pub async fn send_message_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(channel_id): Path<String>,
    Json(req): Json<SendMessageRequest>,
) -> Result<Json<MessageDto>, ApiError> {
    state.rate_limiter.check(
        &format!("msg:{}", auth.user_id),
        20,
        Duration::from_secs(10),
    )?;

    require_channel_permission(&state.db, &channel_id, &auth.user_id, Permissions::SEND_MESSAGES)?;

    let content = req.content.trim();
    if content.is_empty() || content.chars().count() > 4000 {
        return Err(ApiError::bad_request(
            "Nội dung tin nhắn phải từ 1 đến 4000 ký tự.",
        ));
    }

    let message_id = new_ulid();
    let created_at = now_iso();

    let mentioned_ids = state
        .db
        .with_write(|conn| {
            if let Some(reply_id) = &req.reply_to_id {
                let valid_reply: bool = conn
                    .query_row(
                        "SELECT 1 FROM messages WHERE id = ?1 AND channel_id = ?2 AND deleted_at IS NULL",
                        params![reply_id, channel_id],
                        |_| Ok(true),
                    )
                    .optional()
                    .map_err(|e| e.to_string())?
                    .unwrap_or(false);
                if !valid_reply {
                    return Err("BAD_REPLY".into());
                }
            }

            conn.execute(
                "INSERT INTO messages (id, channel_id, author_id, reply_to_id, content, client_nonce, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    message_id,
                    channel_id,
                    auth.user_id,
                    req.reply_to_id,
                    content,
                    req.client_nonce,
                    created_at
                ],
            )
            .map_err(|e| e.to_string())?;

            let mentions = extract_mentioned_user_ids(conn, content);
            for uid in &mentions {
                let _ = conn.execute(
                    "INSERT OR IGNORE INTO message_mentions (message_id, mentioned_user_id) VALUES (?1, ?2)",
                    params![message_id, uid],
                );
                if uid != &auth.user_id {
                    let _ = conn.execute(
                        "INSERT INTO read_states (user_id, channel_id, last_read_message_id, mention_count, updated_at)
                         VALUES (?1, ?2, NULL, 1, ?3)
                         ON CONFLICT(user_id, channel_id) DO UPDATE SET mention_count = mention_count + 1, updated_at = ?3",
                        params![uid, channel_id, created_at],
                    );
                }
            }

            // Author has obviously read up to their own message
            let _ = conn.execute(
                "INSERT INTO read_states (user_id, channel_id, last_read_message_id, mention_count, updated_at)
                 VALUES (?1, ?2, ?3, 0, ?4)
                 ON CONFLICT(user_id, channel_id) DO UPDATE SET last_read_message_id = ?3, mention_count = 0, updated_at = ?4",
                params![auth.user_id, channel_id, message_id, created_at],
            );

            Ok(mentions)
        })
        .map_err(|e| {
            if e == "BAD_REPLY" {
                ApiError::bad_request("Tin nhắn được trả lời không tồn tại trong kênh này.")
            } else {
                ApiError::internal(e)
            }
        })?;

    let dto = load_message_dto(&state, &message_id)?;
    state.broadcast_channel(&channel_id, &ServerWsEvent::MessageCreated(dto.clone()));

    // Push live unread/mention state updates to mentioned users
    for uid in mentioned_ids {
        if uid != auth.user_id {
            if let Ok(rs) = compute_read_state(&state, &uid, &channel_id) {
                state.send_to_user(&uid, &ServerWsEvent::ReadStateUpdated(rs));
            }
        }
    }

    Ok(Json(dto))
}

pub async fn edit_message_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path((channel_id, message_id)): Path<(String, String)>,
    Json(req): Json<EditMessageRequest>,
) -> Result<Json<MessageDto>, ApiError> {
    require_channel_permission(&state.db, &channel_id, &auth.user_id, Permissions::VIEW_CHANNEL)?;
    let content = req.content.trim();
    if content.is_empty() || content.chars().count() > 4000 {
        return Err(ApiError::bad_request(
            "Nội dung tin nhắn phải từ 1 đến 4000 ký tự.",
        ));
    }

    let edited_at = now_iso();
    state
        .db
        .with_write(|conn| {
            let author: Option<String> = conn
                .query_row(
                    "SELECT author_id FROM messages WHERE id = ?1 AND channel_id = ?2 AND deleted_at IS NULL",
                    params![message_id, channel_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;

            let Some(author_id) = author else {
                return Err("NOT_FOUND".into());
            };
            if author_id != auth.user_id {
                return Err("FORBIDDEN".into());
            }

            conn.execute(
                "UPDATE messages SET content = ?1, edited_at = ?2 WHERE id = ?3",
                params![content, edited_at, message_id],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .map_err(|e| match e.as_str() {
            "NOT_FOUND" => ApiError::not_found("Tin nhắn không tồn tại."),
            "FORBIDDEN" => ApiError::forbidden("Chỉ tác giả mới có quyền chỉnh sửa tin nhắn."),
            _ => ApiError::internal(e),
        })?;

    let dto = load_message_dto(&state, &message_id)?;
    state.broadcast_channel(&channel_id, &ServerWsEvent::MessageUpdated(dto.clone()));
    Ok(Json(dto))
}

pub async fn delete_message_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path((channel_id, message_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (_, _, perms) =
        require_channel_permission(&state.db, &channel_id, &auth.user_id, Permissions::VIEW_CHANNEL)?;

    let deleted_at = now_iso();
    let storage_keys: Vec<String> = state
        .db
        .with_write(|conn| {
            let author: Option<String> = conn
                .query_row(
                    "SELECT author_id FROM messages WHERE id = ?1 AND channel_id = ?2 AND deleted_at IS NULL",
                    params![message_id, channel_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;

            let Some(author_id) = author else {
                return Err("NOT_FOUND".into());
            };
            if author_id != auth.user_id && !perms.has(Permissions::MANAGE_MESSAGES) {
                return Err("FORBIDDEN".into());
            }

            let mut st = conn
                .prepare("SELECT storage_key FROM attachments WHERE message_id = ?1")
                .map_err(|e| e.to_string())?;
            let keys: Vec<String> = st
                .query_map([&message_id], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?
                .flatten()
                .collect();

            conn.execute(
                "UPDATE messages SET deleted_at = ?1, content = '[đã xóa]' WHERE id = ?2",
                params![deleted_at, message_id],
            )
            .map_err(|e| e.to_string())?;
            conn.execute("DELETE FROM attachments WHERE message_id = ?1", [&message_id])
                .map_err(|e| e.to_string())?;

            Ok(keys)
        })
        .map_err(|e| match e.as_str() {
            "NOT_FOUND" => ApiError::not_found("Tin nhắn không tồn tại."),
            "FORBIDDEN" => ApiError::forbidden("Bạn không có quyền xóa tin nhắn này."),
            _ => ApiError::internal(e),
        })?;

    // Immediately reclaim attachment disk space when message is deleted
    for key in storage_keys {
        let _ = std::fs::remove_file(state.config.uploads_dir.join(key));
    }

    state.broadcast_channel(
        &channel_id,
        &ServerWsEvent::MessageDeleted {
            channel_id: channel_id.clone(),
            message_id,
        },
    );
    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub async fn search_messages_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Query(query): Query<SearchQuery>,
) -> Result<Json<Vec<MessageDto>>, ApiError> {
    let raw_q = query.q.trim();
    if raw_q.is_empty() {
        return Ok(Json(Vec::new()));
    }
    let limit = query.limit.unwrap_or(25).clamp(1, 50);

    // Sanitize FTS5 query into safe double-quoted literal phrase tokens
    let safe_fts: String = raw_q
        .split_whitespace()
        .map(|tok| format!("\"{}\"", tok.replace('"', "")))
        .collect::<Vec<_>>()
        .join(" AND ");

    let candidate_pairs: Vec<(String, String)> = state
        .db
        .with_read(|conn| {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT f.message_id, f.channel_id
                     FROM messages_fts f
                     JOIN messages m ON m.id = f.message_id
                     WHERE messages_fts MATCH ?1 AND m.deleted_at IS NULL
                     ORDER BY f.message_id DESC LIMIT 120",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([&safe_fts], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .map_err(|e| e.to_string())?;
            Ok(rows.flatten().collect())
        })
        .map_err(ApiError::internal)?;

    let mut results = Vec::new();
    for (mid, cid) in candidate_pairs {
        if let Some(filter_ch) = &query.channel_id {
            if &cid != filter_ch {
                continue;
            }
        }
        // Strictly enforce server-side RBAC on every search hit!
        if let Ok((guild_opt, _, perms)) = channel_permissions_for_user(&state.db, &cid, &auth.user_id)
        {
            if !perms.has(Permissions::VIEW_CHANNEL) {
                continue;
            }
            if let Some(filter_gid) = &query.guild_id {
                if guild_opt.as_deref() != Some(filter_gid.as_str()) {
                    continue;
                }
            }
            if let Ok(dto) = load_message_dto(&state, &mid) {
                results.push(dto);
                if results.len() >= limit {
                    break;
                }
            }
        }
    }

    Ok(Json(results))
}

pub fn compute_read_state(
    state: &AppState,
    user_id: &str,
    channel_id: &str,
) -> Result<ReadStateDto, ApiError> {
    state
        .db
        .with_read(|conn| {
            let row: Option<(Option<String>, i64)> = conn
                .query_row(
                    "SELECT last_read_message_id, mention_count FROM read_states WHERE user_id = ?1 AND channel_id = ?2",
                    params![user_id, channel_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(|e| e.to_string())?;

            let (last_read, mentions) = row.unwrap_or((None, 0));
            let unread: i64 = if let Some(ref lr) = last_read {
                conn.query_row(
                    "SELECT COUNT(*) FROM messages WHERE channel_id = ?1 AND deleted_at IS NULL AND id > ?2",
                    params![channel_id, lr],
                    |r| r.get(0),
                )
                .unwrap_or(0)
            } else {
                conn.query_row(
                    "SELECT COUNT(*) FROM messages WHERE channel_id = ?1 AND deleted_at IS NULL",
                    [channel_id],
                    |r| r.get(0),
                )
                .unwrap_or(0)
            };

            Ok(ReadStateDto {
                channel_id: channel_id.to_string(),
                last_read_message_id: last_read,
                unread_count: unread.min(999) as u32,
                mention_count: mentions.max(0) as u32,
            })
        })
        .map_err(ApiError::internal)
}

pub async fn list_read_states_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> Result<Json<Vec<ReadStateDto>>, ApiError> {
    let channel_ids: Vec<String> = state
        .db
        .with_read(|conn| {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT c.id FROM channels c
                     LEFT JOIN guild_members gm ON gm.guild_id = c.guild_id AND gm.user_id = ?1
                     LEFT JOIN dm_participants dp ON dp.channel_id = c.id AND dp.user_id = ?1
                     WHERE gm.user_id IS NOT NULL OR dp.user_id IS NOT NULL",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([&auth.user_id], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?;
            Ok(rows.flatten().collect())
        })
        .map_err(ApiError::internal)?;

    let mut out = Vec::new();
    for cid in channel_ids {
        if let Ok((_, _, perms)) = channel_permissions_for_user(&state.db, &cid, &auth.user_id) {
            if perms.has(Permissions::VIEW_CHANNEL) {
                if let Ok(rs) = compute_read_state(&state, &auth.user_id, &cid) {
                    if rs.unread_count > 0 || rs.mention_count > 0 {
                        out.push(rs);
                    }
                }
            }
        }
    }
    Ok(Json(out))
}

// ============================================================================
// Safe Bounded Attachments (Enforces configurable small MB cap & forces attachment disposition)
// ============================================================================

pub async fn upload_attachment_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(channel_id): Path<String>,
    mut multipart: Multipart,
) -> Result<Json<MessageDto>, ApiError> {
    state.rate_limiter.check(
        &format!("upload:{}", auth.user_id),
        6,
        Duration::from_secs(30),
    )?;
    require_channel_permission(
        &state.db,
        &channel_id,
        &auth.user_id,
        Permissions::SEND_MESSAGES | Permissions::ATTACH_FILES,
    )?;

    let mut caption = String::new();
    let mut file_bytes: Option<Vec<u8>> = None;
    let mut filename = String::from("attachment.bin");
    let mut mime_type = String::from("application/octet-stream");

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("Lỗi đọc multipart: {e}")))?
    {
        let field_name = field.name().unwrap_or("").to_string();
        if field_name == "content" {
            caption = field.text().await.unwrap_or_default();
        } else if field_name == "file" {
            if let Some(fname) = field.file_name() {
                filename = sanitize_filename(fname);
            }
            if let Some(ct) = field.content_type() {
                mime_type = ct.to_string();
            }
            let data = field
                .bytes()
                .await
                .map_err(|_| ApiError::bad_request("Tệp vượt quá giới hạn dung lượng cho phép."))?;
            if data.len() > state.config.max_attachment_bytes {
                return Err(ApiError::bad_request(format!(
                    "Dung lượng tệp vượt quá giới hạn {} MB.",
                    state.config.max_attachment_bytes / (1024 * 1024)
                )));
            }
            file_bytes = Some(data.to_vec());
        }
    }

    let Some(bytes) = file_bytes else {
        return Err(ApiError::bad_request("Không tìm thấy trường 'file' đính kèm."));
    };
    if bytes.is_empty() {
        return Err(ApiError::bad_request("Tệp đính kèm rỗng."));
    }

    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let sha256 = hex::encode(hasher.finalize());

    let att_id = new_ulid();
    let msg_id = new_ulid();
    let storage_key = format!("{att_id}_{filename}");
    let disk_path = state.config.uploads_dir.join(&storage_key);

    tokio::fs::write(&disk_path, &bytes)
        .await
        .map_err(|e| ApiError::internal(format!("Không thể lưu tệp đính kèm: {e}")))?;

    let msg_text = if caption.trim().is_empty() {
        format!("[Tệp đính kèm: {filename}]")
    } else {
        caption.trim().chars().take(4000).collect()
    };
    let created_at = now_iso();

    state
        .db
        .with_write(|conn| {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            tx.execute(
                "INSERT INTO messages (id, channel_id, author_id, content, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![msg_id, channel_id, auth.user_id, msg_text, created_at],
            )
            .map_err(|e| e.to_string())?;

            tx.execute(
                "INSERT INTO attachments (id, message_id, filename, mime_type, size_bytes, storage_key, sha256)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    att_id,
                    msg_id,
                    filename,
                    mime_type,
                    bytes.len() as i64,
                    storage_key,
                    sha256
                ],
            )
            .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;
            Ok(())
        })
        .map_err(ApiError::internal)?;

    let dto = load_message_dto(&state, &msg_id)?;
    let _ = list_channel_permitted_viewers(&state.db, &channel_id);
    state.broadcast_channel(&channel_id, &ServerWsEvent::MessageCreated(dto.clone()));
    Ok(Json(dto))
}

pub async fn download_attachment_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path((attachment_id, _filename)): Path<(String, String)>,
) -> Result<impl IntoResponse, ApiError> {
    let row = state
        .db
        .with_read(|conn| {
            conn.query_row(
                "SELECT a.filename, a.mime_type, a.storage_key, m.channel_id
                 FROM attachments a
                 JOIN messages m ON m.id = a.message_id
                 WHERE a.id = ?1 AND m.deleted_at IS NULL",
                [&attachment_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()
            .map_err(|e| e.to_string())
        })
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Tệp đính kèm không tồn tại."))?;

    // Verify viewer actually has VIEW_CHANNEL permission before serving attachment bytes!
    require_channel_permission(&state.db, &row.3, &auth.user_id, Permissions::VIEW_CHANNEL)?;

    let disk_path = state.config.uploads_dir.join(&row.2);
    let bytes = tokio::fs::read(&disk_path)
        .await
        .map_err(|_| ApiError::not_found("Dữ liệu tệp không còn trên ổ đĩa."))?;

    // Prevent XSS via active HTML/SVG mime execution: force safe Content-Disposition: attachment unless safe raster image
    let safe_inline_image = matches!(
        row.1.as_str(),
        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    );
    let content_type = if safe_inline_image {
        row.1.as_str()
    } else {
        "application/octet-stream"
    };
    let disposition = if safe_inline_image {
        format!("inline; filename=\"{}\"", sanitize_filename(&row.0))
    } else {
        format!("attachment; filename=\"{}\"", sanitize_filename(&row.0))
    };

    let mut headers = HeaderMap::new();
    if let Ok(ct) = HeaderValue::from_str(content_type) {
        headers.insert(CONTENT_TYPE, ct);
    }
    if let Ok(cd) = HeaderValue::from_str(&disposition) {
        headers.insert(CONTENT_DISPOSITION, cd);
    }

    Ok((headers, Body::from(bytes)))
}
