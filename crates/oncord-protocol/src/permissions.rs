use bitflags::bitflags;
use serde::{Deserialize, Serialize};

bitflags! {
    /// 64-bit server-enforced permission bitmask for Oncord guilds and channels.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[serde(transparent)]
    pub struct Permissions: u64 {
        const VIEW_CHANNEL     = 1 << 0;
        const SEND_MESSAGES    = 1 << 1;
        const ATTACH_FILES     = 1 << 2;
        const MANAGE_MESSAGES  = 1 << 3;
        const CREATE_INVITE    = 1 << 4;
        const MANAGE_CHANNELS  = 1 << 5;
        const MANAGE_ROLES     = 1 << 6;
        const CONNECT_VOICE    = 1 << 7;
        const SPEAK            = 1 << 8;
        const STREAM_VIDEO     = 1 << 9;
        const SHARE_SCREEN     = 1 << 10;
        const MUTE_MEMBERS     = 1 << 11;
        const MOVE_MEMBERS     = 1 << 12;
        const KICK_MEMBERS     = 1 << 13;
        const MANAGE_GUILD     = 1 << 14;
        const ADMINISTRATOR    = 1 << 62;
    }
}

impl Permissions {
    /// Default permissions granted to the `@everyone` role in a newly created guild.
    pub fn default_everyone() -> Self {
        Self::VIEW_CHANNEL
            | Self::SEND_MESSAGES
            | Self::ATTACH_FILES
            | Self::CREATE_INVITE
            | Self::CONNECT_VOICE
            | Self::SPEAK
            | Self::STREAM_VIDEO
            | Self::SHARE_SCREEN
    }

    /// Moderator preset permissions.
    pub fn preset_moderator() -> Self {
        Self::default_everyone()
            | Self::MANAGE_MESSAGES
            | Self::MUTE_MEMBERS
            | Self::MOVE_MEMBERS
            | Self::KICK_MEMBERS
    }

    /// Check if this permission set satisfies `required` (ADMINISTRATOR implies all permissions).
    pub fn has(self, required: Permissions) -> bool {
        if self.contains(Self::ADMINISTRATOR) {
            return true;
        }
        self.contains(required)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverwriteTargetKind {
    Role,
    Member,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionOverwrite {
    pub channel_id: String,
    pub target_kind: OverwriteTargetKind,
    pub target_id: String,
    pub allow_bits: u64,
    pub deny_bits: u64,
}

/// Deterministically computes effective permissions for a member in a specific channel.
///
/// Order of precedence (matching battle-tested community RBAC semantics):
/// 1. Guild owner or `ADMINISTRATOR` role -> `Permissions::all()`.
/// 2. Base permissions = `@everyone` role OR-ed with all assigned member roles.
/// 3. Channel `@everyone` overwrite: `(base & !deny) | allow`.
/// 4. Channel assigned-role overwrites (aggregated allow & deny across member's roles): `(perms & !role_deny) | role_allow`.
/// 5. Channel member-specific overwrite: `(perms & !member_deny) | member_allow`.
pub fn compute_effective_permissions(
    is_guild_owner: bool,
    everyone_role_id: &str,
    everyone_permissions: Permissions,
    member_id: &str,
    member_roles: &[(String, Permissions)],
    channel_overwrites: &[PermissionOverwrite],
) -> Permissions {
    if is_guild_owner {
        return Permissions::all();
    }

    let mut base = everyone_permissions;
    for (_, role_perm) in member_roles {
        base |= *role_perm;
    }

    if base.contains(Permissions::ADMINISTRATOR) {
        return Permissions::all();
    }

    let mut perms = base.bits();

    // 1. @everyone channel overwrite
    for ow in channel_overwrites {
        if ow.target_kind == OverwriteTargetKind::Role && ow.target_id == everyone_role_id {
            perms &= !ow.deny_bits;
            perms |= ow.allow_bits;
        }
    }

    // 2. Aggregated member roles channel overwrites
    let mut role_allow: u64 = 0;
    let mut role_deny: u64 = 0;
    for ow in channel_overwrites {
        if ow.target_kind == OverwriteTargetKind::Role
            && ow.target_id != everyone_role_id
            && member_roles.iter().any(|(rid, _)| rid == &ow.target_id)
        {
            role_allow |= ow.allow_bits;
            role_deny |= ow.deny_bits;
        }
    }
    perms &= !role_deny;
    perms |= role_allow;

    // 3. Member-specific channel overwrite
    for ow in channel_overwrites {
        if ow.target_kind == OverwriteTargetKind::Member && ow.target_id == member_id {
            perms &= !ow.deny_bits;
            perms |= ow.allow_bits;
        }
    }

    Permissions::from_bits_truncate(perms)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_and_admin_bypass_channel_denies() {
        let denies = vec![PermissionOverwrite {
            channel_id: "ch1".into(),
            target_kind: OverwriteTargetKind::Role,
            target_id: "everyone".into(),
            allow_bits: 0,
            deny_bits: Permissions::VIEW_CHANNEL.bits(),
        }];

        let owner_perms = compute_effective_permissions(
            true,
            "everyone",
            Permissions::empty(),
            "u1",
            &[],
            &denies,
        );
        assert!(owner_perms.has(Permissions::VIEW_CHANNEL));
        assert!(owner_perms.has(Permissions::MANAGE_GUILD));

        let admin_perms = compute_effective_permissions(
            false,
            "everyone",
            Permissions::VIEW_CHANNEL,
            "u2",
            &[("r_admin".into(), Permissions::ADMINISTRATOR)],
            &denies,
        );
        assert!(admin_perms.has(Permissions::VIEW_CHANNEL));
        assert!(admin_perms.has(Permissions::MANAGE_ROLES));
    }

    #[test]
    fn private_channel_role_and_member_overwrite_precedence() {
        let overwrites = vec![
            // Deny @everyone from viewing
            PermissionOverwrite {
                channel_id: "secret".into(),
                target_kind: OverwriteTargetKind::Role,
                target_id: "r_everyone".into(),
                allow_bits: 0,
                deny_bits: Permissions::VIEW_CHANNEL.bits(),
            },
            // Allow VIP role to view, but deny sending messages
            PermissionOverwrite {
                channel_id: "secret".into(),
                target_kind: OverwriteTargetKind::Role,
                target_id: "r_vip".into(),
                allow_bits: Permissions::VIEW_CHANNEL.bits(),
                deny_bits: Permissions::SEND_MESSAGES.bits(),
            },
            // Specific member override allows sending messages
            PermissionOverwrite {
                channel_id: "secret".into(),
                target_kind: OverwriteTargetKind::Member,
                target_id: "u_special".into(),
                allow_bits: Permissions::SEND_MESSAGES.bits(),
                deny_bits: 0,
            },
        ];

        // Normal user cannot view
        let normal = compute_effective_permissions(
            false,
            "r_everyone",
            Permissions::default_everyone(),
            "u_normal",
            &[],
            &overwrites,
        );
        assert!(!normal.has(Permissions::VIEW_CHANNEL));

        // VIP user can view, cannot send
        let vip = compute_effective_permissions(
            false,
            "r_everyone",
            Permissions::default_everyone(),
            "u_vip",
            &[("r_vip".into(), Permissions::empty())],
            &overwrites,
        );
        assert!(vip.has(Permissions::VIEW_CHANNEL));
        assert!(!vip.has(Permissions::SEND_MESSAGES));

        // Special VIP user can both view and send
        let special = compute_effective_permissions(
            false,
            "r_everyone",
            Permissions::default_everyone(),
            "u_special",
            &[("r_vip".into(), Permissions::empty())],
            &overwrites,
        );
        assert!(special.has(Permissions::VIEW_CHANNEL));
        assert!(special.has(Permissions::SEND_MESSAGES));
    }
}
