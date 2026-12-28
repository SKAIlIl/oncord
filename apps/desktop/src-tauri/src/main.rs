#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod vault;
mod win_platform;

use crate::vault::ClientLocalVault;
use crate::win_platform::{
    is_windows_autostart_enabled, measure_process_tree_resources, set_windows_autostart_enabled,
    SystemResourceSnapshot,
};
use oncord_audio::{
    dsp::AudioDspConfig, list_audio_devices, AudioDeviceInventory, LiveVoiceTelemetry,
    NativeVoiceEngine,
};
use oncord_p2p::{
    IncomingP2pVideoFrame, IncomingP2pVoicePacket, OncordP2pMesh, RoomPeerDescriptor,
};
use oncord_protocol::{MessageDto, ThemePreset, VoiceQualityPreset};
use parking_lot::RwLock;
use std::net::{SocketAddr, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use tauri_plugin_updater::UpdaterExt;
use tokio::sync::mpsc;
use tracing_subscriber::EnvFilter;
use url::Url;

struct DesktopCoreState {
    vault: ClientLocalVault,
    voice: Arc<NativeVoiceEngine>,
    p2p: Arc<RwLock<Option<OncordP2pMesh>>>,
    explicit_quit: Arc<AtomicBool>,
}

// ============================================================================
// Tauri IPC Commands (SolidJS UI <-> Persistent Rust Core + Iroh P2P Mesh)
// ============================================================================

#[tauri::command]
fn vault_cache_messages(
    state: tauri::State<'_, DesktopCoreState>,
    messages: Vec<MessageDto>,
) -> Result<(), String> {
    state.vault.cache_messages(&messages)
}

#[tauri::command]
fn vault_load_channel_messages(
    state: tauri::State<'_, DesktopCoreState>,
    channel_id: String,
    limit: usize,
) -> Result<Vec<MessageDto>, String> {
    state.vault.load_channel_messages(&channel_id, limit)
}

#[tauri::command]
fn vault_delete_message(
    state: tauri::State<'_, DesktopCoreState>,
    message_id: String,
) -> Result<(), String> {
    state.vault.delete_message(&message_id)
}

#[tauri::command]
fn vault_save_theme(
    state: tauri::State<'_, DesktopCoreState>,
    preset: ThemePreset,
) -> Result<(), String> {
    state.vault.save_active_theme(&preset)
}

#[tauri::command]
fn vault_load_active_theme(
    state: tauri::State<'_, DesktopCoreState>,
) -> Result<Option<ThemePreset>, String> {
    state.vault.load_active_theme()
}

#[tauri::command]
fn voice_list_devices() -> AudioDeviceInventory {
    list_audio_devices()
}

#[tauri::command]
fn voice_select_devices(
    state: tauri::State<'_, DesktopCoreState>,
    input_id: String,
    output_id: String,
) {
    state.voice.select_devices(input_id, output_id);
}

#[tauri::command]
fn voice_update_dsp(
    state: tauri::State<'_, DesktopCoreState>,
    config: AudioDspConfig,
    preset: VoiceQualityPreset,
) {
    state.voice.update_dsp_config(config, preset);
}

#[tauri::command]
fn audio_play_sfx(state: tauri::State<'_, DesktopCoreState>, kind: String) {
    state.voice.play_ui_sfx(&kind);
}

#[tauri::command]
fn audio_set_sfx_enabled(state: tauri::State<'_, DesktopCoreState>, enabled: bool) {
    state.voice.set_sfx_enabled(enabled);
}

/// Returns this device's Iroh P2P `NodeAddr` JSON (`node_id` + `relay_url` + direct UDP candidates).
#[tauri::command]
async fn p2p_get_local_node_addr(
    state: tauri::State<'_, DesktopCoreState>,
) -> Result<String, String> {
    let mesh_opt = state.p2p.read().clone();
    let Some(mesh) = mesh_opt else {
        return Err("Động cơ P2P Iroh đang khởi tạo...".into());
    };
    mesh.local_node_addr_json().await
}

/// Starts a zero-Radmin P2P Voice Room session directly over Iroh QUIC!
#[tauri::command]
async fn p2p_start_room_voice(
    state: tauri::State<'_, DesktopCoreState>,
    channel_id: String,
    local_ssrc: u32,
) -> Result<(), String> {
    let mesh_opt = state.p2p.read().clone();
    let Some(mesh) = mesh_opt else {
        return Err("Động cơ P2P Iroh chưa sẵn sàng.".into());
    };

    state.voice.start_p2p_voice_session(
        channel_id,
        local_ssrc,
        Arc::new(move |ssrc, seq, opus_bytes| {
            mesh.broadcast_voice_opus(ssrc, seq, opus_bytes);
        }),
    )
}

#[tauri::command]
async fn p2p_sync_room_peers(
    state: tauri::State<'_, DesktopCoreState>,
    peers: Vec<RoomPeerDescriptor>,
) -> Result<(), String> {
    let mesh_opt = state.p2p.read().clone();
    if let Some(mesh) = mesh_opt {
        mesh.sync_room_peers(peers);
    }
    Ok(())
}

#[tauri::command]
async fn p2p_leave_room(state: tauri::State<'_, DesktopCoreState>) -> Result<(), String> {
    state.voice.play_ui_sfx("leave");
    state.voice.stop_session();
    let mesh_opt = state.p2p.read().clone();
    if let Some(mesh) = mesh_opt {
        mesh.leave_room();
    }
    Ok(())
}

#[tauri::command]
async fn p2p_send_video_frame(
    state: tauri::State<'_, DesktopCoreState>,
    sender_user_id: String,
    source: String,
    width: u16,
    height: u16,
    data_url: String,
) -> Result<(), String> {
    let mesh_opt = state.p2p.read().clone();
    if let Some(mesh) = mesh_opt {
        mesh.broadcast_video_frame(&sender_user_id, &source, width, height, &data_url);
    }
    Ok(())
}

#[tauri::command]
async fn p2p_set_user_video_muted(
    state: tauri::State<'_, DesktopCoreState>,
    target_user_id: String,
    muted: bool,
) -> Result<(), String> {
    let mesh_opt = state.p2p.read().clone();
    if let Some(mesh) = mesh_opt {
        mesh.set_user_video_muted(target_user_id, muted);
    }
    Ok(())
}

/// Legacy UDP SFU voice starter kept for self-hosted dedicated server mode compatibility.
#[tauri::command]
async fn voice_start_session(
    state: tauri::State<'_, DesktopCoreState>,
    channel_id: String,
    sfu_host: String,
    sfu_udp_port: u16,
    ssrc: u32,
    session_key_hex: String,
) -> Result<(), String> {
    let key_vec =
        hex::decode(session_key_hex.trim()).map_err(|_| "Khóa phiên thoại hex không hợp lệ")?;
    let session_key: [u8; 32] = key_vec
        .try_into()
        .map_err(|_| "Khóa phiên thoại phải đúng 32 bytes")?;

    let addr_str = format!("{sfu_host}:{sfu_udp_port}");
    let sfu_addr: SocketAddr = addr_str
        .to_socket_addrs()
        .map_err(|e| format!("Không phân giải được địa chỉ Voice SFU {addr_str}: {e}"))?
        .next()
        .ok_or_else(|| "Không tìm thấy IP cho Voice SFU".to_string())?;

    state
        .voice
        .start_voice_session(channel_id, sfu_addr, ssrc, session_key)
}

#[tauri::command]
fn voice_stop_session(state: tauri::State<'_, DesktopCoreState>) {
    state.voice.stop_session();
    if let Some(mesh) = state.p2p.read().as_ref() {
        mesh.leave_room();
    }
}

#[tauri::command]
fn voice_set_mute_deaf(
    state: tauri::State<'_, DesktopCoreState>,
    muted: bool,
    deafened: bool,
) {
    let prev_mute = state.voice.telemetry().muted;
    state.voice.set_muted(muted);
    state.voice.set_deafened(deafened);
    if muted != prev_mute {
        state.voice.play_ui_sfx(if muted { "mute" } else { "unmute" });
    }
}

#[tauri::command]
fn voice_set_ptt(state: tauri::State<'_, DesktopCoreState>, pressed: bool) {
    state.voice.set_ptt_pressed(pressed);
}

#[tauri::command]
fn voice_start_mic_test(
    state: tauri::State<'_, DesktopCoreState>,
    sidetone: bool,
) -> Result<(), String> {
    state.voice.start_mic_test(sidetone)
}

#[tauri::command]
fn voice_get_telemetry(state: tauri::State<'_, DesktopCoreState>) -> LiveVoiceTelemetry {
    let mut t = state.voice.telemetry();
    if let Some(mesh) = state.p2p.read().as_ref() {
        t.stats.candidate_type = format!("iroh_p2p ({} peers)", mesh.connected_peer_count());
    }
    t
}

#[tauri::command]
fn enter_minimal_audio_mode(app: AppHandle) {
    destroy_main_webview(&app);
}

#[tauri::command]
fn get_system_resource_snapshot() -> SystemResourceSnapshot {
    measure_process_tree_resources()
}

#[tauri::command]
fn get_windows_autostart() -> bool {
    is_windows_autostart_enabled()
}

#[tauri::command]
fn set_windows_autostart(enabled: bool) -> Result<bool, String> {
    set_windows_autostart_enabled(enabled)
}

#[tauri::command]
async fn check_and_install_update(
    app: AppHandle,
    endpoint_url: Option<String>,
) -> Result<String, String> {
    if let Some(ref custom_url) = endpoint_url {
        let trimmed = custom_url.trim();
        if trimmed.starts_with("http://") || trimmed.contains("workers.dev") {
            return check_and_install_sha256_verified_update(&app, trimmed).await;
        }
    }

    let mut builder = app.updater_builder();
    if let Some(custom_url) = endpoint_url {
        let parsed =
            Url::parse(custom_url.trim()).map_err(|e| format!("URL cập nhật không hợp lệ: {e}"))?;
        builder = builder
            .endpoints(vec![parsed])
            .map_err(|e| format!("Lỗi cấu hình endpoint cập nhật: {e}"))?;
    }

    let updater = builder
        .build()
        .map_err(|e| format!("Không khởi tạo được trình cập nhật: {e}"))?;

    match updater.check().await {
        Ok(Some(update)) => {
            let ver = update.version.clone();
            update
                .download_and_install(|_chunk, _total| {}, || {})
                .await
                .map_err(|e| format!("Lỗi tải/xác minh chữ ký bản cập nhật v{ver}: {e}"))?;
            Ok(format!(
                "Đã tải và cài đặt thành công Oncord v{ver}. Ứng dụng sẽ khởi động lại!"
            ))
        }
        Ok(None) => Ok("Bạn đang sử dụng phiên bản Oncord mới nhất.".into()),
        Err(e) => Err(format!("Không thể kiểm tra bản cập nhật: {e}")),
    }
}

async fn check_and_install_sha256_verified_update(
    app: &AppHandle,
    manifest_url: &str,
) -> Result<String, String> {
    use oncord_protocol::UpdateManifest;
    use sha2::{Digest, Sha256};

    let client = reqwest::Client::new();
    let res = client
        .get(manifest_url)
        .send()
        .await
        .map_err(|e| format!("Không thể kết nối máy chủ cập nhật: {e}"))?;
    if res.status().as_u16() == 204 {
        return Ok("Bạn đang sử dụng phiên bản Oncord mới nhất.".into());
    }
    if !res.status().is_success() {
        return Err(format!("Máy chủ cập nhật trả về mã lỗi {}", res.status()));
    }

    let manifest: UpdateManifest = res
        .json()
        .await
        .map_err(|e| format!("Manifest cập nhật không hợp lệ: {e}"))?;

    if manifest.version == env!("CARGO_PKG_VERSION") {
        return Ok("Bạn đang sử dụng phiên bản Oncord mới nhất.".into());
    }

    let asset = manifest
        .platforms
        .get("windows-x86_64")
        .ok_or_else(|| "Chưa có gói cài đặt cho nền tảng windows-x86_64.".to_string())?;
    let expected_sha = asset
        .sha256
        .as_deref()
        .ok_or_else(|| "Gói cập nhật thiếu mã kiểm chứng toàn vẹn SHA-256.".to_string())?;

    let bytes = client
        .get(&asset.url)
        .send()
        .await
        .map_err(|e| format!("Lỗi tải gói cập nhật: {e}"))?
        .bytes()
        .await
        .map_err(|e| format!("Lỗi đọc luồng gói cập nhật: {e}"))?;

    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let actual_sha = hex::encode(hasher.finalize());
    if !actual_sha.eq_ignore_ascii_case(expected_sha.trim()) {
        return Err(
            "CẢNH BÁO BẢO MẬT: Mã băm SHA-256 của bộ cài không khớp! Đã hủy cập nhật.".into(),
        );
    }

    let temp_installer =
        std::env::temp_dir().join(format!("Oncord_{}_x64-update.exe", manifest.version));
    std::fs::write(&temp_installer, &bytes)
        .map_err(|e| format!("Không thể ghi bộ cài tạm thời: {e}"))?;

    let _ = std::process::Command::new(&temp_installer)
        .arg("/S")
        .spawn()
        .map_err(|e| format!("Không thể khởi chạy trình nâng cấp: {e}"))?;

    let st = app.state::<DesktopCoreState>();
    st.explicit_quit.store(true, Ordering::SeqCst);
    st.voice.stop_session();
    app.exit(0);
    Ok(format!("Đang cài đặt tự động Oncord v{}...", manifest.version))
}

// ============================================================================
// Ephemeral WebView2 Window Lifecycle (Mode A <-> Mode B)
// ============================================================================

fn open_or_focus_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return;
    }

    let Ok(win) = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("Oncord — Giao tiếp thời gian thực siêu nhẹ")
        .inner_size(1240.0, 800.0)
        .min_inner_size(880.0, 560.0)
        .center()
        .build()
    else {
        tracing::error!("Không thể khởi tạo cửa sổ WebView2");
        return;
    };

    let app_for_ev = app.clone();
    win.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            destroy_main_webview(&app_for_ev);
        }
    });
}

fn destroy_main_webview(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.destroy();
        tracing::info!("Đã chuyển sang Chế độ A (< 100 MB): hủy hoàn toàn cây tiến trình WebView2, giữ nguyên cuộc gọi P2P Iroh");
    }
}

fn setup_system_tray(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let item_open = MenuItem::with_id(
        app,
        "open_ui",
        "Mở giao diện Oncord (Full UI - Mode B)",
        true,
        None::<&str>,
    )?;
    let item_minimal = MenuItem::with_id(
        app,
        "mode_a",
        "Chế độ Chỉ Thoại Siêu Nhẹ (< 100 MB - Mode A)",
        true,
        None::<&str>,
    )?;
    let item_mute = MenuItem::with_id(
        app,
        "toggle_mute",
        "Bật / Tắt Microphone (Ctrl+Shift+M)",
        true,
        None::<&str>,
    )?;
    let item_hangup = MenuItem::with_id(
        app,
        "leave_voice",
        "Ngắt kết nối cuộc gọi",
        true,
        None::<&str>,
    )?;
    let item_quit = MenuItem::with_id(
        app,
        "quit_all",
        "Thoát Oncord hoàn toàn",
        true,
        None::<&str>,
    )?;

    let menu = Menu::with_items(
        app,
        &[&item_open, &item_minimal, &item_mute, &item_hangup, &item_quit],
    )?;

    let mut tray_builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("Oncord — Giao tiếp thời gian thực siêu nhẹ")
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open_ui" => open_or_focus_main_window(app),
            "mode_a" => destroy_main_webview(app),
            "toggle_mute" => {
                let st = app.state::<DesktopCoreState>();
                let now_muted = st.voice.toggle_mute();
                st.voice.play_ui_sfx(if now_muted { "mute" } else { "unmute" });
            }
            "leave_voice" => {
                let st = app.state::<DesktopCoreState>();
                st.voice.play_ui_sfx("leave");
                st.voice.stop_session();
                let p2p_guard = st.p2p.read();
                if let Some(mesh) = p2p_guard.as_ref() {
                    mesh.leave_room();
                }
            }
            "quit_all" => {
                let st = app.state::<DesktopCoreState>();
                st.explicit_quit.store(true, Ordering::SeqCst);
                st.voice.stop_session();
                {
                    let p2p_guard = st.p2p.read();
                    if let Some(mesh) = p2p_guard.as_ref() {
                        mesh.leave_room();
                    }
                }
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                open_or_focus_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        tray_builder = tray_builder.icon(icon);
    }
    let _ = tray_builder.build(app)?;
    Ok(())
}

fn p2p_key_file_path() -> PathBuf {
    if let Ok(app_data) = std::env::var("LOCALAPPDATA") {
        PathBuf::from(app_data)
            .join("Oncord")
            .join("client")
            .join("p2p_secret.key")
    } else {
        PathBuf::from("./p2p_secret.key")
    }
}

fn install_crash_log_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Ok(app_data) = std::env::var("LOCALAPPDATA") {
            let log_dir = PathBuf::from(app_data).join("Oncord").join("client");
            let _ = std::fs::create_dir_all(&log_dir);
            let log_path = log_dir.join("crash.log");
            let line = format!("[PANIC] {info}\n");
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log_path)
            {
                use std::io::Write;
                let _ = f.write_all(line.as_bytes());
            }
        }
        default_hook(info);
    }));
}

fn main() {
    install_crash_log_hook();
    if std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").is_err() {
        std::env::set_var(
            "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,Translate,BackForwardCache,MediaRouter --renderer-process-limit=1 --js-flags=--max-old-space-size=96",
        );
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    let args: Vec<String> = std::env::args().collect();
    let start_minimal = args.iter().any(|a| a == "--minimal");
    let bench_voice_loop = args.iter().any(|a| a == "--bench-voice-loop");

    let vault = ClientLocalVault::open_default().expect("Không thể khởi tạo kho lưu trữ cục bộ Oncord");
    let voice = Arc::new(NativeVoiceEngine::new());
    let p2p_holder: Arc<RwLock<Option<OncordP2pMesh>>> = Arc::new(RwLock::new(None));
    let explicit_quit = Arc::new(AtomicBool::new(false));

    let voice_for_setup = Arc::clone(&voice);
    let p2p_for_setup = Arc::clone(&p2p_holder);
    let quit_for_run = Arc::clone(&explicit_quit);

    let shortcut_mute = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::KeyM);
    let shortcut_mode = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::KeyH);

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        if shortcut == &shortcut_mute {
                            let st = app.state::<DesktopCoreState>();
                            let now_muted = st.voice.toggle_mute();
                            st.voice.play_ui_sfx(if now_muted { "mute" } else { "unmute" });
                        } else if shortcut == &shortcut_mode {
                            if app.get_webview_window("main").is_some() {
                                destroy_main_webview(app);
                            } else {
                                open_or_focus_main_window(app);
                            }
                        }
                    }
                })
                .build(),
        )
        .manage(DesktopCoreState {
            vault,
            voice,
            p2p: p2p_holder,
            explicit_quit,
        })
        .setup(move |app| {
            setup_system_tray(app.handle())?;

            let _ = app.global_shortcut().register(shortcut_mute);
            let _ = app.global_shortcut().register(shortcut_mode);

            if !start_minimal {
                open_or_focus_main_window(app.handle());
            }

            // Initialize Iroh P2P NAT-Traversal Mesh asynchronously so startup stays < 450 ms!
            let app_handle = app.handle().clone();
            let v_engine = Arc::clone(&voice_for_setup);
            let p2p_slot = Arc::clone(&p2p_for_setup);
            tauri::async_runtime::spawn(async move {
                let (voice_tx, mut voice_rx) = mpsc::unbounded_channel::<IncomingP2pVoicePacket>();
                let (video_tx, mut video_rx) = mpsc::unbounded_channel::<IncomingP2pVideoFrame>();

                let v_rx_engine = Arc::clone(&v_engine);
                tokio::spawn(async move {
                    while let Some(pkt) = voice_rx.recv().await {
                        v_rx_engine.push_remote_p2p_opus(pkt.ssrc, pkt.seq, pkt.opus_data);
                    }
                });

                let app_vid = app_handle.clone();
                tokio::spawn(async move {
                    while let Some(frame) = video_rx.recv().await {
                        // Only emit video frames to UI if Mode B WebView2 window is open (0 overhead in Mode A!)
                        if let Some(win) = app_vid.get_webview_window("main") {
                            let _ = win.emit("p2p-remote-frame", frame);
                        }
                    }
                });

                let key_path = p2p_key_file_path();
                match OncordP2pMesh::bind_persistent(&key_path, voice_tx, video_tx).await {
                    Ok(mesh) => {
                        tracing::info!(node_id = %mesh.node_id_string(), "Mạng P2P Iroh đã sẵn sàng");
                        *p2p_slot.write() = Some(mesh);
                    }
                    Err(e) => {
                        tracing::error!("Lỗi khởi tạo Iroh P2P: {e}");
                    }
                }

                if bench_voice_loop {
                    let _ = v_engine.start_p2p_voice_session(
                        "bench-p2p-voice".into(),
                        99_001,
                        Arc::new(|_, _, _| {}),
                    );
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            vault_cache_messages,
            vault_load_channel_messages,
            vault_delete_message,
            vault_save_theme,
            vault_load_active_theme,
            voice_list_devices,
            voice_select_devices,
            voice_update_dsp,
            audio_play_sfx,
            audio_set_sfx_enabled,
            p2p_get_local_node_addr,
            p2p_start_room_voice,
            p2p_sync_room_peers,
            p2p_leave_room,
            p2p_send_video_frame,
            p2p_set_user_video_muted,
            voice_start_session,
            voice_stop_session,
            voice_set_mute_deaf,
            voice_set_ptt,
            voice_start_mic_test,
            voice_get_telemetry,
            enter_minimal_audio_mode,
            get_system_resource_snapshot,
            get_windows_autostart,
            set_windows_autostart,
            check_and_install_update,
        ])
        .build(tauri::generate_context!())
        .expect("Lỗi khởi tạo ứng dụng Desktop Oncord");

    app.run(move |_app_handle, event| {
        if let RunEvent::ExitRequested { api, .. } = event {
            if !quit_for_run.load(Ordering::SeqCst) {
                api.prevent_exit();
            }
        }
    });
}
