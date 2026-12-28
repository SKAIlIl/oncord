import { invoke } from "@tauri-apps/api/core";
import { listen, UnlistenFn } from "@tauri-apps/api/event";
import {
  AudioDeviceInventory,
  AudioDspConfig,
  LiveVoiceTelemetry,
  MessageDto,
  SystemResourceSnapshot,
  ThemePreset,
  VoiceQualityPreset,
} from "../types";

export interface IncomingP2pVideoFrame {
  user_id: string;
  source: "camera" | "screen";
  width: number;
  height: number;
  data_url: string;
}

export interface RoomPeerDescriptor {
  user_id: string;
  p2p_node_addr: string;
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export async function nativeCacheMessages(messages: MessageDto[]): Promise<void> {
  if (!isTauriRuntime() || messages.length === 0) return;
  await invoke("vault_cache_messages", { messages });
}

export async function nativeLoadLocalMessages(
  channelId: string,
  limit = 40
): Promise<MessageDto[]> {
  if (!isTauriRuntime()) return [];
  return await invoke<MessageDto[]>("vault_load_channel_messages", {
    channelId,
    limit,
  });
}

export async function nativeDeleteLocalMessage(messageId: string): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("vault_delete_message", { messageId });
}

export async function nativeSaveThemePreset(preset: ThemePreset): Promise<void> {
  if (!isTauriRuntime()) {
    localStorage.setItem("oncord_active_theme", JSON.stringify(preset));
    return;
  }
  await invoke("vault_save_theme", { preset });
}

export async function nativeLoadThemePreset(): Promise<ThemePreset | null> {
  if (!isTauriRuntime()) {
    const raw = localStorage.getItem("oncord_active_theme");
    return raw ? (JSON.parse(raw) as ThemePreset) : null;
  }
  return await invoke<ThemePreset | null>("vault_load_active_theme");
}

export async function nativeListAudioDevices(): Promise<AudioDeviceInventory> {
  if (!isTauriRuntime()) {
    return {
      inputs: [{ id: "default", name: "Mặc định hệ thống", is_default: true }],
      outputs: [{ id: "default", name: "Mặc định hệ thống", is_default: true }],
    };
  }
  return await invoke<AudioDeviceInventory>("voice_list_devices");
}

export async function nativeSelectAudioDevices(
  inputId: string,
  outputId: string
): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("voice_select_devices", { inputId, outputId });
}

export async function nativeUpdateVoiceDsp(
  config: AudioDspConfig,
  preset: VoiceQualityPreset
): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("voice_update_dsp", { config, preset });
}

export async function nativePlaySfx(
  kind: "join" | "leave" | "mute" | "unmute" | "ring" | "message"
): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("audio_play_sfx", { kind });
}

export async function nativeSetSfxEnabled(enabled: boolean): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("audio_set_sfx_enabled", { enabled });
}

// ============================================================================
// Zero-Radmin Iroh P2P Voice, Video & Screen-Sharing Bridge
// ============================================================================

export async function nativeP2pGetLocalNodeAddr(): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  try {
    return await invoke<string>("p2p_get_local_node_addr");
  } catch {
    return null;
  }
}

export async function nativeP2pStartRoomVoice(
  channelId: string,
  localSsrc: number
): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("p2p_start_room_voice", { channelId, localSsrc });
}

export async function nativeP2pSyncRoomPeers(
  peers: RoomPeerDescriptor[]
): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("p2p_sync_room_peers", { peers });
}

export async function nativeP2pLeaveRoom(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("p2p_leave_room");
}

export async function nativeP2pSendVideoFrame(params: {
  senderUserId: string;
  source: "camera" | "screen";
  width: number;
  height: number;
  dataUrl: string;
}): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("p2p_send_video_frame", params);
}

export async function nativeP2pSetUserVideoMuted(
  targetUserId: string,
  muted: boolean
): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("p2p_set_user_video_muted", { targetUserId, muted });
}

export async function nativeListenP2pRemoteFrames(
  handler: (frame: IncomingP2pVideoFrame) => void
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {};
  return await listen<IncomingP2pVideoFrame>("p2p-remote-frame", (ev) => {
    handler(ev.payload);
  });
}

export async function nativeSetVoiceMuteDeaf(
  muted: boolean,
  deafened: boolean
): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("voice_set_mute_deaf", { muted, deafened });
}

export async function nativeSetPttPressed(pressed: boolean): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("voice_set_ptt", { pressed });
}

export async function nativeStartMicTest(sidetone: boolean): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("voice_start_mic_test", { sidetone });
}

export async function nativeStopVoiceSession(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("voice_stop_session");
}

export async function nativeGetVoiceTelemetry(): Promise<LiveVoiceTelemetry | null> {
  if (!isTauriRuntime()) return null;
  return await invoke<LiveVoiceTelemetry>("voice_get_telemetry");
}

export async function nativeEnterMinimalAudioMode(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("enter_minimal_audio_mode");
}

export async function nativeMeasureMemory(): Promise<SystemResourceSnapshot | null> {
  if (!isTauriRuntime()) return null;
  return await invoke<SystemResourceSnapshot>("get_system_resource_snapshot");
}

export async function nativeGetAutostart(): Promise<boolean> {
  if (!isTauriRuntime()) return false;
  return await invoke<boolean>("get_windows_autostart");
}

export async function nativeSetAutostart(enabled: boolean): Promise<boolean> {
  if (!isTauriRuntime()) return false;
  return await invoke<boolean>("set_windows_autostart", { enabled });
}

export async function nativeCheckAndInstallUpdate(endpointUrl?: string): Promise<string> {
  if (!isTauriRuntime()) {
    return "Tính năng tự động cập nhật yêu cầu chạy bản Desktop Oncord.";
  }
  return await invoke<string>("check_and_install_update", { endpointUrl });
}
