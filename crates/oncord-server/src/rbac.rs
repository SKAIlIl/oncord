use crate::db::Database;
use crate::security::ApiError;
use oncord_protocol::{
    compute_effective_permissions, OverwriteTargetKind, PermissionOverwrite, Permissions,
};
use rusqlite::OptionalExtension;

/// Computes a user's guild-wide permissions (ignoring channel overwrites).
pub fn guild_permissions_for_user(
    db: &Database,
    guild_id: &str,
    user_id: &str,
) -> Result<Permissions, ApiError> {
    db.with_read(|conn| {
        let owner_id: Option<String> = conn
            .query_row(
                "SELECT owner_id FROM guilds WHERE id = ?1",
                [guild_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;

        let Some(owner_id) = owner_id else {
            return Err("NOT_FOUND_GUILD".into());
        };

        let is_member: bool = conn
            .query_row(
                "SELECT 1 FROM guild_members WHERE guild_id = ?1 AND user_id = ?2",
                [guild_id, user_id],
                |_| Ok(true),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .unwrap_or(false);

        if !is_member {
            return Err("NOT_MEMBER".into());
        }

        if owner_id == user_id {
            return Ok(Permissions::all());
        }

        let everyone_bits: i64 = conn
            .query_row(
                "SELECT permissions_bits FROM roles WHERE guild_id = ?1 AND is_everyone = 1",
                [guild_id],
                |r| r.get(0),
            )
            .unwrap_or(Permissions::default_everyone().bits() as i64);

        let mut perms = Permissions::from_bits_truncate(everyone_bits as u64);

        let mut stmt = conn
            .prepare_cached(
                "SELECT r.permissions_bits
                 FROM member_roles mr
                 JOIN roles r ON r.id = mr.role_id
                 WHERE mr.guild_id = ?1 AND mr.user_id = ?2",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([guild_id, user_id], |r| r.get::<_, i64>(0))
            .map_err(|e| e.to_string())?;
        for bits in rows.flatten() {
            perms |= Permissions::from_bits_truncate(bits as u64);
        }

        if perms.contains(Permissions::ADMINISTRATOR) {
            return Ok(Permissions::all());
        }
        Ok(perms)
    })
    .map_err(|e| match e.as_str() {
        "NOT_FOUND_GUILD" => ApiError::not_found("Máy chủ không tồn tại."),
        "NOT_MEMBER" => ApiError::forbidden("Bạn không phải thành viên của máy chủ này."),
        _ => ApiError::internal(e),
    })
}

pub fn require_guild_permission(
    db: &Database,
    guild_id: &str,
    user_id: &str,
    required: Permissions,
) -> Result<Permissions, ApiError> {
    let perms = guild_permissions_for_user(db, guild_id, user_id)?;
    if !perms.has(required) {
        return Err(ApiError::forbidden(
            "Bạn không có quyền thực hiện thao tác này trên máy chủ.",
        ));
    }
    Ok(perms)
}

/// Computes effective permissions in a specific channel (works seamlessly for both Guild Channels and DM/Group DM Channels!).
pub fn channel_permissions_for_user(
    db: &Database,
    channel_id: &str,
    user_id: &str,
) -> Result<(Option<String>, String, Permissions), ApiError> {
    db.with_read(|conn| {
        let ch_row: Option<(Option<String>, String)> = conn
            .query_row(
                "SELECT guild_id, kind FROM channels WHERE id = ?1",
                [channel_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;

        let Some((guild_id_opt, kind)) = ch_row else {
            return Err("NOT_FOUND_CHANNEL".into());
        };

        // DM / Group DM channel: verify participant membership & non-blocked status
        if guild_id_opt.is_none() {
            let is_participant: bool = conn
                .query_row(
                    "SELECT 1 FROM dm_participants WHERE channel_id = ?1 AND user_id = ?2",
                    [channel_id, user_id],
                    |_| Ok(true),
                )
                .optional()
                .map_err(|e| e.to_string())?
                .unwrap_or(false);
            if !is_participant {
                return Err("FORBIDDEN_DM".into());
            }

            // If 1-1 DM and either participant blocked the other, deny SEND_MESSAGES
            let blocked: bool = conn
                .query_row(
                    "SELECT 1 FROM dm_participants dp
                     JOIN relationships rel ON (
                         (rel.user_id = ?2 AND rel.target_id = dp.user_id AND rel.kind = 'blocked')
                         OR (rel.user_id = dp.user_id AND rel.target_id = ?2 AND rel.kind = 'blocked')
                     )
                     WHERE dp.channel_id = ?1 AND dp.user_id != ?2
                     LIMIT 1",
                    [channel_id, user_id],
                    |_| Ok(true),
                )
                .optional()
                .map_err(|e| e.to_string())?
                .unwrap_or(false);

            let mut dm_perms = Permissions::VIEW_CHANNEL
                | Permissions::CONNECT_VOICE
                | Permissions::SPEAK
                | Permissions::STREAM_VIDEO
                | Permissions::SHARE_SCREEN;
            if !blocked {
                dm_perms |= Permissions::SEND_MESSAGES | Permissions::ATTACH_FILES;
            }
            return Ok((None, kind, dm_perms));
        }

        let guild_id = guild_id_opt.unwrap();
        let owner_id: String = conn
            .query_row(
                "SELECT owner_id FROM guilds WHERE id = ?1",
                [&guild_id],
                |r| r.get(0),
            )
            .map_err(|_| "NOT_FOUND_CHANNEL".to_string())?;

        let is_member: bool = conn
            .query_row(
                "SELECT 1 FROM guild_members WHERE guild_id = ?1 AND user_id = ?2",
                [&guild_id, user_id],
                |_| Ok(true),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .unwrap_or(false);
        if !is_member {
            return Err("FORBIDDEN_CHANNEL".into());
        }

        let (everyone_id, everyone_bits): (String, i64) = conn
            .query_row(
                "SELECT id, permissions_bits FROM roles WHERE guild_id = ?1 AND is_everyone = 1",
                [&guild_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(|e| e.to_string())?;

        let mut stmt_roles = conn
            .prepare_cached(
                "SELECT r.id, r.permissions_bits
                 FROM member_roles mr
                 JOIN roles r ON r.id = mr.role_id
                 WHERE mr.guild_id = ?1 AND mr.user_id = ?2",
            )
            .map_err(|e| e.to_string())?;
        let member_roles: Vec<(String, Permissions)> = stmt_roles
            .query_map([&guild_id, user_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    Permissions::from_bits_truncate(r.get::<_, i64>(1)? as u64),
                ))
            })
            .map_err(|e| e.to_string())?
            .flatten()
            .collect();

        let mut stmt_ow = conn
            .prepare_cached(
                "SELECT target_kind, target_id, allow_bits, deny_bits
                 FROM channel_overwrites WHERE channel_id = ?1",
            )
            .map_err(|e| e.to_string())?;
        let overwrites: Vec<PermissionOverwrite> = stmt_ow
            .query_map([channel_id], |r| {
                let kind_str: String = r.get(0)?;
                Ok(PermissionOverwrite {
                    channel_id: channel_id.to_string(),
                    target_kind: if kind_str == "member" {
                        OverwriteTargetKind::Member
                    } else {
                        OverwriteTargetKind::Role
                    },
                    target_id: r.get(1)?,
                    allow_bits: r.get::<_, i64>(2)? as u64,
                    deny_bits: r.get::<_, i64>(3)? as u64,
                })
            })
            .map_err(|e| e.to_string())?
            .flatten()
            .collect();

        let effective = compute_effective_permissions(
            owner_id == user_id,
            &everyone_id,
            Permissions::from_bits_truncate(everyone_bits as u64),
            user_id,
            &member_roles,
            &overwrites,
        );

        Ok((Some(guild_id), kind, effective))
    })
    .map_err(|e| match e.as_str() {
        "NOT_FOUND_CHANNEL" => ApiError::not_found("Kênh không tồn tại."),
        "FORBIDDEN_DM" | "FORBIDDEN_CHANNEL" => {
            ApiError::forbidden("Bạn không có quyền truy cập kênh này.")
        }
        _ => ApiError::internal(e),
    })
}

pub fn require_channel_permission(
    db: &Database,
    channel_id: &str,
    user_id: &str,
    required: Permissions,
) -> Result<(Option<String>, String, Permissions), ApiError> {
    let (guild_id, kind, perms) = channel_permissions_for_user(db, channel_id, user_id)?;
    if !perms.has(Permissions::VIEW_CHANNEL | required) {
        return Err(ApiError::forbidden(
            "Máy chủ từ chối thao tác do tài khoản thiếu quyền trên kênh này.",
        ));
    }
    Ok((guild_id, kind, perms))
}

/// Lists all user IDs permitted to receive real-time events for `channel_id`.
pub fn list_channel_permitted_viewers(
    db: &Database,
    channel_id: &str,
) -> Result<Vec<String>, String> {
    let guild_opt: Option<Option<String>> = db.with_read(|conn| {
        conn.query_row(
            "SELECT guild_id FROM channels WHERE id = ?1",
            [channel_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())
    })?;

    let Some(guild_id_opt) = guild_opt else {
        return Ok(Vec::new());
    };

    if let Some(guild_id) = guild_id_opt {
        let member_ids: Vec<String> = db.with_read(|conn| {
            let mut stmt = conn
                .prepare_cached("SELECT user_id FROM guild_members WHERE guild_id = ?1")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([&guild_id], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?;
            Ok(rows.flatten().collect())
        })?;

        Ok(member_ids
            .into_iter()
            .filter(|uid| {
                channel_permissions_for_user(db, channel_id, uid)
                    .map(|(_, _, p)| p.has(Permissions::VIEW_CHANNEL))
                    .unwrap_or(false)
            })
            .collect())
    } else {
        db.with_read(|conn| {
            let mut stmt = conn
                .prepare_cached("SELECT user_id FROM dm_participants WHERE channel_id = ?1")
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map([channel_id], |r| r.get::<_, String>(0))
                .map_err(|e| e.to_string())?;
            Ok(rows.flatten().collect())
        })
    }
}
