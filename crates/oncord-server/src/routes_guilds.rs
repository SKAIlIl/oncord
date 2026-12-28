use crate::db::{new_ulid, now_iso};
use crate::rbac::{
    channel_permissions_for_user, require_channel_permission, require_guild_permission,
};
use crate::routes_auth::load_user_profile;
use crate::security::{generate_opaque_token, ApiError, AuthUser};
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    Json,
};
use chrono::{Duration as ChronoDuration, Utc};
use oncord_protocol::{
    CategoryDto, ChannelDto, ChannelKind, CreateCategoryRequest, CreateChannelRequest,
    CreateGuildRequest, CreateInviteRequest, CreateRoleRequest, DeleteGuildRequest, GuildDetailsDto,
    GuildDto, GuildMemberDto, InviteDto, OverwriteTargetKind, PermissionOverwrite, Permissions,
    RoleDto, ServerWsEvent, TransferOwnershipRequest, UpdateChannelRequest, UpdateGuildRequest,
    UpdateRoleRequest, UpsertOverwriteRequest, VoiceParticipantState,
};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use std::sync::Arc;

#[derive(Debug, Deserialize)]
pub struct AssignRolesPayload {
    pub role_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct VoiceModerationPayload {
    pub server_mute: Option<bool>,
    pub move_to_channel_id: Option<String>,
}

fn kind_to_str(k: ChannelKind) -> &'static str {
    match k {
        ChannelKind::Text => "text",
        ChannelKind::Voice => "voice",
        ChannelKind::MeetingVideo => "meeting_video",
    }
}

fn str_to_kind(s: &str) -> ChannelKind {
    match s {
        "voice" => ChannelKind::Voice,
        "meeting_video" => ChannelKind::MeetingVideo,
        _ => ChannelKind::Text,
    }
}

pub fn load_guild_dto(state: &AppState, guild_id: &str) -> Result<GuildDto, ApiError> {
    state
        .db
        .with_read(|conn| {
            conn.query_row(
                "SELECT g.id, g.owner_id, g.name, g.description, g.icon_url, g.created_at,
                        (SELECT COUNT(*) FROM guild_members gm WHERE gm.guild_id = g.id)
                 FROM guilds g WHERE g.id = ?1",
                [guild_id],
                |r| {
                    Ok(GuildDto {
                        id: r.get(0)?,
                        owner_id: r.get(1)?,
                        name: r.get(2)?,
                        description: r.get(3)?,
                        icon_url: r.get(4)?,
                        created_at: r.get(5)?,
                        member_count: r.get::<_, i64>(6)? as u32,
                    })
                },
            )
            .optional()
            .map_err(|e| e.to_string())
        })
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Máy chủ không tồn tại."))
}

pub fn load_channel_dto(state: &AppState, channel_id: &str) -> Result<ChannelDto, ApiError> {
    state
        .db
        .with_read(|conn| {
            let row = conn
                .query_row(
                    "SELECT id, guild_id, category_id, kind, name, topic, position, is_private, bitrate_kbps, user_limit
                     FROM channels WHERE id = ?1",
                    [channel_id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, Option<String>>(1)?,
                            r.get::<_, Option<String>>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, String>(4)?,
                            r.get::<_, Option<String>>(5)?,
                            r.get::<_, i32>(6)?,
                            r.get::<_, i32>(7)? != 0,
                            r.get::<_, i32>(8)? as u32,
                            r.get::<_, i32>(9)? as u32,
                        ))
                    },
                )
                .optional()
                .map_err(|e| e.to_string())?;

            let Some(r) = row else {
                return Ok(None);
            };

            let mut stmt = conn
                .prepare_cached(
                    "SELECT target_kind, target_id, allow_bits, deny_bits
                     FROM channel_overwrites WHERE channel_id = ?1",
                )
                .map_err(|e| e.to_string())?;
            let overwrites: Vec<PermissionOverwrite> = stmt
                .query_map([channel_id], |ow| {
                    let tk: String = ow.get(0)?;
                    Ok(PermissionOverwrite {
                        channel_id: channel_id.to_string(),
                        target_kind: if tk == "member" {
                            OverwriteTargetKind::Member
                        } else {
                            OverwriteTargetKind::Role
                        },
                        target_id: ow.get(1)?,
                        allow_bits: ow.get::<_, i64>(2)? as u64,
                        deny_bits: ow.get::<_, i64>(3)? as u64,
                    })
                })
                .map_err(|e| e.to_string())?
                .flatten()
                .collect();

            Ok(Some(ChannelDto {
                id: r.0,
                guild_id: r.1,
                category_id: r.2,
                kind: str_to_kind(&r.3),
                name: r.4,
                topic: r.5,
                position: r.6,
                is_private: r.7,
                bitrate_kbps: r.8,
                user_limit: r.9,
                overwrites,
            }))
        })
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Kênh không tồn tại."))
}

pub async fn list_my_guilds_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
) -> Result<Json<Vec<GuildDto>>, ApiError> {
    let ids: Vec<String> = state
        .db
        .with_read(|conn| {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT guild_id FROM guild_members WHERE user_id = ?1 ORDER BY joined_at ASC",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([&auth.user_id], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?;
            Ok(rows.flatten().collect())
        })
        .map_err(ApiError::internal)?;

    let mut guilds = Vec::with_capacity(ids.len());
    for gid in ids {
        if let Ok(g) = load_guild_dto(&state, &gid) {
            guilds.push(g);
        }
    }
    Ok(Json(guilds))
}

pub async fn create_guild_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Json(req): Json<CreateGuildRequest>,
) -> Result<Json<GuildDetailsDto>, ApiError> {
    let name = req.name.trim();
    if name.len() < 2 || name.len() > 80 {
        return Err(ApiError::bad_request("Tên máy chủ phải từ 2 đến 80 ký tự."));
    }

    let guild_id = new_ulid();
    let everyone_role_id = new_ulid();
    let cat_text_id = new_ulid();
    let cat_voice_id = new_ulid();
    let ch_general_id = new_ulid();
    let ch_voice_id = new_ulid();
    let default_bits = Permissions::default_everyone().bits() as i64;

    state
        .db
        .with_write(|conn| {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            tx.execute(
                "INSERT INTO guilds (id, owner_id, name, description, icon_url) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![guild_id, auth.user_id, name, req.description, req.icon_url],
            )
            .map_err(|e| e.to_string())?;

            tx.execute(
                "INSERT INTO roles (id, guild_id, name, color, position, permissions_bits, is_everyone)
                 VALUES (?1, ?2, '@everyone', '#94a3b8', 0, ?3, 1)",
                params![everyone_role_id, guild_id, default_bits],
            )
            .map_err(|e| e.to_string())?;

            tx.execute(
                "INSERT INTO guild_members (guild_id, user_id) VALUES (?1, ?2)",
                params![guild_id, auth.user_id],
            )
            .map_err(|e| e.to_string())?;

            tx.execute(
                "INSERT INTO categories (id, guild_id, name, position) VALUES (?1, ?2, 'Kênh Trò Chuyện', 0)",
                params![cat_text_id, guild_id],
            )
            .map_err(|e| e.to_string())?;

            tx.execute(
                "INSERT INTO categories (id, guild_id, name, position) VALUES (?1, ?2, 'Phòng Thoại & Họp', 1)",
                params![cat_voice_id, guild_id],
            )
            .map_err(|e| e.to_string())?;

            tx.execute(
                "INSERT INTO channels (id, guild_id, category_id, kind, name, topic, position)
                 VALUES (?1, ?2, ?3, 'text', 'chung', 'Kênh thảo luận chung của máy chủ', 0)",
                params![ch_general_id, guild_id, cat_text_id],
            )
            .map_err(|e| e.to_string())?;

            tx.execute(
                "INSERT INTO channels (id, guild_id, category_id, kind, name, position, bitrate_kbps)
                 VALUES (?1, ?2, ?3, 'voice', 'Sảnh Thoại Chính', 0, 64)",
                params![ch_voice_id, guild_id, cat_voice_id],
            )
            .map_err(|e| e.to_string())?;

            tx.execute(
                "INSERT INTO audit_logs (id, guild_id, actor_id, action, target_id)
                 VALUES (?1, ?2, ?3, 'guild.create', ?2)",
                params![new_ulid(), guild_id, auth.user_id],
            )
            .map_err(|e| e.to_string())?;

            tx.commit().map_err(|e| e.to_string())?;
            Ok(())
        })
        .map_err(ApiError::internal)?;

    get_guild_details_handler(State(state), auth, Path(guild_id)).await
}

pub async fn get_guild_details_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(guild_id): Path<String>,
) -> Result<Json<GuildDetailsDto>, ApiError> {
    let _ = require_guild_permission(&state.db, &guild_id, &auth.user_id, Permissions::empty())?;
    let guild = load_guild_dto(&state, &guild_id)?;

    let (categories, all_channel_ids, roles, member_rows) = state
        .db
        .with_read(|conn| {
            let mut stmt_cat = conn
                .prepare_cached(
                    "SELECT id, guild_id, name, position FROM categories WHERE guild_id = ?1 ORDER BY position ASC",
                )
                .map_err(|e| e.to_string())?;
            let cats: Vec<CategoryDto> = stmt_cat
                .query_map([&guild_id], |r| {
                    Ok(CategoryDto {
                        id: r.get(0)?,
                        guild_id: r.get(1)?,
                        name: r.get(2)?,
                        position: r.get(3)?,
                    })
                })
                .map_err(|e| e.to_string())?
                .flatten()
                .collect();

            let mut stmt_ch = conn
                .prepare_cached(
                    "SELECT id FROM channels WHERE guild_id = ?1 ORDER BY position ASC, id ASC",
                )
                .map_err(|e| e.to_string())?;
            let ch_ids: Vec<String> = stmt_ch
                .query_map([&guild_id], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?
                .flatten()
                .collect();

            let mut stmt_roles = conn
                .prepare_cached(
                    "SELECT id, guild_id, name, color, position, permissions_bits, is_everyone
                     FROM roles WHERE guild_id = ?1 ORDER BY position DESC",
                )
                .map_err(|e| e.to_string())?;
            let roles: Vec<RoleDto> = stmt_roles
                .query_map([&guild_id], |r| {
                    Ok(RoleDto {
                        id: r.get(0)?,
                        guild_id: r.get(1)?,
                        name: r.get(2)?,
                        color: r.get(3)?,
                        position: r.get(4)?,
                        permissions_bits: r.get::<_, i64>(5)? as u64,
                        is_everyone: r.get::<_, i32>(6)? != 0,
                    })
                })
                .map_err(|e| e.to_string())?
                .flatten()
                .collect();

            let mut stmt_mem = conn
                .prepare_cached(
                    "SELECT user_id, nickname, joined_at FROM guild_members WHERE guild_id = ?1 ORDER BY joined_at ASC",
                )
                .map_err(|e| e.to_string())?;
            let mems: Vec<(String, Option<String>, String)> = stmt_mem
                .query_map([&guild_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(|e| e.to_string())?
                .flatten()
                .collect();

            Ok((cats, ch_ids, roles, mems))
        })
        .map_err(ApiError::internal)?;

    // Only return channels the requester actually has VIEW_CHANNEL permission for!
    let mut channels = Vec::new();
    for cid in &all_channel_ids {
        if let Ok((_, _, perms)) = channel_permissions_for_user(&state.db, cid, &auth.user_id) {
            if perms.has(Permissions::VIEW_CHANNEL) {
                if let Ok(dto) = load_channel_dto(&state, cid) {
                    channels.push(dto);
                }
            }
        }
    }

    let mut members = Vec::with_capacity(member_rows.len());
    for (uid, nick, joined_at) in member_rows {
        let role_ids: Vec<String> = state
            .db
            .with_read(|conn| {
                let mut st = conn
                    .prepare_cached(
                        "SELECT role_id FROM member_roles WHERE guild_id = ?1 AND user_id = ?2",
                    )
                    .map_err(|e| e.to_string())?;
                let rows = st
                    .query_map(params![guild_id, uid], |r| r.get::<_, String>(0))
                    .map_err(|e| e.to_string())?;
                Ok(rows.flatten().collect())
            })
            .unwrap_or_default();

        if let Ok(user) = load_user_profile(&state, &uid, false) {
            members.push(GuildMemberDto {
                guild_id: guild_id.clone(),
                user,
                nickname: nick,
                role_ids,
                joined_at,
            });
        }
    }

    let visible_ch_set: std::collections::HashSet<&str> =
        channels.iter().map(|c| c.id.as_str()).collect();
    let voice_states: Vec<VoiceParticipantState> = {
        let guard = state.voice_rooms.read();
        guard
            .iter()
            .filter(|(cid, _)| visible_ch_set.contains(cid.as_str()))
            .flat_map(|(_, participants)| participants.values().cloned())
            .collect()
    };

    Ok(Json(GuildDetailsDto {
        guild,
        categories,
        channels,
        roles,
        members,
        voice_states,
    }))
}

pub async fn update_guild_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(guild_id): Path<String>,
    Json(req): Json<UpdateGuildRequest>,
) -> Result<Json<GuildDto>, ApiError> {
    require_guild_permission(&state.db, &guild_id, &auth.user_id, Permissions::MANAGE_GUILD)?;

    state
        .db
        .with_write(|conn| {
            if let Some(name) = &req.name {
                let clean = name.trim();
                if clean.len() < 2 || clean.len() > 80 {
                    return Err("BAD_NAME".into());
                }
                conn.execute(
                    "UPDATE guilds SET name = ?1 WHERE id = ?2",
                    params![clean, guild_id],
                )
                .map_err(|e| e.to_string())?;
            }
            if let Some(desc) = &req.description {
                conn.execute(
                    "UPDATE guilds SET description = ?1 WHERE id = ?2",
                    params![desc.trim(), guild_id],
                )
                .map_err(|e| e.to_string())?;
            }
            if let Some(icon) = &req.icon_url {
                conn.execute(
                    "UPDATE guilds SET icon_url = ?1 WHERE id = ?2",
                    params![icon.trim(), guild_id],
                )
                .map_err(|e| e.to_string())?;
            }
            Ok(())
        })
        .map_err(|e| {
            if e == "BAD_NAME" {
                ApiError::bad_request("Tên máy chủ phải từ 2 đến 80 ký tự.")
            } else {
                ApiError::internal(e)
            }
        })?;

    let updated = load_guild_dto(&state, &guild_id)?;
    state.broadcast_guild(&guild_id, &ServerWsEvent::GuildUpdated(updated.clone()));
    Ok(Json(updated))
}

pub async fn transfer_ownership_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(guild_id): Path<String>,
    Json(req): Json<TransferOwnershipRequest>,
) -> Result<Json<GuildDto>, ApiError> {
    let guild = load_guild_dto(&state, &guild_id)?;
    if guild.owner_id != auth.user_id {
        return Err(ApiError::forbidden(
            "Chỉ chủ sở hữu hiện tại mới được chuyển quyền sở hữu máy chủ.",
        ));
    }
    if req.confirm_guild_name.trim() != guild.name {
        return Err(ApiError::bad_request(
            "Tên máy chủ xác nhận không trùng khớp.",
        ));
    }

    state
        .db
        .with_write(|conn| {
            let is_member: bool = conn
                .query_row(
                    "SELECT 1 FROM guild_members WHERE guild_id = ?1 AND user_id = ?2",
                    params![guild_id, req.new_owner_id],
                    |_| Ok(true),
                )
                .optional()
                .map_err(|e| e.to_string())?
                .unwrap_or(false);
            if !is_member {
                return Err("NEW_OWNER_NOT_MEMBER".into());
            }
            conn.execute(
                "UPDATE guilds SET owner_id = ?1 WHERE id = ?2",
                params![req.new_owner_id, guild_id],
            )
            .map_err(|e| e.to_string())?;
            conn.execute(
                "INSERT INTO audit_logs (id, guild_id, actor_id, action, target_id)
                 VALUES (?1, ?2, ?3, 'guild.transfer_ownership', ?4)",
                params![new_ulid(), guild_id, auth.user_id, req.new_owner_id],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .map_err(|e| {
            if e == "NEW_OWNER_NOT_MEMBER" {
                ApiError::bad_request("Người nhận quyền sở hữu phải là thành viên của máy chủ.")
            } else {
                ApiError::internal(e)
            }
        })?;

    let updated = load_guild_dto(&state, &guild_id)?;
    state.broadcast_guild(&guild_id, &ServerWsEvent::GuildUpdated(updated.clone()));
    Ok(Json(updated))
}

pub async fn delete_guild_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(guild_id): Path<String>,
    Json(req): Json<DeleteGuildRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let guild = load_guild_dto(&state, &guild_id)?;
    if guild.owner_id != auth.user_id {
        return Err(ApiError::forbidden(
            "Chỉ chủ sở hữu máy chủ mới có quyền xóa máy chủ.",
        ));
    }
    if req.confirm_guild_name.trim() != guild.name {
        return Err(ApiError::bad_request(
            "Vui lòng nhập chính xác tên máy chủ để xác nhận xóa an toàn.",
        ));
    }

    state.broadcast_guild(
        &guild_id,
        &ServerWsEvent::GuildDeleted {
            guild_id: guild_id.clone(),
        },
    );

    state
        .db
        .with_write(|conn| {
            conn.execute("DELETE FROM guilds WHERE id = ?1", [&guild_id])
                .map_err(|e| e.to_string())?;
            Ok(())
        })
        .map_err(ApiError::internal)?;

    Ok(Json(serde_json::json!({ "deleted": true })))
}

pub async fn leave_guild_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(guild_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let guild = load_guild_dto(&state, &guild_id)?;
    if guild.owner_id == auth.user_id {
        return Err(ApiError::bad_request(
            "Chủ sở hữu cần chuyển quyền sở hữu trước khi rời máy chủ.",
        ));
    }

    state
        .db
        .with_write(|conn| {
            conn.execute(
                "DELETE FROM guild_members WHERE guild_id = ?1 AND user_id = ?2",
                params![guild_id, auth.user_id],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .map_err(ApiError::internal)?;

    state.broadcast_guild(
        &guild_id,
        &ServerWsEvent::MemberRemoved {
            guild_id: guild_id.clone(),
            user_id: auth.user_id,
        },
    );
    Ok(Json(serde_json::json!({ "left": true })))
}

// ============================================================================
// Invites
// ============================================================================

pub async fn create_invite_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(guild_id): Path<String>,
    Json(req): Json<CreateInviteRequest>,
) -> Result<Json<InviteDto>, ApiError> {
    require_guild_permission(&state.db, &guild_id, &auth.user_id, Permissions::CREATE_INVITE)?;
    let guild = load_guild_dto(&state, &guild_id)?;

    let code = generate_opaque_token(6).replace(['-', '_'], "A");
    let expires_at = req.expires_in_hours.map(|h| {
        (Utc::now() + ChronoDuration::hours(i64::from(h.min(720))))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    });
    let created_at = now_iso();

    state
        .db
        .with_write(|conn| {
            conn.execute(
                "INSERT INTO invites (code, guild_id, creator_id, max_uses, uses, expires_at, created_at)
                 VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6)",
                params![code, guild_id, auth.user_id, req.max_uses, expires_at, created_at],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .map_err(ApiError::internal)?;

    Ok(Json(InviteDto {
        code,
        guild_id,
        guild_name: guild.name,
        creator_id: auth.user_id,
        max_uses: req.max_uses,
        uses: 0,
        expires_at,
        created_at,
    }))
}

pub async fn join_invite_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(code): Path<String>,
) -> Result<Json<GuildDetailsDto>, ApiError> {
    let now_str = now_iso();
    let guild_id = state
        .db
        .with_write(|conn| {
            let inv: Option<(String, Option<u32>, u32, Option<String>)> = conn
                .query_row(
                    "SELECT guild_id, max_uses, uses, expires_at FROM invites WHERE code = ?1",
                    [code.trim()],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()
                .map_err(|e| e.to_string())?;

            let Some((gid, max_uses, uses, expires_at)) = inv else {
                return Err("NOT_FOUND".into());
            };

            if let Some(exp) = expires_at {
                if exp <= now_str {
                    return Err("EXPIRED".into());
                }
            }
            if let Some(max) = max_uses {
                if uses >= max {
                    return Err("MAX_USED".into());
                }
            }

            let inserted = conn
                .execute(
                    "INSERT OR IGNORE INTO guild_members (guild_id, user_id) VALUES (?1, ?2)",
                    params![gid, auth.user_id],
                )
                .map_err(|e| e.to_string())?;

            if inserted > 0 {
                conn.execute(
                    "UPDATE invites SET uses = uses + 1 WHERE code = ?1",
                    [code.trim()],
                )
                .map_err(|e| e.to_string())?;
            }
            Ok(gid)
        })
        .map_err(|e| match e.as_str() {
            "NOT_FOUND" => ApiError::not_found("Mã mời không tồn tại."),
            "EXPIRED" => ApiError::bad_request("Mã mời đã hết hạn."),
            "MAX_USED" => ApiError::bad_request("Mã mời đã hết lượt sử dụng."),
            _ => ApiError::internal(e),
        })?;

    if let Ok(user) = load_user_profile(&state, &auth.user_id, false) {
        state.broadcast_guild(
            &guild_id,
            &ServerWsEvent::MemberUpserted(GuildMemberDto {
                guild_id: guild_id.clone(),
                user,
                nickname: None,
                role_ids: Vec::new(),
                joined_at: now_str,
            }),
        );
    }

    get_guild_details_handler(State(state), auth, Path(guild_id)).await
}

// ============================================================================
// Categories & Channels (Text, Voice, Video/Meeting, Private & Role Channels)
// ============================================================================

pub async fn create_category_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(guild_id): Path<String>,
    Json(req): Json<CreateCategoryRequest>,
) -> Result<Json<CategoryDto>, ApiError> {
    require_guild_permission(
        &state.db,
        &guild_id,
        &auth.user_id,
        Permissions::MANAGE_CHANNELS,
    )?;
    let name = req.name.trim();
    if name.is_empty() || name.len() > 64 {
        return Err(ApiError::bad_request("Tên danh mục phải từ 1 đến 64 ký tự."));
    }
    let id = new_ulid();
    let pos = req.position.unwrap_or(0);

    state
        .db
        .with_write(|conn| {
            conn.execute(
                "INSERT INTO categories (id, guild_id, name, position) VALUES (?1, ?2, ?3, ?4)",
                params![id, guild_id, name, pos],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .map_err(ApiError::internal)?;

    Ok(Json(CategoryDto {
        id,
        guild_id,
        name: name.to_string(),
        position: pos,
    }))
}

pub async fn create_channel_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(guild_id): Path<String>,
    Json(req): Json<CreateChannelRequest>,
) -> Result<Json<ChannelDto>, ApiError> {
    require_guild_permission(
        &state.db,
        &guild_id,
        &auth.user_id,
        Permissions::MANAGE_CHANNELS,
    )?;
    let name = req.name.trim();
    if name.is_empty() || name.len() > 80 {
        return Err(ApiError::bad_request("Tên kênh phải từ 1 đến 80 ký tự."));
    }

    let channel_id = new_ulid();
    let pos = req.position.unwrap_or(0);
    let is_private = req.is_private.unwrap_or(false);
    let bitrate = req.bitrate_kbps.unwrap_or(64).clamp(16, 256);
    let user_limit = req.user_limit.unwrap_or(0).min(99);

    state
        .db
        .with_write(|conn| {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            tx.execute(
                "INSERT INTO channels (id, guild_id, category_id, kind, name, topic, position, is_private, bitrate_kbps, user_limit)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    channel_id,
                    guild_id,
                    req.category_id,
                    kind_to_str(req.kind),
                    name,
                    req.topic,
                    pos,
                    i32::from(is_private),
                    bitrate as i32,
                    user_limit as i32
                ],
            )
            .map_err(|e| e.to_string())?;

            if is_private {
                let everyone_id: String = tx
                    .query_row(
                        "SELECT id FROM roles WHERE guild_id = ?1 AND is_everyone = 1",
                        [&guild_id],
                        |r| r.get(0),
                    )
                    .map_err(|e| e.to_string())?;

                tx.execute(
                    "INSERT INTO channel_overwrites (channel_id, target_kind, target_id, allow_bits, deny_bits)
                     VALUES (?1, 'role', ?2, 0, ?3)",
                    params![channel_id, everyone_id, Permissions::VIEW_CHANNEL.bits() as i64],
                )
                .map_err(|e| e.to_string())?;

                if let Some(allowed_roles) = &req.allowed_role_ids {
                    for rid in allowed_roles {
                        tx.execute(
                            "INSERT OR REPLACE INTO channel_overwrites (channel_id, target_kind, target_id, allow_bits, deny_bits)
                             VALUES (?1, 'role', ?2, ?3, 0)",
                            params![channel_id, rid, Permissions::VIEW_CHANNEL.bits() as i64],
                        )
                        .map_err(|e| e.to_string())?;
                    }
                }
            }

            tx.commit().map_err(|e| e.to_string())?;
            Ok(())
        })
        .map_err(ApiError::internal)?;

    let dto = load_channel_dto(&state, &channel_id)?;
    state.broadcast_channel(&channel_id, &ServerWsEvent::ChannelCreated(dto.clone()));
    Ok(Json(dto))
}

pub async fn update_channel_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(channel_id): Path<String>,
    Json(req): Json<UpdateChannelRequest>,
) -> Result<Json<ChannelDto>, ApiError> {
    let (guild_opt, _, _) =
        require_channel_permission(&state.db, &channel_id, &auth.user_id, Permissions::MANAGE_CHANNELS)?;
    if guild_opt.is_none() {
        return Err(ApiError::bad_request("Không thể chỉnh sửa kênh DM qua API này."));
    }

    state
        .db
        .with_write(|conn| {
            if let Some(name) = &req.name {
                let clean = name.trim();
                if !clean.is_empty() && clean.len() <= 80 {
                    conn.execute(
                        "UPDATE channels SET name = ?1 WHERE id = ?2",
                        params![clean, channel_id],
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
            if let Some(topic) = &req.topic {
                conn.execute(
                    "UPDATE channels SET topic = ?1 WHERE id = ?2",
                    params![topic.trim(), channel_id],
                )
                .map_err(|e| e.to_string())?;
            }
            if let Some(cat_opt) = &req.category_id {
                conn.execute(
                    "UPDATE channels SET category_id = ?1 WHERE id = ?2",
                    params![cat_opt, channel_id],
                )
                .map_err(|e| e.to_string())?;
            }
            if let Some(pos) = req.position {
                conn.execute(
                    "UPDATE channels SET position = ?1 WHERE id = ?2",
                    params![pos, channel_id],
                )
                .map_err(|e| e.to_string())?;
            }
            if let Some(br) = req.bitrate_kbps {
                conn.execute(
                    "UPDATE channels SET bitrate_kbps = ?1 WHERE id = ?2",
                    params![br.clamp(16, 256) as i32, channel_id],
                )
                .map_err(|e| e.to_string())?;
            }
            if let Some(ul) = req.user_limit {
                conn.execute(
                    "UPDATE channels SET user_limit = ?1 WHERE id = ?2",
                    params![ul.min(99) as i32, channel_id],
                )
                .map_err(|e| e.to_string())?;
            }
            Ok(())
        })
        .map_err(ApiError::internal)?;

    let dto = load_channel_dto(&state, &channel_id)?;
    state.broadcast_channel(&channel_id, &ServerWsEvent::ChannelUpdated(dto.clone()));
    Ok(Json(dto))
}

pub async fn upsert_channel_overwrite_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(channel_id): Path<String>,
    Json(req): Json<UpsertOverwriteRequest>,
) -> Result<Json<ChannelDto>, ApiError> {
    let _ = require_channel_permission(
        &state.db,
        &channel_id,
        &auth.user_id,
        Permissions::MANAGE_ROLES,
    )?;

    let tk = match req.target_kind {
        OverwriteTargetKind::Role => "role",
        OverwriteTargetKind::Member => "member",
    };

    state
        .db
        .with_write(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO channel_overwrites (channel_id, target_kind, target_id, allow_bits, deny_bits)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    channel_id,
                    tk,
                    req.target_id,
                    req.allow_bits as i64,
                    req.deny_bits as i64
                ],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .map_err(ApiError::internal)?;

    let dto = load_channel_dto(&state, &channel_id)?;
    if let Some(gid) = &dto.guild_id {
        state.broadcast_guild(gid, &ServerWsEvent::ChannelUpdated(dto.clone()));
    }
    Ok(Json(dto))
}

pub async fn delete_channel_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(channel_id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let (guild_opt, _, _) =
        require_channel_permission(&state.db, &channel_id, &auth.user_id, Permissions::MANAGE_CHANNELS)?;
    let Some(guild_id) = guild_opt else {
        return Err(ApiError::bad_request("Không thể xóa kênh DM qua API này."));
    };

    state
        .db
        .with_write(|conn| {
            conn.execute("DELETE FROM channels WHERE id = ?1", [&channel_id])
                .map_err(|e| e.to_string())?;
            Ok(())
        })
        .map_err(ApiError::internal)?;

    state.broadcast_guild(
        &guild_id,
        &ServerWsEvent::ChannelDeleted {
            guild_id: Some(guild_id.clone()),
            channel_id,
        },
    );
    Ok(Json(serde_json::json!({ "deleted": true })))
}

// ============================================================================
// Roles & Member Management (RBAC + Voice Moderation)
// ============================================================================

pub async fn create_role_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path(guild_id): Path<String>,
    Json(req): Json<CreateRoleRequest>,
) -> Result<Json<RoleDto>, ApiError> {
    let caller_perms =
        require_guild_permission(&state.db, &guild_id, &auth.user_id, Permissions::MANAGE_ROLES)?;

    // Prevent privilege escalation: a non-admin cannot grant permissions they do not possess themselves!
    let requested = Permissions::from_bits_truncate(req.permissions_bits);
    if !caller_perms.contains(Permissions::ADMINISTRATOR) && !caller_perms.contains(requested) {
        return Err(ApiError::forbidden(
            "Không thể cấp quyền cao hơn quyền hạn hiện tại của bạn.",
        ));
    }

    let name = req.name.trim();
    if name.is_empty() || name.len() > 64 {
        return Err(ApiError::bad_request("Tên vai trò phải từ 1 đến 64 ký tự."));
    }
    let color = req.color.unwrap_or_else(|| "#38bdf8".into());
    let role_id = new_ulid();

    let pos = state
        .db
        .with_write(|conn| {
            let next_pos: i32 = conn
                .query_row(
                    "SELECT COALESCE(MAX(position), 0) + 1 FROM roles WHERE guild_id = ?1",
                    [&guild_id],
                    |r| r.get(0),
                )
                .unwrap_or(1);

            conn.execute(
                "INSERT INTO roles (id, guild_id, name, color, position, permissions_bits, is_everyone)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0)",
                params![role_id, guild_id, name, color, next_pos, requested.bits() as i64],
            )
            .map_err(|e| e.to_string())?;
            Ok(next_pos)
        })
        .map_err(ApiError::internal)?;

    let dto = RoleDto {
        id: role_id,
        guild_id: guild_id.clone(),
        name: name.to_string(),
        color,
        position: pos,
        permissions_bits: requested.bits(),
        is_everyone: false,
    };
    state.broadcast_guild(&guild_id, &ServerWsEvent::RoleUpserted(dto.clone()));
    Ok(Json(dto))
}

pub async fn update_role_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path((guild_id, role_id)): Path<(String, String)>,
    Json(req): Json<UpdateRoleRequest>,
) -> Result<Json<RoleDto>, ApiError> {
    let caller_perms =
        require_guild_permission(&state.db, &guild_id, &auth.user_id, Permissions::MANAGE_ROLES)?;

    if let Some(bits) = req.permissions_bits {
        let requested = Permissions::from_bits_truncate(bits);
        if !caller_perms.contains(Permissions::ADMINISTRATOR) && !caller_perms.contains(requested) {
            return Err(ApiError::forbidden(
                "Không thể cấp quyền cao hơn quyền hạn hiện tại của bạn.",
            ));
        }
    }

    let dto = state
        .db
        .with_write(|conn| {
            if let Some(name) = &req.name {
                conn.execute(
                    "UPDATE roles SET name = ?1 WHERE id = ?2 AND guild_id = ?3 AND is_everyone = 0",
                    params![name.trim(), role_id, guild_id],
                )
                .map_err(|e| e.to_string())?;
            }
            if let Some(color) = &req.color {
                conn.execute(
                    "UPDATE roles SET color = ?1 WHERE id = ?2 AND guild_id = ?3",
                    params![color.trim(), role_id, guild_id],
                )
                .map_err(|e| e.to_string())?;
            }
            if let Some(pos) = req.position {
                conn.execute(
                    "UPDATE roles SET position = ?1 WHERE id = ?2 AND guild_id = ?3 AND is_everyone = 0",
                    params![pos, role_id, guild_id],
                )
                .map_err(|e| e.to_string())?;
            }
            if let Some(bits) = req.permissions_bits {
                let clean = Permissions::from_bits_truncate(bits).bits() as i64;
                conn.execute(
                    "UPDATE roles SET permissions_bits = ?1 WHERE id = ?2 AND guild_id = ?3",
                    params![clean, role_id, guild_id],
                )
                .map_err(|e| e.to_string())?;
            }

            conn.query_row(
                "SELECT id, guild_id, name, color, position, permissions_bits, is_everyone
                 FROM roles WHERE id = ?1 AND guild_id = ?2",
                params![role_id, guild_id],
                |r| {
                    Ok(RoleDto {
                        id: r.get(0)?,
                        guild_id: r.get(1)?,
                        name: r.get(2)?,
                        color: r.get(3)?,
                        position: r.get(4)?,
                        permissions_bits: r.get::<_, i64>(5)? as u64,
                        is_everyone: r.get::<_, i32>(6)? != 0,
                    })
                },
            )
            .optional()
            .map_err(|e| e.to_string())
        })
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Vai trò không tồn tại."))?;

    state.broadcast_guild(&guild_id, &ServerWsEvent::RoleUpserted(dto.clone()));
    Ok(Json(dto))
}

pub async fn assign_member_roles_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path((guild_id, target_user_id)): Path<(String, String)>,
    Json(req): Json<AssignRolesPayload>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_guild_permission(&state.db, &guild_id, &auth.user_id, Permissions::MANAGE_ROLES)?;

    state
        .db
        .with_write(|conn| {
            let tx = conn.transaction().map_err(|e| e.to_string())?;
            tx.execute(
                "DELETE FROM member_roles WHERE guild_id = ?1 AND user_id = ?2",
                params![guild_id, target_user_id],
            )
            .map_err(|e| e.to_string())?;

            for rid in &req.role_ids {
                tx.execute(
                    "INSERT OR IGNORE INTO member_roles (guild_id, user_id, role_id)
                     SELECT ?1, ?2, id FROM roles WHERE id = ?3 AND guild_id = ?1 AND is_everyone = 0",
                    params![guild_id, target_user_id, rid],
                )
                .map_err(|e| e.to_string())?;
            }
            tx.commit().map_err(|e| e.to_string())?;
            Ok(())
        })
        .map_err(ApiError::internal)?;

    if let Ok(user) = load_user_profile(&state, &target_user_id, false) {
        state.broadcast_guild(
            &guild_id,
            &ServerWsEvent::MemberUpserted(GuildMemberDto {
                guild_id: guild_id.clone(),
                user,
                nickname: None,
                role_ids: req.role_ids,
                joined_at: now_iso(),
            }),
        );
    }

    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn kick_member_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path((guild_id, target_user_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_guild_permission(&state.db, &guild_id, &auth.user_id, Permissions::KICK_MEMBERS)?;
    let guild = load_guild_dto(&state, &guild_id)?;
    if target_user_id == guild.owner_id {
        return Err(ApiError::forbidden("Không thể trục xuất chủ sở hữu máy chủ."));
    }

    state
        .db
        .with_write(|conn| {
            conn.execute(
                "DELETE FROM guild_members WHERE guild_id = ?1 AND user_id = ?2",
                params![guild_id, target_user_id],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .map_err(ApiError::internal)?;

    state.voice_sfu.remove_participant(&target_user_id);
    state.broadcast_guild(
        &guild_id,
        &ServerWsEvent::MemberRemoved {
            guild_id: guild_id.clone(),
            user_id: target_user_id,
        },
    );
    Ok(Json(serde_json::json!({ "kicked": true })))
}

pub async fn moderate_voice_member_handler(
    State(state): State<Arc<AppState>>,
    auth: AuthUser,
    Path((guild_id, target_user_id)): Path<(String, String)>,
    Json(req): Json<VoiceModerationPayload>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if req.server_mute.is_some() {
        require_guild_permission(&state.db, &guild_id, &auth.user_id, Permissions::MUTE_MEMBERS)?;
    }
    if req.move_to_channel_id.is_some() {
        require_guild_permission(&state.db, &guild_id, &auth.user_id, Permissions::MOVE_MEMBERS)?;
    }

    // Apply server-mute directly in the Native Voice SFU so muted user's packets are dropped server-side!
    state
        .voice_sfu
        .update_participant_flags(&target_user_id, None, req.server_mute, None);

    let mut updated_state = None;
    {
        let mut rooms = state.voice_rooms.write();
        for (cid, participants) in rooms.iter_mut() {
            if let Some(p) = participants.get_mut(&target_user_id) {
                if let Some(sm) = req.server_mute {
                    p.server_mute = sm;
                }
                updated_state = Some((cid.clone(), p.clone()));
                break;
            }
        }
    }

    if let Some((cid, vp)) = updated_state {
        state.broadcast_channel(&cid, &ServerWsEvent::VoiceStateChanged(vp.clone()));
        state.send_to_user(
            &target_user_id,
            &ServerWsEvent::ForceVoiceModeration {
                channel_id: cid,
                server_mute: vp.server_mute,
                moved_to_channel_id: req.move_to_channel_id,
            },
        );
    }

    Ok(Json(serde_json::json!({ "ok": true })))
}
