pub mod config;
pub mod db;
pub mod rbac;
pub mod routes_auth;
pub mod routes_guilds;
pub mod routes_messages;
pub mod routes_social;
pub mod routes_system;
pub mod security;
pub mod state;
pub mod ws_gateway;

use crate::state::AppState;
use axum::{
    extract::DefaultBodyLimit,
    routing::{delete, get, patch, post, put},
    Router,
};
use std::sync::Arc;
use tower_http::cors::{Any, CorsLayer};

pub fn build_app_router(state: Arc<AppState>) -> Router {
    let max_body = state.config.max_attachment_bytes + 512 * 1024;
    let cors = CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        // Health, Diagnostics, WebRTC ICE Config & Auto-Update Release Feed
        .route("/healthz", get(routes_system::healthz_handler))
        .route("/api/v1/diagnostics", get(routes_system::diagnostics_handler))
        .route("/api/v1/rtc/config", get(routes_system::rtc_config_handler))
        .route(
            "/api/v1/updates/latest.json",
            get(routes_system::latest_update_manifest_handler),
        )
        .route(
            "/api/v1/updates/publish",
            post(routes_system::publish_update_handler),
        )
        // Real-Time WebSocket Gateway
        .route("/ws", get(ws_gateway::ws_upgrade_handler))
        // Authentication & Users
        .route("/api/v1/auth/register", post(routes_auth::register_handler))
        .route("/api/v1/auth/login", post(routes_auth::login_handler))
        .route("/api/v1/auth/refresh", post(routes_auth::refresh_handler))
        .route("/api/v1/auth/logout", post(routes_auth::logout_handler))
        .route(
            "/api/v1/auth/recover",
            post(routes_auth::recover_password_handler),
        )
        .route(
            "/api/v1/users/me",
            get(routes_auth::get_me_handler).patch(routes_auth::update_me_handler),
        )
        .route("/api/v1/users/search", get(routes_auth::search_users_handler))
        // Friends, Blocks & Direct / Group Messaging
        .route(
            "/api/v1/relationships",
            get(routes_social::list_relationships_handler)
                .post(routes_social::send_friend_request_handler),
        )
        .route(
            "/api/v1/relationships/:target_id/accept",
            post(routes_social::accept_friend_handler),
        )
        .route(
            "/api/v1/relationships/:target_id/block",
            post(routes_social::block_user_handler),
        )
        .route(
            "/api/v1/relationships/:target_id",
            delete(routes_social::remove_relationship_handler),
        )
        .route(
            "/api/v1/dms",
            get(routes_social::list_dms_handler).post(routes_social::create_dm_handler),
        )
        // Guilds, Categories, Channels, Overwrites, Roles, Invites & Moderation
        .route(
            "/api/v1/guilds",
            get(routes_guilds::list_my_guilds_handler).post(routes_guilds::create_guild_handler),
        )
        .route(
            "/api/v1/guilds/:guild_id",
            get(routes_guilds::get_guild_details_handler)
                .patch(routes_guilds::update_guild_handler)
                .delete(routes_guilds::delete_guild_handler),
        )
        .route(
            "/api/v1/guilds/:guild_id/transfer-ownership",
            post(routes_guilds::transfer_ownership_handler),
        )
        .route(
            "/api/v1/guilds/:guild_id/leave",
            post(routes_guilds::leave_guild_handler),
        )
        .route(
            "/api/v1/guilds/:guild_id/invites",
            post(routes_guilds::create_invite_handler),
        )
        .route(
            "/api/v1/invites/:code/join",
            post(routes_guilds::join_invite_handler),
        )
        .route(
            "/api/v1/guilds/:guild_id/categories",
            post(routes_guilds::create_category_handler),
        )
        .route(
            "/api/v1/guilds/:guild_id/channels",
            post(routes_guilds::create_channel_handler),
        )
        .route(
            "/api/v1/channels/:channel_id",
            patch(routes_guilds::update_channel_handler)
                .delete(routes_guilds::delete_channel_handler),
        )
        .route(
            "/api/v1/channels/:channel_id/overwrites",
            put(routes_guilds::upsert_channel_overwrite_handler),
        )
        .route(
            "/api/v1/guilds/:guild_id/roles",
            post(routes_guilds::create_role_handler),
        )
        .route(
            "/api/v1/guilds/:guild_id/roles/:role_id",
            patch(routes_guilds::update_role_handler),
        )
        .route(
            "/api/v1/guilds/:guild_id/members/:target_user_id/roles",
            put(routes_guilds::assign_member_roles_handler),
        )
        .route(
            "/api/v1/guilds/:guild_id/members/:target_user_id",
            delete(routes_guilds::kick_member_handler),
        )
        .route(
            "/api/v1/guilds/:guild_id/members/:target_user_id/voice-moderation",
            post(routes_guilds::moderate_voice_member_handler),
        )
        // Messages, Cursor Pagination, FTS5 Search, Unread States & Safe Attachments
        .route(
            "/api/v1/channels/:channel_id/messages",
            get(routes_messages::list_messages_handler)
                .post(routes_messages::send_message_handler),
        )
        .route(
            "/api/v1/channels/:channel_id/messages/:message_id",
            patch(routes_messages::edit_message_handler)
                .delete(routes_messages::delete_message_handler),
        )
        .route(
            "/api/v1/channels/:channel_id/attachments",
            post(routes_messages::upload_attachment_handler),
        )
        .route(
            "/api/v1/attachments/:attachment_id/:filename",
            get(routes_messages::download_attachment_handler),
        )
        .route(
            "/api/v1/messages/search",
            get(routes_messages::search_messages_handler),
        )
        .route(
            "/api/v1/read-states",
            get(routes_messages::list_read_states_handler),
        )
        .layer(DefaultBodyLimit::max(max_body))
        .layer(cors)
        .with_state(state)
}
