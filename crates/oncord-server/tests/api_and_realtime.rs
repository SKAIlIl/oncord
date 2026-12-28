use futures_util::{SinkExt, StreamExt};
use oncord_protocol::{
    AuthResponse, ChannelKind, ClientWsEvent, CreateChannelRequest, CreateGuildRequest,
    CreateInviteRequest, CursorPage, FriendRequestPayload, GuildDetailsDto, InviteDto,
    LoginRequest, MessageDto, PasswordRecoveryRequest, PublishUpdateRequest, RegisterRequest,
    RelationshipDto, RelationshipKind, SendMessageRequest, ServerWsEvent, UpdateManifest,
};
use oncord_server::{build_app_router, config::ServerConfig, state::AppState};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_tungstenite::{connect_async, tungstenite::Message as WsMsg};

#[tokio::test]
async fn full_auth_rbac_messaging_fts_friends_voice_sfu_and_autoupdate_flow() {
    let temp_dir = std::env::temp_dir().join(format!("oncord_it_{}", ulid::Ulid::new()));
    let cfg = ServerConfig::for_testing(&temp_dir);
    let release_token = cfg.admin_release_token.clone();

    let state = AppState::new(cfg).await.expect("init AppState");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");

    tokio::spawn(async move {
        axum::serve(listener, build_app_router(state)).await.unwrap();
    });

    let client = reqwest::Client::new();

    // 1. Health check
    let health: serde_json::Value = client
        .get(format!("{base_url}/healthz"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["status"], "healthy");

    // 2. Register Alice & Bob
    let alice: AuthResponse = client
        .post(format!("{base_url}/api/v1/auth/register"))
        .json(&RegisterRequest {
            username: "alice_vn".into(),
            email: "alice@oncord.local".into(),
            password: "StrongPassword123!".into(),
            display_name: Some("Alice Nguyễn".into()),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(alice.recovery_code.is_some());

    let bob: AuthResponse = client
        .post(format!("{base_url}/api/v1/auth/register"))
        .json(&RegisterRequest {
            username: "bob_tran".into(),
            email: "bob@oncord.local".into(),
            password: "BobSecurePassword99!".into(),
            display_name: Some("Bob Trần".into()),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    // 3. Test Account Recovery & Session Revocation
    let rec_res = client
        .post(format!("{base_url}/api/v1/auth/recover"))
        .json(&PasswordRecoveryRequest {
            email: "bob@oncord.local".into(),
            recovery_code: bob.recovery_code.clone().unwrap(),
            new_password: "NewBobPassword2026!".into(),
        })
        .send()
        .await
        .unwrap();
    assert!(rec_res.status().is_success());

    // Old Bob token must now be rejected (401 Unauthorized)
    let old_me = client
        .get(format!("{base_url}/api/v1/users/me"))
        .bearer_auth(&bob.access_token)
        .send()
        .await
        .unwrap();
    assert_eq!(old_me.status(), 401);

    // Bob logs back in with new password
    let bob: AuthResponse = client
        .post(format!("{base_url}/api/v1/auth/login"))
        .json(&LoginRequest {
            login: "bob_tran".into(),
            password: "NewBobPassword2026!".into(),
            device_name: Some("Windows 11 PC".into()),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    // 4. Alice creates a Guild + a Private Staff Channel + an Invite
    let guild_details: GuildDetailsDto = client
        .post(format!("{base_url}/api/v1/guilds"))
        .bearer_auth(&alice.access_token)
        .json(&CreateGuildRequest {
            name: "Cộng Đồng Lập Trình Oncord".into(),
            description: Some("Máy chủ siêu nhẹ tối ưu RAM".into()),
            icon_url: None,
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let guild_id = guild_details.guild.id.clone();
    let general_ch_id = guild_details
        .channels
        .iter()
        .find(|c| c.kind == ChannelKind::Text)
        .unwrap()
        .id
        .clone();
    let voice_ch_id = guild_details
        .channels
        .iter()
        .find(|c| c.kind == ChannelKind::Voice)
        .unwrap()
        .id
        .clone();

    let private_ch: oncord_protocol::ChannelDto = client
        .post(format!("{base_url}/api/v1/guilds/{guild_id}/channels"))
        .bearer_auth(&alice.access_token)
        .json(&CreateChannelRequest {
            category_id: None,
            kind: ChannelKind::Text,
            name: "noi-bo-admin".into(),
            topic: None,
            position: Some(5),
            is_private: Some(true),
            allowed_role_ids: None,
            bitrate_kbps: None,
            user_limit: None,
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let invite: InviteDto = client
        .post(format!("{base_url}/api/v1/guilds/{guild_id}/invites"))
        .bearer_auth(&alice.access_token)
        .json(&CreateInviteRequest {
            max_uses: Some(10),
            expires_in_hours: Some(24),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    // 5. Bob joins via invite -> sees public channels, CANNOT see or post in private_ch!
    let bob_view: GuildDetailsDto = client
        .post(format!("{base_url}/api/v1/invites/{}/join", invite.code))
        .bearer_auth(&bob.access_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!bob_view.channels.iter().any(|c| c.id == private_ch.id));

    let forbidden_post = client
        .post(format!(
            "{base_url}/api/v1/channels/{}/messages",
            private_ch.id
        ))
        .bearer_auth(&bob.access_token)
        .json(&SendMessageRequest {
            content: "Cố tình vượt quyền RBAC".into(),
            reply_to_id: None,
            client_nonce: None,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden_post.status(), 403);

    // Bob also CANNOT create channels without MANAGE_CHANNELS permission
    let forbidden_create_ch = client
        .post(format!("{base_url}/api/v1/guilds/{guild_id}/channels"))
        .bearer_auth(&bob.access_token)
        .json(&CreateChannelRequest {
            category_id: None,
            kind: ChannelKind::Text,
            name: "hack-channel".into(),
            topic: None,
            position: None,
            is_private: None,
            allowed_role_ids: None,
            bitrate_kbps: None,
            user_limit: None,
        })
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden_create_ch.status(), 403);

    // 6. Connect Real-Time WebSockets for Alice & Bob
    let (mut ws_alice, _) = connect_async(format!("ws://{addr}/ws?token={}", alice.access_token))
        .await
        .expect("alice ws");
    let (mut ws_bob, _) = connect_async(format!("ws://{addr}/ws?token={}", bob.access_token))
        .await
        .expect("bob ws");

    // 7. Alice sends a message mentioning @bob_tran -> Bob receives live WS event + FTS5 search finds it!
    let sent_msg: MessageDto = client
        .post(format!(
            "{base_url}/api/v1/channels/{general_ch_id}/messages"
        ))
        .bearer_auth(&alice.access_token)
        .json(&SendMessageRequest {
            content: "Xin chào @bob_tran chào mừng tới kiến trúc siêu nhẹ Oncord!".into(),
            reply_to_id: None,
            client_nonce: Some("nonce-1".into()),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(sent_msg.mentions.len(), 1);

    // Cursor pagination check
    let page: CursorPage<MessageDto> = client
        .get(format!(
            "{base_url}/api/v1/channels/{general_ch_id}/messages?limit=10"
        ))
        .bearer_auth(&bob.access_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(page.items.len(), 1);

    // FTS5 Full-Text Search check (and ensure private channel messages never leak in Bob's search!)
    let _ = client
        .post(format!(
            "{base_url}/api/v1/channels/{}/messages",
            private_ch.id
        ))
        .bearer_auth(&alice.access_token)
        .json(&SendMessageRequest {
            content: "Mật khẩu kho bạc tuyệt mật Oncord".into(),
            reply_to_id: None,
            client_nonce: None,
        })
        .send()
        .await
        .unwrap();

    let bob_search: Vec<MessageDto> = client
        .get(format!("{base_url}/api/v1/messages/search?q=Oncord"))
        .bearer_auth(&bob.access_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(bob_search.len(), 1); // Only sees public channel hit, NOT private_ch!

    // 8. Friends flow
    let rel: RelationshipDto = client
        .post(format!("{base_url}/api/v1/relationships"))
        .bearer_auth(&alice.access_token)
        .json(&FriendRequestPayload {
            target_username: "bob_tran".into(),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rel.kind, RelationshipKind::PendingOutgoing);

    let accepted: RelationshipDto = client
        .post(format!(
            "{base_url}/api/v1/relationships/{}/accept",
            alice.user.id
        ))
        .bearer_auth(&bob.access_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(accepted.kind, RelationshipKind::Friend);

    // 9. Voice Room Join over WebSocket -> Receives AEAD 256-bit VoiceSessionReady ticket!
    let join_json = serde_json::to_string(&ClientWsEvent::VoiceJoin {
        channel_id: voice_ch_id.clone(),
        self_mute: false,
        self_deaf: false,
    })
    .unwrap();
    ws_alice.send(WsMsg::Text(join_json)).await.unwrap();

    let mut got_voice_ticket = false;
    for _ in 0..8 {
        if let Ok(Some(Ok(WsMsg::Text(txt)))) =
            tokio::time::timeout(Duration::from_secs(2), ws_alice.next()).await
        {
            if let Ok(ServerWsEvent::VoiceSessionReady {
                channel_id,
                sfu_udp_port,
                session_key_hex,
                ..
            }) = serde_json::from_str::<ServerWsEvent>(&txt)
            {
                assert_eq!(channel_id, voice_ch_id);
                assert!(sfu_udp_port > 0);
                assert_eq!(session_key_hex.len(), 64);
                got_voice_ticket = true;
                break;
            }
        }
    }
    assert!(got_voice_ticket);

    // 10. Auto-Update Release Publish -> Manifest served + Live `SystemUpdateAvailable` pushed to Bob!
    let published: UpdateManifest = client
        .post(format!("{base_url}/api/v1/updates/publish"))
        .header("x-oncord-release-token", &release_token)
        .json(&PublishUpdateRequest {
            version: "0.2.0".into(),
            notes: "Tối ưu âm thanh Opus & chế độ tiết kiệm RAM".into(),
            mandatory: false,
            platform: "windows-x86_64".into(),
            download_url: "https://releases.oncord.local/Oncord_0.2.0_x64-setup.exe".into(),
            signature: "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZQ==".into(),
            sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".into(),
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(published.version, "0.2.0");

    let mut bob_got_update_push = false;
    for _ in 0..10 {
        if let Ok(Some(Ok(WsMsg::Text(txt)))) =
            tokio::time::timeout(Duration::from_secs(2), ws_bob.next()).await
        {
            if let Ok(ServerWsEvent::SystemUpdateAvailable { version, .. }) =
                serde_json::from_str::<ServerWsEvent>(&txt)
            {
                assert_eq!(version, "0.2.0");
                bob_got_update_push = true;
                break;
            }
        }
    }
    assert!(bob_got_update_push);

    let _ = std::fs::remove_dir_all(&temp_dir);
}
