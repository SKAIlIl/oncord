use crate::db::{new_ulid, now_iso};
use crate::routes_auth::load_user_profile;
use crate::security::{ApiError, AuthUser};
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    Json,
};
use oncord_protocol::{
    CreateDmRequest, DmChannelDto, FriendRequestPayload, RelationshipDto, RelationshipKind,
    ServerWsEvent,
};
use rusqlite::{params, OptionalExtension};
use std::sync::Arc;

fn str_to_rel_kind(s: &str) -> RelationshipKind {
    match s {
        "pending_incoming" => RelationshipKind::PendingIncoming,
        "pending_outgoing" => RelationshipKind::PendingOutgoing,
        "blocked" => RelationshipKind::Blocked,
        _ => RelationshipKind::Friend,
    }
}

pub async fn list_relationships_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> Result<Json<Vec<RelationshipDto>>, ApiError> {
    let rows: Vec<(String, String, String)> = state
        .db
        .with_read(|conn| {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT target_id, kind, updated_at FROM relationships
                     WHERE user_id = ?1 ORDER BY updated_at DESC",
                )
                .map_err(|e| e.to_string())?;
            let it = stmt
                .query_map([&auth.user_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(|e| e.to_string())?;
            Ok(it.flatten().collect())
        })
        .map_err(ApiError::internal)?;

    let mut out = Vec::with_capacity(rows.len());
    for (tid, kind_str, updated_at) in rows {
        if let Ok(target_user) = load_user_profile(&state, &tid, false) {
            out.push(RelationshipDto {
                target_user,
                kind: str_to_rel_kind(&kind_str),
                updated_at,
            });
        }
    }
    Ok(Json(out))
}

pub async fn send_friend_request_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Json(req): Json<FriendRequestPayload>,
) -> Result<Json<RelationshipDto>, ApiError> {
    let target_uname = req.target_username.trim();
    if target_uname.is_empty() {
        return Err(ApiError::bad_request("Vui lòng nhập tên người dùng."));
    }

    let now_str = now_iso();
    let (target_id, resulting_kind) = state
        .db
        .with_write(|conn| {
            let tid: Option<String> = conn
                .query_row(
                    "SELECT id FROM users WHERE username = ?1",
                    [target_uname],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;

            let Some(target_id) = tid else {
                return Err("NOT_FOUND".into());
            };
            if target_id == auth.user_id {
                return Err("SELF".into());
            }

            let existing_their: Option<String> = conn
                .query_row(
                    "SELECT kind FROM relationships WHERE user_id = ?1 AND target_id = ?2",
                    params![target_id, auth.user_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;

            if existing_their.as_deref() == Some("blocked") {
                return Err("BLOCKED".into());
            }

            let existing_mine: Option<String> = conn
                .query_row(
                    "SELECT kind FROM relationships WHERE user_id = ?1 AND target_id = ?2",
                    params![auth.user_id, target_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;

            if existing_mine.as_deref() == Some("friend") {
                return Ok((target_id, RelationshipKind::Friend));
            }

            // Mutual request -> auto-accept friendship!
            if existing_mine.as_deref() == Some("pending_incoming") {
                conn.execute(
                    "UPDATE relationships SET kind = 'friend', updated_at = ?1
                     WHERE (user_id = ?2 AND target_id = ?3) OR (user_id = ?3 AND target_id = ?2)",
                    params![now_str, auth.user_id, target_id],
                )
                .map_err(|e| e.to_string())?;
                return Ok((target_id, RelationshipKind::Friend));
            }

            let tx = conn.transaction().map_err(|e| e.to_string())?;
            tx.execute(
                "INSERT OR REPLACE INTO relationships (user_id, target_id, kind, updated_at)
                 VALUES (?1, ?2, 'pending_outgoing', ?3)",
                params![auth.user_id, target_id, now_str],
            )
            .map_err(|e| e.to_string())?;
            tx.execute(
                "INSERT OR REPLACE INTO relationships (user_id, target_id, kind, updated_at)
                 VALUES (?1, ?2, 'pending_incoming', ?3)",
                params![target_id, auth.user_id, now_str],
            )
            .map_err(|e| e.to_string())?;
            tx.commit().map_err(|e| e.to_string())?;

            Ok((target_id, RelationshipKind::PendingOutgoing))
        })
        .map_err(|e| match e.as_str() {
            "NOT_FOUND" => ApiError::not_found("Không tìm thấy người dùng với tên này."),
            "SELF" => ApiError::bad_request("Không thể tự kết bạn với chính mình."),
            "BLOCKED" => ApiError::forbidden("Không thể gửi lời mời kết bạn tới người dùng này."),
            _ => ApiError::internal(e),
        })?;

    let target_profile = load_user_profile(&state, &target_id, false)?;
    let my_profile = load_user_profile(&state, &auth.user_id, false)?;

    let their_kind = if resulting_kind == RelationshipKind::Friend {
        RelationshipKind::Friend
    } else {
        RelationshipKind::PendingIncoming
    };
    state.send_to_user(
        &target_id,
        &ServerWsEvent::RelationshipUpdated(RelationshipDto {
            target_user: my_profile,
            kind: their_kind,
            updated_at: now_str.clone(),
        }),
    );

    Ok(Json(RelationshipDto {
        target_user: target_profile,
        kind: resulting_kind,
        updated_at: now_str,
    }))
}

pub async fn accept_friend_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(target_id): Path<String>,
) -> Result<Json<RelationshipDto>, ApiError> {
    let now_str = now_iso();
    state
        .db
        .with_write(|conn| {
            let kind: Option<String> = conn
                .query_row(
                    "SELECT kind FROM relationships WHERE user_id = ?1 AND target_id = ?2",
                    params![auth.user_id, target_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;
            if kind.as_deref() != Some("pending_incoming") {
                return Err("NO_PENDING".into());
            }
            conn.execute(
                "UPDATE relationships SET kind = 'friend', updated_at = ?1
                 WHERE (user_id = ?2 AND target_id = ?3) OR (user_id = ?3 AND target_id = ?2)",
                params![now_str, auth.user_id, target_id],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .map_err(|e| {
            if e == "NO_PENDING" {
                ApiError::bad_request("Không có lời mời kết bạn đang chờ từ người dùng này.")
            } else {
                ApiError::internal(e)
            }
        })?;

    let target_profile = load_user_profile(&state, &target_id, false)?;
    let my_profile = load_user_profile(&state, &auth.user_id, false)?;
    state.send_to_user(
        &target_id,
        &ServerWsEvent::RelationshipUpdated(RelationshipDto {
            target_user: my_profile,
            kind: RelationshipKind::Friend,
            updated_at: now_str.clone(),
        }),
    );

    Ok(Json(RelationshipDto {
        target_user: target_profile,
        kind: RelationshipKind::Friend,
        updated_at: now_str,
    }))
}

pub async fn remove_relationship_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(target_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    state
        .db
        .with_write(|conn| {
            let my_kind: Option<String> = conn
                .query_row(
                    "SELECT kind FROM relationships WHERE user_id = ?1 AND target_id = ?2",
                    params![auth.user_id, target_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;

            conn.execute(
                "DELETE FROM relationships WHERE user_id = ?1 AND target_id = ?2",
                params![auth.user_id, target_id],
            )
            .map_err(|e| e.to_string())?;

            if my_kind.as_deref() != Some("blocked") {
                conn.execute(
                    "DELETE FROM relationships WHERE user_id = ?1 AND target_id = ?2 AND kind != 'blocked'",
                    params![target_id, auth.user_id],
                )
                .map_err(|e| e.to_string())?;
            }
            Ok(())
        })
        .map_err(ApiError::internal)?;

    state.send_to_user(
        &target_id,
        &ServerWsEvent::RelationshipRemoved {
            target_user_id: auth.user_id,
        },
    );
    Ok(Json(serde_json::json!({ "removed": true })))
}

pub async fn block_user_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(target_id): Path<String>,
) -> Result<Json<RelationshipDto>, ApiError> {
    if target_id == auth.user_id {
        return Err(ApiError::bad_request("Không thể tự chặn chính mình."));
    }
    let now_str = now_iso();
    state
        .db
        .with_write(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO relationships (user_id, target_id, kind, updated_at)
                 VALUES (?1, ?2, 'blocked', ?3)",
                params![auth.user_id, target_id, now_str],
            )
            .map_err(|e| e.to_string())?;
            conn.execute(
                "DELETE FROM relationships WHERE user_id = ?1 AND target_id = ?2 AND kind != 'blocked'",
                params![target_id, auth.user_id],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .map_err(ApiError::internal)?;

    state.send_to_user(
        &target_id,
        &ServerWsEvent::RelationshipRemoved {
            target_user_id: auth.user_id,
        },
    );
    let target_profile = load_user_profile(&state, &target_id, false)?;
    Ok(Json(RelationshipDto {
        target_user: target_profile,
        kind: RelationshipKind::Blocked,
        updated_at: now_str,
    }))
}

// ============================================================================
// Direct Messages (1-1 DM & Group DM)
// ============================================================================

pub fn load_dm_dto(state: &AppState, channel_id: &str) -> Result<DmChannelDto, ApiError> {
    let (kind, name, created_at, participant_ids, last_msg) = state
        .db
        .with_read(|conn| {
            let row = conn
                .query_row(
                    "SELECT kind, name, created_at FROM channels WHERE id = ?1 AND guild_id IS NULL",
                    [channel_id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    },
                )
                .optional()
                .map_err(|e| e.to_string())?
                .ok_or_else(|| "NOT_FOUND".to_string())?;

            let mut st = conn
                .prepare_cached("SELECT user_id FROM dm_participants WHERE channel_id = ?1")
                .map_err(|e| e.to_string())?;
            let pids: Vec<String> = st
                .query_map([channel_id], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?
                .flatten()
                .collect();

            let last_id: Option<String> = conn
                .query_row(
                    "SELECT id FROM messages WHERE channel_id = ?1 AND deleted_at IS NULL ORDER BY id DESC LIMIT 1",
                    [channel_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(|e| e.to_string())?;

            Ok((row.0, row.1, row.2, pids, last_id))
        })
        .map_err(|e| {
            if e == "NOT_FOUND" {
                ApiError::not_found("Cuộc trò chuyện không tồn tại.")
            } else {
                ApiError::internal(e)
            }
        })?;

    let mut participants = Vec::with_capacity(participant_ids.len());
    for uid in participant_ids {
        if let Ok(p) = load_user_profile(&state, &uid, false) {
            participants.push(p);
        }
    }

    let is_group = kind == "group_dm";
    Ok(DmChannelDto {
        id: channel_id.to_string(),
        name: if is_group { Some(name) } else { None },
        is_group,
        participants,
        last_message_id: last_msg,
        created_at,
    })
}

pub async fn list_dms_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> Result<Json<Vec<DmChannelDto>>, ApiError> {
    let ids: Vec<String> = state
        .db
        .with_read(|conn| {
            let mut st = conn
                .prepare_cached(
                    "SELECT dp.channel_id FROM dm_participants dp
                     JOIN channels c ON c.id = dp.channel_id
                     WHERE dp.user_id = ?1 ORDER BY c.id DESC",
                )
                .map_err(|e| e.to_string())?;
            let rows = st
                .query_map([&auth.user_id], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?;
            Ok(rows.flatten().collect())
        })
        .map_err(ApiError::internal)?;

    let mut dms = Vec::with_capacity(ids.len());
    for cid in ids {
        if let Ok(dto) = load_dm_dto(&state, &cid) {
            dms.push(dto);
        }
    }
    Ok(Json(dms))
}

pub async fn create_dm_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Json(req): Json<CreateDmRequest>,
) -> Result<Json<DmChannelDto>, ApiError> {
    let mut others: Vec<String> = req
        .participant_ids
        .into_iter()
        .filter(|id| id != &auth.user_id)
        .collect();
    others.sort();
    others.dedup();

    if others.is_empty() || others.len() > 9 {
        return Err(ApiError::bad_request(
            "Cuộc trò chuyện trực tiếp cần từ 1 đến 9 thành viên khác.",
        ));
    }

    let is_group = others.len() > 1;
    let channel_id = state
        .db
        .with_write(|conn| {
            // Check privacy & blocks
            for oid in &others {
                let blocked: bool = conn
                    .query_row(
                        "SELECT 1 FROM relationships
                         WHERE ((user_id = ?1 AND target_id = ?2) OR (user_id = ?2 AND target_id = ?1))
                           AND kind = 'blocked'",
                        params![auth.user_id, oid],
                        |_| Ok(true),
                    )
                    .optional()
                    .map_err(|e| e.to_string())?
                    .unwrap_or(false);
                if blocked {
                    return Err("BLOCKED".into());
                }

                let allow_strangers: i32 = conn
                    .query_row(
                        "SELECT allow_dms_from_strangers FROM users WHERE id = ?1",
                        [oid],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(|e| e.to_string())?
                    .ok_or_else(|| "USER_NOT_FOUND".to_string())?;

                if allow_strangers == 0 {
                    let is_friend: bool = conn
                        .query_row(
                            "SELECT 1 FROM relationships WHERE user_id = ?1 AND target_id = ?2 AND kind = 'friend'",
                            params![auth.user_id, oid],
                            |_| Ok(true),
                        )
                        .optional()
                        .map_err(|e| e.to_string())?
                        .unwrap_or(false);
                    if !is_friend {
                        return Err("PRIVACY_DENIED".into());
                    }
                }
            }

            // Reuse existing 1-1 DM channel if present
            if !is_group {
                let target_id = &others[0];
                if let Some(existing) = conn
                    .query_row(
                        "SELECT c.id FROM channels c
                         JOIN dm_participants p1 ON p1.channel_id = c.id AND p1.user_id = ?1
                         JOIN dm_participants p2 ON p2.channel_id = c.id AND p2.user_id = ?2
                         WHERE c.kind = 'dm' LIMIT 1",
                        params![auth.user_id, target_id],
                        |r| r.get::<_, String>(0),
                    )
                    .optional()
                    .map_err(|e| e.to_string())?
                {
                    return Ok(existing);
                }
            }

            let cid = new_ulid();
            let kind = if is_group { "group_dm" } else { "dm" };
            let name = req
                .group_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(if is_group { "Nhóm Trò Chuyện" } else { "DM" });

            let tx = conn.transaction().map_err(|e| e.to_string())?;
            tx.execute(
                "INSERT INTO channels (id, guild_id, kind, name, is_private) VALUES (?1, NULL, ?2, ?3, 1)",
                params![cid, kind, name],
            )
            .map_err(|e| e.to_string())?;

            tx.execute(
                "INSERT INTO dm_participants (channel_id, user_id) VALUES (?1, ?2)",
                params![cid, auth.user_id],
            )
            .map_err(|e| e.to_string())?;
            for oid in &others {
                tx.execute(
                    "INSERT INTO dm_participants (channel_id, user_id) VALUES (?1, ?2)",
                    params![cid, oid],
                )
                .map_err(|e| e.to_string())?;
            }
            tx.commit().map_err(|e| e.to_string())?;
            Ok(cid)
        })
        .map_err(|e| match e.as_str() {
            "USER_NOT_FOUND" => ApiError::not_found("Người nhận không tồn tại."),
            "BLOCKED" => ApiError::forbidden("Không thể nhắn tin do một trong hai bên đã chặn."),
            "PRIVACY_DENIED" => {
                ApiError::forbidden("Người dùng này chỉ nhận tin nhắn trực tiếp từ bạn bè.")
            }
            _ => ApiError::internal(e),
        })?;

    let dto = load_dm_dto(&state, &channel_id)?;
    let refs: Vec<&str> = dto.participants.iter().map(|u| u.id.as_str()).collect();
    state.send_to_users(refs, &ServerWsEvent::DmChannelCreated(dto.clone()));
    Ok(Json(dto))
}
