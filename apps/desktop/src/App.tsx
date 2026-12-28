import {
  batch,
  createMemo,
  createSignal,
  For,
  onCleanup,
  onMount,
  Show,
} from "solid-js";
import {
  DEFAULT_CLOUD_SERVER_URL,
  OncordApiClient,
  trimMessageSlidingWindow,
} from "./api/client";
import {
  IncomingP2pVideoFrame,
  nativeCacheMessages,
  nativeCheckAndInstallUpdate,
  nativeDeleteLocalMessage,
  nativeEnterMinimalAudioMode,
  nativeGetAutostart,
  nativeGetVoiceTelemetry,
  nativeListAudioDevices,
  nativeListenP2pRemoteFrames,
  nativeLoadLocalMessages,
  nativeLoadThemePreset,
  nativeMeasureMemory,
  nativeP2pGetLocalNodeAddr,
  nativeP2pLeaveRoom,
  nativeP2pSetUserVideoMuted,
  nativeP2pStartRoomVoice,
  nativeP2pSyncRoomPeers,
  nativePlaySfx,
  nativeSaveThemePreset,
  nativeSelectAudioDevices,
  nativeSetAutostart,
  nativeSetPttPressed,
  nativeSetSfxEnabled,
  nativeSetVoiceMuteDeaf,
  nativeStartMicTest,
  nativeStopVoiceSession,
  nativeUpdateVoiceDsp,
} from "./bridge/nativeBridge";
import { VirtualMessageList } from "./components/VirtualMessageList";
import type {
  P2pCaptureTelemetry,
  P2pMediaCaptureController,
  ShareResolutionPreset,
} from "./media/p2pMediaCapture";
import {
  applyThemeTokensToDom,
  BUILTIN_THEME_PRESETS,
  computeContrastRatio,
  validateThemePreset,
} from "./theme/themeEngine";
import {
  AudioDeviceInventory,
  AudioDspConfig,
  ChannelDto,
  ChannelKind,
  DmChannelDto,
  GuildDetailsDto,
  GuildDto,
  LiveVoiceTelemetry,
  MediaOptimizationMode,
  MessageDto,
  PermBits,
  PresenceStatus,
  ReadStateDto,
  RelationshipDto,
  SystemResourceSnapshot,
  ThemePreset,
  UpdateNotice,
  UserProfile,
  VoiceParticipantState,
  VoiceQualityPreset,
} from "./types";

const APP_VERSION = "0.3.1";

function resolveInitialServerUrl(): string {
  const saved = localStorage.getItem("oncord_server_url");
  // Auto-migrate old localhost or Radmin VPN URLs straight to Oncord Global Cloud!
  if (
    !saved ||
    saved.includes("127.0.0.1") ||
    saved.includes("localhost") ||
    saved.includes("26.") ||
    saved.includes("192.168.")
  ) {
    localStorage.setItem("oncord_server_url", DEFAULT_CLOUD_SERVER_URL);
    return DEFAULT_CLOUD_SERVER_URL;
  }
  return saved;
}

function hashUserIdToSsrc(userId: string): number {
  let h = 2166136261;
  for (let i = 0; i < userId.length; i++) {
    h ^= userId.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return (h >>> 0) || 10001;
}

const api = new OncordApiClient(resolveInitialServerUrl());

export function App() {
  // Auth & Cloud State (No manual IP required — just open & log in like Discord!)
  const [serverUrl, setServerUrl] = createSignal(api.baseUrl);
  const [showCustomServerOpt, setShowCustomServerOpt] = createSignal(false);
  const [authTab, setAuthTab] = createSignal<"login" | "register" | "recover">("login");
  const [authLoading, setAuthLoading] = createSignal(false);
  const [authError, setAuthError] = createSignal<string | null>(null);
  const [recoveryNotice, setRecoveryNotice] = createSignal<string | null>(null);
  const [currentUser, setCurrentUser] = createSignal<UserProfile | null>(null);
  const [myP2pNodeAddr, setMyP2pNodeAddr] = createSignal<string | null>(null);

  const [fUsername, setFUsername] = createSignal("");
  const [fEmail, setFEmail] = createSignal("");
  const [fPassword, setFPassword] = createSignal("");
  const [fDisplayName, setFDisplayName] = createSignal("");
  const [fRecoveryCode, setFRecoveryCode] = createSignal("");

  // Community & Social State
  const [guilds, setGuilds] = createSignal<GuildDto[]>([]);
  const [selectedGuildId, setSelectedGuildId] = createSignal<string | null>(null);
  const [guildDetails, setGuildDetails] = createSignal<GuildDetailsDto | null>(null);
  const [dms, setDms] = createSignal<DmChannelDto[]>([]);
  const [relationships, setRelationships] = createSignal<RelationshipDto[]>([]);
  const [selectedChannelId, setSelectedChannelId] = createSignal<string | null>(null);
  const [readStates, setReadStates] = createSignal<Record<string, ReadStateDto>>({});

  // Incoming DM Call Banner
  const [incomingCall, setIncomingCall] = createSignal<{
    channelId: string;
    callerName: string;
  } | null>(null);

  // Collapsible Panels
  const [showChannelsPanel, setShowChannelsPanel] = createSignal(true);
  const [showMembersPanel, setShowMembersPanel] = createSignal(true);

  // Bounded Chat State
  const [messages, setMessages] = createSignal<MessageDto[]>([]);
  const [oldestCursor, setOldestCursor] = createSignal<string | null>(null);
  const [hasMoreMessages, setHasMoreMessages] = createSignal(false);
  const [loadingMessages, setLoadingMessages] = createSignal(false);
  const [draftText, setDraftText] = createSignal("");
  const [replyTarget, setReplyTarget] = createSignal<MessageDto | null>(null);
  const [typingUser, setTypingUser] = createSignal<string | null>(null);
  const [searchQuery, setSearchQuery] = createSignal("");
  const [searchResults, setSearchResults] = createSignal<MessageDto[] | null>(null);

  // Friends Hub State
  const [friendInput, setFriendInput] = createSignal("");
  const [userSearchResults, setUserSearchResults] = createSignal<UserProfile[]>([]);
  const [socialFeedback, setSocialFeedback] = createSignal<string | null>(null);

  // Real-Time Connection & Memory Telemetry
  const [wsConnected, setWsConnected] = createSignal(false);
  const [wsRttMs, setWsRttMs] = createSignal(0);
  const [memSnapshot, setMemSnapshot] = createSignal<SystemResourceSnapshot | null>(null);
  const [updateNotice, setUpdateNotice] = createSignal<UpdateNotice | null>(null);
  const [updateStatusMsg, setUpdateStatusMsg] = createSignal<string | null>(null);

  // Voice & P2P Audio State
  const [activeVoiceChannelId, setActiveVoiceChannelId] = createSignal<string | null>(null);
  const [voiceParticipants, setVoiceParticipants] = createSignal<VoiceParticipantState[]>([]);
  const [selfMute, setSelfMute] = createSignal(false);
  const [selfDeaf, setSelfDeaf] = createSignal(false);
  const [sfxEnabled, setSfxEnabled] = createSignal(true);
  const [voiceTelemetry, setVoiceTelemetry] = createSignal<LiveVoiceTelemetry | null>(null);
  const [audioDevices, setAudioDevices] = createSignal<AudioDeviceInventory>({
    inputs: [],
    outputs: [],
  });
  const [selectedMicId, setSelectedMicId] = createSignal("default");
  const [selectedSpeakerId, setSelectedSpeakerId] = createSignal("default");
  const [voiceQuality, setVoiceQuality] = createSignal<VoiceQualityPreset>("balanced");
  const [dspConfig, setDspConfig] = createSignal<AudioDspConfig>({
    input_gain: 1.0,
    output_gain: 1.0,
    noise_suppression: true,
    echo_suppression: true,
    auto_gain_control: false,
    push_to_talk: false,
    vad_threshold: 0.45,
  });

  // Lazy Zero-Black-Screen P2P Video & Screen-Share State
  let captureCtrl: P2pMediaCaptureController | null = null;
  const [cameraActive, setCameraActive] = createSignal(false);
  const [screenActive, setScreenActive] = createSignal(false);
  const [localCameraStream, setLocalCameraStream] = createSignal<MediaStream | null>(null);
  const [localScreenStream, setLocalScreenStream] = createSignal<MediaStream | null>(null);
  const [sharedSourceLabel, setSharedSourceLabel] = createSignal("");
  const [remoteVideoFrames, setRemoteVideoFrames] = createSignal<
    Record<string, IncomingP2pVideoFrame>
  >({});
  const [disabledRemoteUsers, setDisabledRemoteUsers] = createSignal<Record<string, boolean>>({});
  const [videoGridMode, setVideoGridMode] = createSignal<"grid" | "spotlight">("grid");
  const [screenRes, setScreenRes] = createSignal<ShareResolutionPreset>("1080p");
  const [screenFps, setScreenFps] = createSignal<15 | 30 | 60>(30);
  const [screenAudio, setScreenAudio] = createSignal(true);
  const [mediaOptMode, setMediaOptMode] =
    createSignal<MediaOptimizationMode>("text_and_detail");
  const [captureMetrics, setCaptureMetrics] = createSignal<P2pCaptureTelemetry | null>(null);

  // Modals & Settings
  const [activeModal, setActiveModal] = createSignal<
    null | "settings" | "create_guild" | "create_channel" | "manage_guild"
  >(null);
  const [settingsTab, setSettingsTab] = createSignal<
    "audio" | "theme" | "account" | "diagnostics"
  >("audio");
  const [micTestRunning, setMicTestRunning] = createSignal(false);
  const [autostartEnabled, setAutostartEnabled] = createSignal(false);
  const [serverDiag, setServerDiag] = createSignal<Record<string, unknown> | null>(null);

  const [newGuildName, setNewGuildName] = createSignal("");
  const [newGuildDesc, setNewGuildDesc] = createSignal("");
  const [inviteJoinCode, setInviteJoinCode] = createSignal("");
  const [generatedInvite, setGeneratedInvite] = createSignal<string | null>(null);
  const [inviteLoading, setInviteLoading] = createSignal(false);
  const [inviteCopied, setInviteCopied] = createSignal(false);
  const [newChName, setNewChName] = createSignal("");
  const [newChKind, setNewChKind] = createSignal<ChannelKind>("text");
  const [newChPrivate, setNewChPrivate] = createSignal(false);
  const [newRoleName, setNewRoleName] = createSignal("");
  const [newRoleColor, setNewRoleColor] = createSignal("#38bdf8");
  const [newRoleModPreset, setNewRoleModPreset] = createSignal(true);
  const [deleteConfirmName, setDeleteConfirmName] = createSignal("");
  const [uiBannerError, setUiBannerError] = createSignal<string | null>(null);

  const [activeTheme, setActiveTheme] = createSignal<ThemePreset>(BUILTIN_THEME_PRESETS[0]);
  const [themeJsonText, setThemeJsonText] = createSignal("");
  const [themeFeedback, setThemeFeedback] = createSignal<string | null>(null);

  onMount(async () => {
    const savedTheme = await nativeLoadThemePreset();
    if (savedTheme && !validateThemePreset(savedTheme)) {
      setActiveTheme(savedTheme);
      applyThemeTokensToDom(savedTheme);
    } else {
      applyThemeTokensToDom(BUILTIN_THEME_PRESETS[0]);
    }

    // Listen for incoming zero-black-screen P2P video/screen frames from Iroh
    const unlistenFrames = await nativeListenP2pRemoteFrames((frame) => {
      if (!activeVoiceChannelId()) return;
      const key = `${frame.user_id}:${frame.source}`;
      setRemoteVideoFrames((prev) => ({ ...prev, [key]: frame }));
    });

    const savedAccess = localStorage.getItem("oncord_access_token");
    const savedRefresh = localStorage.getItem("oncord_refresh_token");
    if (savedAccess) {
      api.setTokens(savedAccess, savedRefresh);
      try {
        const me = await api.getMe();
        setCurrentUser(me);
        await bootstrapSessionData();
      } catch {
        api.setTokens(null, null);
        localStorage.removeItem("oncord_access_token");
        localStorage.removeItem("oncord_refresh_token");
      }
    }

    const onKeyDown = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA") return;
      if (dspConfig().push_to_talk && e.code === "KeyV" && !e.repeat) {
        void nativeSetPttPressed(true);
      }
    };
    const onKeyUp = (e: KeyboardEvent) => {
      if (dspConfig().push_to_talk && e.code === "KeyV") {
        void nativeSetPttPressed(false);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp);

    const pollId = window.setInterval(async () => {
      const mem = await nativeMeasureMemory();
      if (mem) setMemSnapshot(mem);

      if (activeVoiceChannelId() || micTestRunning()) {
        const vt = await nativeGetVoiceTelemetry();
        if (vt) {
          setVoiceTelemetry(vt);
          setSelfMute(vt.muted);
          setSelfDeaf(vt.deafened);
        }
      }
      if (captureCtrl && (cameraActive() || screenActive())) {
        setCaptureMetrics(captureCtrl.getTelemetry());
      }
    }, 2500);

    onCleanup(() => {
      unlistenFrames();
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keyup", onKeyUp);
      clearInterval(pollId);
      captureCtrl?.destroy();
      api.disconnectWebSocket();
    });
  });

  async function refreshAndPublishP2pAddr(): Promise<string | null> {
    let addr = await nativeP2pGetLocalNodeAddr();
    if (!addr) {
      await new Promise((r) => setTimeout(r, 700));
      addr = await nativeP2pGetLocalNodeAddr();
    }
    if (addr) {
      setMyP2pNodeAddr(addr);
      api.sendWs({ op: "announce_p2p_node", d: { p2p_node_addr: addr } });
      void api.updateMe({ p2p_node_addr: addr }).catch(() => {});
    }
    return addr;
  }

  function syncParticipantsToIrohMesh(participants: VoiceParticipantState[]): void {
    const meId = currentUser()?.id;
    const peers = participants
      .filter((p) => p.user_id !== meId && Boolean(p.p2p_node_addr))
      .map((p) => ({
        user_id: p.user_id,
        p2p_node_addr: p.p2p_node_addr!,
      }));
    void nativeP2pSyncRoomPeers(peers);
  }

  async function bootstrapSessionData(): Promise<void> {
    const [gList, dmList, relList, rsList, devs, auto] = await Promise.all([
      api.listGuilds(),
      api.listDms(),
      api.listRelationships(),
      api.listReadStates(),
      nativeListAudioDevices(),
      nativeGetAutostart(),
    ]);

    const rsMap: Record<string, ReadStateDto> = {};
    for (const r of rsList) rsMap[r.channel_id] = r;

    batch(() => {
      setGuilds(gList);
      setDms(dmList);
      setRelationships(relList);
      setReadStates(rsMap);
      setAudioDevices(devs);
      setAutostartEnabled(auto);
    });

    if (gList.length > 0) {
      await selectGuild(gList[0].id);
    }

    api.connectWebSocket(handleRealtimeEvent, (connected, rtt) => {
      setWsConnected(connected);
      setWsRttMs(rtt);
      if (connected) {
        void refreshAndPublishP2pAddr();
      }
    });
  }

  function handleRealtimeEvent(ev: { op: string; d: any }): void {
    const { op, d } = ev;
    switch (op) {
      case "message_created": {
        const msg = d as MessageDto;
        void nativeCacheMessages([msg]);
        if (msg.author_id !== currentUser()?.id) {
          void nativePlaySfx("message");
        }
        if (msg.channel_id === selectedChannelId()) {
          setMessages((prev) => {
            if (prev.some((m) => m.id === msg.id)) return prev;
            const filtered = prev.filter(
              (m) => !(m.client_nonce && m.client_nonce === msg.client_nonce)
            );
            return trimMessageSlidingWindow([...filtered, msg]);
          });
        } else {
          setReadStates((prev) => {
            const cur = prev[msg.channel_id] ?? {
              channel_id: msg.channel_id,
              unread_count: 0,
              mention_count: 0,
            };
            const mentioned = msg.mentions.includes(currentUser()?.id ?? "");
            return {
              ...prev,
              [msg.channel_id]: {
                ...cur,
                unread_count: cur.unread_count + 1,
                mention_count: cur.mention_count + (mentioned ? 1 : 0),
              },
            };
          });
        }
        break;
      }
      case "message_updated": {
        const msg = d as MessageDto;
        void nativeCacheMessages([msg]);
        if (msg.channel_id === selectedChannelId()) {
          setMessages((prev) => prev.map((m) => (m.id === msg.id ? msg : m)));
        }
        break;
      }
      case "message_deleted": {
        void nativeDeleteLocalMessage(d.message_id);
        if (d.channel_id === selectedChannelId()) {
          setMessages((prev) => prev.filter((m) => m.id !== d.message_id));
        }
        break;
      }
      case "typing_started": {
        if (d.channel_id === selectedChannelId() && d.user_id !== currentUser()?.id) {
          setTypingUser(d.display_name);
          setTimeout(() => setTypingUser(null), 3500);
        }
        break;
      }
      case "presence_updated": {
        setGuildDetails((prev) => {
          if (!prev) return prev;
          return {
            ...prev,
            members: prev.members.map((m) =>
              m.user.id === d.user_id
                ? {
                    ...m,
                    user: {
                      ...m.user,
                      status: d.status,
                      custom_status: d.custom_status,
                      active_voice_channel_id: d.active_voice_channel_id,
                    },
                  }
                : m
            ),
          };
        });
        setRelationships((prev) =>
          prev.map((r) =>
            r.target_user.id === d.user_id
              ? {
                  ...r,
                  target_user: {
                    ...r.target_user,
                    status: d.status,
                    custom_status: d.custom_status,
                  },
                }
              : r
          )
        );
        break;
      }
      case "voice_room_snapshot": {
        const list = d.participants as VoiceParticipantState[];
        setVoiceParticipants(list);
        if (d.channel_id === activeVoiceChannelId()) {
          syncParticipantsToIrohMesh(list);
        }
        break;
      }
      case "voice_state_changed": {
        const vp = d as VoiceParticipantState;
        if (vp.channel_id === activeVoiceChannelId()) {
          setVoiceParticipants((prev) => {
            const existed = prev.some((p) => p.user_id === vp.user_id);
            if (!existed && vp.user_id !== currentUser()?.id) {
              void nativePlaySfx("join");
            }
            const next = existed
              ? prev.map((p) => (p.user_id === vp.user_id ? vp : p))
              : [...prev, vp];
            syncParticipantsToIrohMesh(next);
            return next;
          });
          // Clean up remote tiles if peer turned off camera/screen
          if (!vp.video_enabled) {
            setRemoteVideoFrames((prev) => {
              const copy = { ...prev };
              delete copy[`${vp.user_id}:camera`];
              return copy;
            });
          }
          if (!vp.screen_sharing) {
            setRemoteVideoFrames((prev) => {
              const copy = { ...prev };
              delete copy[`${vp.user_id}:screen`];
              return copy;
            });
          }
        }
        setGuildDetails((prev) => {
          if (!prev) return prev;
          const rest = prev.voice_states.filter((p) => p.user_id !== vp.user_id);
          return { ...prev, voice_states: [...rest, vp] };
        });
        break;
      }
      case "voice_participant_left": {
        if (d.channel_id === activeVoiceChannelId()) {
          if (d.user_id !== currentUser()?.id) {
            void nativePlaySfx("leave");
          }
          setVoiceParticipants((prev) => {
            const next = prev.filter((p) => p.user_id !== d.user_id);
            syncParticipantsToIrohMesh(next);
            return next;
          });
          setRemoteVideoFrames((prev) => {
            const copy = { ...prev };
            delete copy[`${d.user_id}:camera`];
            delete copy[`${d.user_id}:screen`];
            return copy;
          });
        }
        setGuildDetails((prev) =>
          prev
            ? {
                ...prev,
                voice_states: prev.voice_states.filter((p) => p.user_id !== d.user_id),
              }
            : prev
        );
        break;
      }
      case "incoming_call_ring": {
        const isMyDm = dms().some((dm) => dm.id === d.channel_id);
        if (
          isMyDm &&
          d.caller_id !== currentUser()?.id &&
          activeVoiceChannelId() !== d.channel_id
        ) {
          void nativePlaySfx("ring");
          setIncomingCall({
            channelId: d.channel_id,
            callerName: d.caller_name,
          });
        }
        break;
      }
      case "guild_updated": {
        const g = d as GuildDto;
        setGuilds((prev) =>
          prev.some((x) => x.id === g.id)
            ? prev.map((x) => (x.id === g.id ? g : x))
            : [...prev, g]
        );
        break;
      }
      case "guild_deleted": {
        setGuilds((prev) => prev.filter((g) => g.id !== d.guild_id));
        if (selectedGuildId() === d.guild_id) {
          void selectGuild(null);
        }
        break;
      }
      case "channel_created": {
        const ch = d as ChannelDto;
        setGuildDetails((prev) =>
          prev && prev.guild.id === ch.guild_id
            ? { ...prev, channels: [...prev.channels, ch] }
            : prev
        );
        break;
      }
      case "member_upserted": {
        setGuildDetails((prev) => {
          if (!prev || prev.guild.id !== d.guild_id) return prev;
          const rest = prev.members.filter((m) => m.user.id !== d.user.id);
          return { ...prev, members: [...rest, d] };
        });
        break;
      }
      case "relationship_updated": {
        const rel = d as RelationshipDto;
        void nativePlaySfx("message");
        setRelationships((prev) => [
          rel,
          ...prev.filter((r) => r.target_user.id !== rel.target_user.id),
        ]);
        break;
      }
      case "relationship_removed": {
        setRelationships((prev) =>
          prev.filter((r) => r.target_user.id !== d.target_user_id)
        );
        break;
      }
      case "dm_channel_created": {
        const dm = d as DmChannelDto;
        setDms((prev) => (prev.some((x) => x.id === dm.id) ? prev : [dm, ...prev]));
        break;
      }
      case "system_update_available": {
        const notice = d as UpdateNotice;
        if (notice.version !== APP_VERSION) {
          setUpdateNotice(notice);
        }
        break;
      }
      case "error": {
        setUiBannerError(d.message);
        break;
      }
    }
  }

  async function selectGuild(guildId: string | null): Promise<void> {
    setSelectedGuildId(guildId);
    setSearchResults(null);
    setGeneratedInvite(null);
    if (!guildId) {
      setGuildDetails(null);
      setSelectedChannelId(null);
      setMessages([]);
      return;
    }
    const details = await api.getGuildDetails(guildId);
    setGuildDetails(details);
    const firstText = details.channels.find((c) => c.kind === "text");
    if (firstText) {
      await openChannel(firstText.id);
    } else {
      setSelectedChannelId(null);
      setMessages([]);
    }
  }

  async function openChannel(channelId: string): Promise<void> {
    setSelectedChannelId(channelId);
    setMessages([]);
    setOldestCursor(null);
    setHasMoreMessages(false);
    setReplyTarget(null);
    setLoadingMessages(true);

    try {
      const cached = await nativeLoadLocalMessages(channelId, 40);
      if (cached.length > 0 && selectedChannelId() === channelId) {
        setMessages(trimMessageSlidingWindow(cached));
      }

      const page = await api.listMessages(channelId, null, 40);
      if (selectedChannelId() === channelId) {
        setMessages(trimMessageSlidingWindow(page.items));
        setOldestCursor(page.next_before_cursor ?? null);
        setHasMoreMessages(page.has_more);
      }
      void nativeCacheMessages(page.items);
      setReadStates((prev) => ({
        ...prev,
        [channelId]: {
          channel_id: channelId,
          last_read_message_id: page.items[page.items.length - 1]?.id ?? null,
          unread_count: 0,
          mention_count: 0,
        },
      }));
    } catch (e: any) {
      setUiBannerError(e?.message ?? "Không thể tải tin nhắn.");
    } finally {
      setLoadingMessages(false);
    }
  }

  async function loadOlderMessages(): Promise<void> {
    const cid = selectedChannelId();
    const cursor = oldestCursor();
    if (!cid || !cursor || loadingMessages()) return;
    setLoadingMessages(true);
    try {
      const page = await api.listMessages(cid, cursor, 30);
      void nativeCacheMessages(page.items);
      setMessages((prev) => [...page.items, ...prev].slice(0, 140));
      setOldestCursor(page.next_before_cursor ?? null);
      setHasMoreMessages(page.has_more);
    } finally {
      setLoadingMessages(false);
    }
  }

  async function handleSendMessage(): Promise<void> {
    const cid = selectedChannelId();
    const text = draftText().trim();
    const me = currentUser();
    if (!cid || !text || !me) return;

    const nonce = `n-${Date.now()}`;
    const replyId = replyTarget()?.id ?? null;
    const optimistic: MessageDto = {
      id: `temp-${nonce}`,
      channel_id: cid,
      author_id: me.id,
      author_username: me.username,
      author_display_name: me.display_name,
      content: text,
      reply_to_id: replyId,
      mentions: [],
      attachments: [],
      client_nonce: nonce,
      created_at: new Date().toISOString(),
      pending: true,
    };

    setDraftText("");
    setReplyTarget(null);
    setMessages((prev) => trimMessageSlidingWindow([...prev, optimistic]));

    try {
      const saved = await api.sendMessage(cid, text, replyId, nonce);
      void nativeCacheMessages([saved]);
      setMessages((prev) =>
        prev.map((m) => (m.client_nonce === nonce ? saved : m))
      );
    } catch (e: any) {
      setMessages((prev) =>
        prev.map((m) =>
          m.client_nonce === nonce ? { ...m, pending: false, failed: true } : m
        )
      );
      setUiBannerError(e?.message ?? "Gửi tin nhắn thất bại.");
    }
  }

  async function ensureCaptureController(): Promise<P2pMediaCaptureController | null> {
    const me = currentUser();
    if (!me) return null;
    if (captureCtrl) return captureCtrl;
    const { P2pMediaCaptureController } = await import("./media/p2pMediaCapture");
    captureCtrl = new P2pMediaCaptureController(me.id);
    return captureCtrl;
  }

  // 1-Click Discord-Style Voice / DM Call Join (Zero Codes, Zero Radmin, Zero IP!)
  async function joinVoiceRoom(channelId: string, isDmCall = false): Promise<void> {
    if (activeVoiceChannelId() === channelId) return;
    await leaveVoiceRoom();
    const me = currentUser();
    if (!me) return;

    setMicTestRunning(false);
    setIncomingCall(null);
    setActiveVoiceChannelId(channelId);

    const p2pAddr = myP2pNodeAddr() ?? (await refreshAndPublishP2pAddr());
    await nativeP2pStartRoomVoice(channelId, hashUserIdToSsrc(me.id));

    api.sendWs({
      op: "voice_join",
      d: {
        channel_id: channelId,
        guild_id: selectedGuildId(),
        self_mute: selfMute(),
        self_deaf: selfDeaf(),
        p2p_node_addr: p2pAddr,
        is_dm_call: isDmCall,
      },
    });
  }

  async function leaveVoiceRoom(): Promise<void> {
    if (!activeVoiceChannelId()) return;
    captureCtrl?.destroy();
    captureCtrl = null;
    setCameraActive(false);
    setScreenActive(false);
    setLocalCameraStream(null);
    setLocalScreenStream(null);
    setRemoteVideoFrames({});
    setCaptureMetrics(null);
    await nativeP2pLeaveRoom();
    api.sendWs({ op: "voice_leave" });
    setActiveVoiceChannelId(null);
    setVoiceParticipants([]);
  }

  function syncVoiceStateToServer(overrides?: Partial<{
    mute: boolean;
    deaf: boolean;
    cam: boolean;
    scr: boolean;
    scrAudio: boolean;
  }>): void {
    if (!activeVoiceChannelId()) return;
    const m = overrides?.mute ?? selfMute();
    const d = overrides?.deaf ?? selfDeaf();
    const cam = overrides?.cam ?? cameraActive();
    const scr = overrides?.scr ?? screenActive();
    const sa = overrides?.scrAudio ?? screenAudio();
    api.sendWs({
      op: "voice_update_state",
      d: {
        self_mute: m,
        self_deaf: d,
        speaking: false,
        video_enabled: cam,
        screen_sharing: scr,
        screen_audio: sa,
        screen_resolution: scr ? screenRes() : null,
        screen_fps: scr ? screenFps() : null,
        p2p_node_addr: myP2pNodeAddr(),
      },
    });
  }

  async function toggleCamera(): Promise<void> {
    if (!activeVoiceChannelId()) return;
    if (cameraActive()) {
      captureCtrl?.stopCamera();
      setCameraActive(false);
      setLocalCameraStream(null);
      syncVoiceStateToServer({ cam: false });
      return;
    }
    try {
      const ctrl = await ensureCaptureController();
      if (!ctrl) return;
      const stream = await ctrl.startCamera(() => {
        setCameraActive(false);
        setLocalCameraStream(null);
        syncVoiceStateToServer({ cam: false });
      });
      setLocalCameraStream(stream);
      setCameraActive(true);
      syncVoiceStateToServer({ cam: true });
    } catch (e: any) {
      setUiBannerError(`Không thể bật camera: ${e?.message ?? e}`);
    }
  }

  async function toggleScreenShare(): Promise<void> {
    if (!activeVoiceChannelId()) return;
    if (screenActive()) {
      captureCtrl?.stopScreenShare();
      setScreenActive(false);
      setLocalScreenStream(null);
      setSharedSourceLabel("");
      syncVoiceStateToServer({ scr: false });
      return;
    }
    try {
      const ctrl = await ensureCaptureController();
      if (!ctrl) return;
      const res = await ctrl.startScreenShare(
        {
          resolution: screenRes(),
          fps: screenFps(),
          includeSystemAudio: screenAudio(),
          optimizationMode: mediaOptMode(),
        },
        () => {
          setScreenActive(false);
          setLocalScreenStream(null);
          setSharedSourceLabel("");
          syncVoiceStateToServer({ scr: false });
        }
      );
      setLocalScreenStream(res.stream);
      setSharedSourceLabel(res.sourceLabel);
      setScreenActive(true);
      syncVoiceStateToServer({ scr: true, scrAudio: screenAudio() });
    } catch (e: any) {
      setUiBannerError(`Không thể chia sẻ màn hình: ${e?.message ?? e}`);
    }
  }

  function toggleRemoteUserVideo(targetUserId: string): void {
    const nextMuted = !Boolean(disabledRemoteUsers()[targetUserId]);
    setDisabledRemoteUsers((prev) => ({ ...prev, [targetUserId]: nextMuted }));
    void nativeP2pSetUserVideoMuted(targetUserId, nextMuted);
  }

  async function handleAuthSubmit(e: Event): Promise<void> {
    e.preventDefault();
    setAuthError(null);
    setAuthLoading(true);
    api.setServerUrl(serverUrl());
    localStorage.setItem("oncord_server_url", api.baseUrl);

    try {
      if (authTab() === "recover") {
        const out = await api.recoverPassword({
          email: fEmail(),
          recovery_code: fRecoveryCode(),
          new_password: fPassword(),
        });
        setRecoveryNotice(
          `Đặt lại mật khẩu thành công! Mã khôi phục mới: ${out.new_recovery_code}`
        );
        setAuthTab("login");
        return;
      }

      const authRes =
        authTab() === "register"
          ? await api.register({
              username: fUsername(),
              email: fEmail(),
              password: fPassword(),
              display_name: fDisplayName() || undefined,
            })
          : await api.login({
              login: fUsername(),
              password: fPassword(),
            });

      api.setTokens(authRes.access_token, authRes.refresh_token);
      localStorage.setItem("oncord_access_token", authRes.access_token);
      localStorage.setItem("oncord_refresh_token", authRes.refresh_token);
      if (authRes.recovery_code) {
        setRecoveryNotice(
          `Mã khôi phục tài khoản một lần: ${authRes.recovery_code} (Hãy lưu giữ cẩn thận)`
        );
      }
      setCurrentUser(authRes.user);
      await bootstrapSessionData();
    } catch (err: any) {
      setAuthError(err?.message ?? "Không thể kết nối đám mây Oncord.");
    } finally {
      setAuthLoading(false);
    }
  }

  async function handleLogout(): Promise<void> {
    await leaveVoiceRoom();
    try {
      await api.logout();
    } catch {
      // ignore
    }
    api.disconnectWebSocket();
    api.setTokens(null, null);
    localStorage.removeItem("oncord_access_token");
    localStorage.removeItem("oncord_refresh_token");
    setCurrentUser(null);
    setMessages([]);
    setGuilds([]);
    setGuildDetails(null);
  }

  const activeChannel = createMemo(() => {
    const cid = selectedChannelId();
    if (!cid) return null;
    if (selectedGuildId()) {
      return guildDetails()?.channels.find((c) => c.id === cid) ?? null;
    }
    const dm = dms().find((d) => d.id === cid);
    if (!dm) return null;
    const otherNames = dm.participants
      .filter((p) => p.id !== currentUser()?.id)
      .map((p) => p.display_name)
      .join(", ");
    return {
      id: dm.id,
      kind: "text" as ChannelKind,
      name: dm.name || otherNames || "Trò chuyện trực tiếp",
      topic: dm.is_group ? "Nhóm trò chuyện" : "Trò chuyện & Gọi trực tiếp",
      position: 0,
      is_private: true,
      bitrate_kbps: 64,
      user_limit: 0,
      overwrites: [],
    } satisfies ChannelDto;
  });

  const remoteTileList = createMemo(() => Object.values(remoteVideoFrames()));

  const isGuildOwnerOrAdmin = createMemo(() => {
    const gd = guildDetails();
    const me = currentUser();
    if (!gd || !me) return false;
    return gd.guild.owner_id === me.id;
  });

  const contrastRatio = createMemo(() =>
    computeContrastRatio(activeTheme().bg_primary, activeTheme().text_primary)
  );

  return (
    <Show
      when={currentUser()}
      fallback={
        <div class="auth-shell">
          <form class="auth-card" onSubmit={handleAuthSubmit}>
            <div class="brand-badge">⚡ ONCORD</div>
            <div style={{ "font-size": "0.85rem", color: "var(--text-muted)" }}>
              Giao tiếp thời gian thực siêu nhẹ — Mở lên là kết bạn, nhắn tin, gọi thoại &amp; chia sẻ màn hình ngay trên toàn cầu.
            </div>

            <div style={{ display: "flex", gap: "6px" }}>
              <button
                type="button"
                class={authTab() === "login" ? "btn-primary" : "btn-ghost"}
                onClick={() => setAuthTab("login")}
              >
                Đăng nhập
              </button>
              <button
                type="button"
                class={authTab() === "register" ? "btn-primary" : "btn-ghost"}
                onClick={() => setAuthTab("register")}
              >
                Đăng ký
              </button>
              <button
                type="button"
                class={authTab() === "recover" ? "btn-primary" : "btn-ghost"}
                onClick={() => setAuthTab("recover")}
              >
                Khôi phục
              </button>
            </div>

            <Show when={authError()}>
              <div class="alert-error">{authError()}</div>
            </Show>
            <Show when={recoveryNotice()}>
              <div class="alert-info">{recoveryNotice()}</div>
            </Show>

            <Show when={authTab() !== "recover"}>
              <div class="field-group">
                <label>
                  {authTab() === "login" ? "Tên người dùng hoặc Email" : "Tên người dùng"}
                </label>
                <input
                  type="text"
                  value={fUsername()}
                  onInput={(e) => setFUsername(e.currentTarget.value)}
                  placeholder="vd: hieu_nguyen"
                  required
                />
              </div>
            </Show>

            <Show when={authTab() === "register" || authTab() === "recover"}>
              <div class="field-group">
                <label>Email</label>
                <input
                  type="email"
                  value={fEmail()}
                  onInput={(e) => setFEmail(e.currentTarget.value)}
                  placeholder="ban@email.com"
                  required
                />
              </div>
            </Show>

            <Show when={authTab() === "register"}>
              <div class="field-group">
                <label>Tên hiển thị</label>
                <input
                  type="text"
                  value={fDisplayName()}
                  onInput={(e) => setFDisplayName(e.currentTarget.value)}
                  placeholder="Hiếu Nguyễn"
                />
              </div>
            </Show>

            <Show when={authTab() === "recover"}>
              <div class="field-group">
                <label>Mã khôi phục tài khoản (ONC-XXXX-...)</label>
                <input
                  type="text"
                  value={fRecoveryCode()}
                  onInput={(e) => setFRecoveryCode(e.currentTarget.value)}
                  required
                />
              </div>
            </Show>

            <div class="field-group">
              <label>{authTab() === "recover" ? "Mật khẩu mới" : "Mật khẩu"}</label>
              <input
                type="password"
                value={fPassword()}
                onInput={(e) => setFPassword(e.currentTarget.value)}
                placeholder="Tối thiểu 8 ký tự"
                required
              />
            </div>

            <button type="submit" class="btn-primary" disabled={authLoading()}>
              {authLoading()
                ? "Đang kết nối..."
                : authTab() === "login"
                ? "Đăng nhập"
                : authTab() === "register"
                ? "Tạo tài khoản mới"
                : "Đặt lại mật khẩu"}
            </button>

            <div>
              <button
                type="button"
                class="btn-ghost"
                style={{ "font-size": "0.75rem", padding: "3px 8px" }}
                onClick={() => setShowCustomServerOpt((v) => !v)}
              >
                {showCustomServerOpt() ? "Ẩn tùy chọn máy chủ" : "⚙️ Tùy chọn máy chủ riêng (Nâng cao)"}
              </button>
              <Show when={showCustomServerOpt()}>
                <div class="field-group" style={{ "margin-top": "6px" }}>
                  <input
                    type="text"
                    value={serverUrl()}
                    onInput={(e) => setServerUrl(e.currentTarget.value)}
                  />
                </div>
              </Show>
            </div>
          </form>
        </div>
      }
    >
      <div class="app-layout">
        {/* Top Banners & Live Resource Bar */}
        <div>
          <Show when={incomingCall()}>
            {(call) => (
              <div
                class="update-banner"
                style={{
                  background: "rgba(34, 197, 94, 0.2)",
                  "border-color": "var(--brand-accent)",
                }}
              >
                <span>
                  📞 <strong>{call().callerName}</strong> đang gọi cho bạn...
                </span>
                <div style={{ display: "flex", gap: "8px" }}>
                  <button
                    class="btn-accent"
                    onClick={async () => {
                      const cid = call().channelId;
                      setSelectedGuildId(null);
                      await openChannel(cid);
                      await joinVoiceRoom(cid, false);
                    }}
                  >
                    Tham gia cuộc gọi
                  </button>
                  <button class="btn-ghost" onClick={() => setIncomingCall(null)}>
                    Bỏ qua
                  </button>
                </div>
              </div>
            )}
          </Show>

          <Show when={updateNotice()}>
            {(notice) => (
              <div class="update-banner">
                <span>
                  🚀 <strong>Bản cập nhật Oncord {notice().version}</strong> đã sẵn sàng:{" "}
                  {notice().notes}
                </span>
                <div style={{ display: "flex", gap: "8px", "align-items": "center" }}>
                  <Show when={updateStatusMsg()}>
                    <span>{updateStatusMsg()}</span>
                  </Show>
                  <button
                    class="btn-primary"
                    onClick={async () => {
                      setUpdateStatusMsg("Đang tải & xác minh SHA-256...");
                      const msg = await nativeCheckAndInstallUpdate(
                        `${api.baseUrl}${notice().manifest_url}`
                      );
                      setUpdateStatusMsg(msg);
                    }}
                  >
                    Cập nhật ngay
                  </button>
                </div>
              </div>
            )}
          </Show>

          <Show when={recoveryNotice()}>
            <div class="update-banner">
              <span>🔑 {recoveryNotice()}</span>
              <button class="btn-ghost" onClick={() => setRecoveryNotice(null)}>
                Đã lưu
              </button>
            </div>
          </Show>

          <Show when={uiBannerError()}>
            <div
              class="update-banner"
              style={{
                background: "rgba(239,68,68,0.18)",
                "border-color": "var(--danger)",
              }}
            >
              <span>⚠️ {uiBannerError()}</span>
              <button class="btn-ghost" onClick={() => setUiBannerError(null)}>
                Đóng
              </button>
            </div>
          </Show>

          <div class="top-statusbar">
            <div class="status-pills">
              <strong style={{ color: "var(--brand-primary)" }}>
                ⚡ ONCORD v{APP_VERSION}
              </strong>
              <span class={`pill ${wsConnected() ? "pill-ok" : "pill-warn"}`}>
                {wsConnected() ? `Cloud Trực tuyến (${wsRttMs()} ms)` : "Đang kết nối lại..."}
              </span>
              <Show when={memSnapshot()}>
                {(mem) => (
                  <span
                    class={`pill ${
                      mem().total_private_mb < 200 ? "pill-ok" : "pill-warn"
                    }`}
                  >
                    RAM: {mem().total_private_mb.toFixed(1)} MB (Core{" "}
                    {mem().main_process_private_mb.toFixed(1)} + UI{" "}
                    {mem().webview_private_mb.toFixed(0)} MB)
                  </span>
                )}
              </Show>
              <Show when={voiceTelemetry()?.connected}>
                <span class="pill pill-ok">
                  {voiceTelemetry()!.stats.candidate_type} |{" "}
                  {voiceTelemetry()!.stats.audio_bitrate_kbps.toFixed(1)} kbps
                </span>
              </Show>
            </div>

            <div class="status-pills">
              <button
                class="btn-ghost"
                style={{ padding: "3px 8px" }}
                onClick={() => setShowChannelsPanel((v) => !v)}
              >
                {showChannelsPanel() ? "Ẩn cột kênh" : "Hiện cột kênh"}
              </button>
              <button
                class="btn-ghost"
                style={{ padding: "3px 8px" }}
                onClick={() => setShowMembersPanel((v) => !v)}
              >
                {showMembersPanel() ? "Ẩn thành viên" : "Hiện thành viên"}
              </button>
              <button
                class="btn-accent"
                style={{ padding: "3px 10px" }}
                title="Đóng hoàn toàn WebView2 để đưa RAM xuống < 40 MB mà vẫn giữ cuộc gọi P2P Iroh!"
                onClick={() => void nativeEnterMinimalAudioMode()}
              >
                Chế độ Chỉ Thoại (&lt;100 MB)
              </button>
            </div>
          </div>
        </div>

        {/* Main 4-Column Workspace */}
        <div class="workspace-columns">
          {/* 1. Guild & DM Rail */}
          <nav class="guild-rail">
            <button
              class={`guild-orb ${selectedGuildId() === null ? "active" : ""}`}
              title="Bạn bè & Tin nhắn trực tiếp"
              onClick={() => void selectGuild(null)}
            >
              DM
            </button>

            <For each={guilds()}>
              {(g) => (
                <button
                  class={`guild-orb ${selectedGuildId() === g.id ? "active" : ""}`}
                  title={g.name}
                  onClick={() => void selectGuild(g.id)}
                >
                  {g.name.slice(0, 2).toUpperCase()}
                </button>
              )}
            </For>

            <button
              class="guild-orb"
              title="Tạo hoặc tham gia máy chủ"
              onClick={() => setActiveModal("create_guild")}
            >
              +
            </button>
          </nav>

          {/* 2. Channel / DM Sidebar + Voice Dock */}
          <Show when={showChannelsPanel()}>
            <aside class="channel-sidebar">
              <div class="sidebar-header">
                <span
                  style={{
                    overflow: "hidden",
                    "text-overflow": "ellipsis",
                    "white-space": "nowrap",
                  }}
                >
                  {selectedGuildId()
                    ? guildDetails()?.guild.name ?? "Máy chủ"
                    : "Bạn bè & Trò chuyện"}
                </span>
                <Show when={selectedGuildId()}>
                  <div style={{ display: "flex", gap: "4px" }}>
                    <Show when={isGuildOwnerOrAdmin()}>
                      <button
                        class="btn-ghost"
                        style={{ padding: "2px 7px" }}
                        onClick={() => setActiveModal("create_channel")}
                      >
                        +Kênh
                      </button>
                    </Show>
                    <button
                      class="btn-ghost"
                      style={{ padding: "2px 7px" }}
                      title="Mời bạn bè & Quản trị máy chủ"
                      onClick={() => setActiveModal("manage_guild")}
                    >
                      ⚙
                    </button>
                  </div>
                </Show>
              </div>

              <div class="channel-scroll">
                <Show
                  when={selectedGuildId() && guildDetails()}
                  fallback={
                    <>
                      <button
                        class={`channel-btn ${selectedChannelId() === null ? "active" : ""}`}
                        onClick={() => setSelectedChannelId(null)}
                      >
                        <span>👥 Danh bạ Bạn bè</span>
                      </button>
                      <div class="cat-label">Trò chuyện trực tiếp</div>
                      <For each={dms()}>
                        {(dm) => {
                          const label = () =>
                            dm.name ||
                            dm.participants
                              .filter((p) => p.id !== currentUser()?.id)
                              .map((p) => p.display_name)
                              .join(", ") ||
                            "Cuộc trò chuyện";
                          const rs = () => readStates()[dm.id];
                          return (
                            <button
                              class={`channel-btn ${
                                selectedChannelId() === dm.id ? "active" : ""
                              }`}
                              onClick={() => void openChannel(dm.id)}
                            >
                              <span>
                                {activeVoiceChannelId() === dm.id ? "🔊" : "💬"} {label()}
                              </span>
                              <Show when={(rs()?.unread_count ?? 0) > 0}>
                                <span class="badge-unread">{rs()!.unread_count}</span>
                              </Show>
                            </button>
                          );
                        }}
                      </For>
                    </>
                  }
                >
                  {(gd) => (
                    <>
                      <div class="cat-label">Kênh Văn Bản</div>
                      <For each={gd().channels.filter((c) => c.kind === "text")}>
                        {(ch) => {
                          const rs = () => readStates()[ch.id];
                          return (
                            <button
                              class={`channel-btn ${
                                selectedChannelId() === ch.id ? "active" : ""
                              }`}
                              onClick={() => void openChannel(ch.id)}
                            >
                              <span>
                                {ch.is_private ? "🔒" : "#"} {ch.name}
                              </span>
                              <Show when={(rs()?.unread_count ?? 0) > 0}>
                                <span class="badge-unread">{rs()!.unread_count}</span>
                              </Show>
                            </button>
                          );
                        }}
                      </For>

                      <div class="cat-label">Phòng Thoại & Chia sẻ MH</div>
                      <For each={gd().channels.filter((c) => c.kind !== "text")}>
                        {(ch) => {
                          const occupants = () =>
                            activeVoiceChannelId() === ch.id
                              ? voiceParticipants()
                              : gd().voice_states.filter((v) => v.channel_id === ch.id);
                          return (
                            <div>
                              <button
                                class={`channel-btn ${
                                  activeVoiceChannelId() === ch.id ? "active" : ""
                                }`}
                                onClick={() => void joinVoiceRoom(ch.id, false)}
                              >
                                <span>
                                  {ch.kind === "meeting_video" ? "📹" : "🔊"} {ch.name}
                                </span>
                              </button>
                              <For each={occupants()}>
                                {(vp) => (
                                  <div
                                    style={{
                                      "padding-left": "22px",
                                      "font-size": "0.79rem",
                                      color: vp.speaking
                                        ? "var(--brand-accent)"
                                        : "var(--text-muted)",
                                      display: "flex",
                                      "justify-content": "space-between",
                                      "padding-right": "8px",
                                    }}
                                  >
                                    <span>
                                      {vp.speaking ? "🟢" : "⚪"} {vp.display_name}
                                    </span>
                                    <span>
                                      {vp.screen_sharing ? "🖥️" : ""}
                                      {vp.video_enabled ? "📷" : ""}
                                      {vp.self_mute ? "🔇" : ""}
                                    </span>
                                  </div>
                                )}
                              </For>
                            </div>
                          );
                        }}
                      </For>
                    </>
                  )}
                </Show>
              </div>

              {/* Active Voice & Screen-Share Control Dock */}
              <Show when={activeVoiceChannelId()}>
                <div class="voice-dock">
                  <div
                    style={{
                      display: "flex",
                      "justify-content": "space-between",
                      "align-items": "center",
                      "font-size": "0.8rem",
                    }}
                  >
                    <strong style={{ color: "var(--brand-accent)" }}>
                      🔊 Đang kết nối P2P ({voiceParticipants().length} người)
                    </strong>
                    <button
                      class="btn-danger"
                      style={{ padding: "3px 8px", "font-size": "0.75rem" }}
                      onClick={() => void leaveVoiceRoom()}
                    >
                      Ngắt
                    </button>
                  </div>

                  <div style={{ display: "flex", gap: "5px" }}>
                    <button
                      class={selfMute() ? "btn-danger" : "btn-ghost"}
                      style={{ flex: 1, padding: "4px 6px", "font-size": "0.78rem" }}
                      onClick={async () => {
                        const next = !selfMute();
                        setSelfMute(next);
                        await nativeSetVoiceMuteDeaf(next, selfDeaf());
                        syncVoiceStateToServer({ mute: next });
                      }}
                    >
                      {selfMute() ? "🔇 Bật Mic" : "🎙 Tắt Mic"}
                    </button>
                    <button
                      class={selfDeaf() ? "btn-danger" : "btn-ghost"}
                      style={{ flex: 1, padding: "4px 6px", "font-size": "0.78rem" }}
                      onClick={async () => {
                        const next = !selfDeaf();
                        setSelfDeaf(next);
                        await nativeSetVoiceMuteDeaf(selfMute(), next);
                        syncVoiceStateToServer({ deaf: next });
                      }}
                    >
                      {selfDeaf() ? "🔕 Bật Loa" : "🎧 Tắt Loa"}
                    </button>
                  </div>

                  <div style={{ display: "flex", gap: "5px" }}>
                    <button
                      class={cameraActive() ? "btn-primary" : "btn-ghost"}
                      style={{ flex: 1, padding: "4px 6px", "font-size": "0.78rem" }}
                      onClick={() => void toggleCamera()}
                    >
                      {cameraActive() ? "📷 Tắt Cam" : "📷 Camera"}
                    </button>
                    <button
                      class={screenActive() ? "btn-accent" : "btn-ghost"}
                      style={{ flex: 1, padding: "4px 6px", "font-size": "0.78rem" }}
                      onClick={() => void toggleScreenShare()}
                    >
                      {screenActive() ? "🛑 Dừng Share" : "🖥️ Chia sẻ MH"}
                    </button>
                  </div>

                  <div style={{ display: "flex", gap: "4px", "font-size": "0.74rem" }}>
                    <select
                      style={{ flex: 1, padding: "3px 5px" }}
                      value={screenRes()}
                      onChange={(e) =>
                        setScreenRes(e.currentTarget.value as ShareResolutionPreset)
                      }
                    >
                      <option value="480p">480p</option>
                      <option value="720p">720p</option>
                      <option value="1080p">1080p FHD</option>
                      <option value="1440p">1440p 2K</option>
                      <option value="4k">4K UHD</option>
                    </select>
                    <select
                      style={{ width: "68px", padding: "3px 5px" }}
                      value={String(screenFps())}
                      onChange={(e) =>
                        setScreenFps(Number(e.currentTarget.value) as 15 | 30 | 60)
                      }
                    >
                      <option value="15">15 FPS</option>
                      <option value="30">30 FPS</option>
                      <option value="60">60 FPS</option>
                    </select>
                    <select
                      style={{ flex: 1, padding: "3px 5px" }}
                      value={mediaOptMode()}
                      onChange={(e) =>
                        setMediaOptMode(e.currentTarget.value as MediaOptimizationMode)
                      }
                    >
                      <option value="text_and_detail">Rõ chữ/Code</option>
                      <option value="balanced">Cân bằng</option>
                      <option value="resource_saver">Tiết kiệm</option>
                    </select>
                  </div>
                </div>
              </Show>

              <div class="user-bar">
                <div style={{ "min-width": 0 }}>
                  <div
                    style={{
                      "font-weight": 600,
                      "font-size": "0.86rem",
                      overflow: "hidden",
                      "text-overflow": "ellipsis",
                    }}
                  >
                    {currentUser()!.display_name}
                  </div>
                  <div style={{ "font-size": "0.74rem", color: "var(--text-muted)" }}>
                    @{currentUser()!.username}
                  </div>
                </div>
                <button
                  class="btn-ghost"
                  style={{ padding: "4px 8px" }}
                  onClick={() => setActiveModal("settings")}
                >
                  Cài đặt
                </button>
              </div>
            </aside>
          </Show>

          {/* 3. Main Stage */}
          <main class="main-stage">
            <Show
              when={selectedGuildId() !== null || selectedChannelId() !== null}
              fallback={
                <div style={{ padding: "18px", "overflow-y": "auto", flex: 1 }}>
                  <h3 style={{ "margin-bottom": "12px" }}>
                    Bạn bè — Kết bạn &amp; Gọi trực tiếp không cần mã
                  </h3>

                  <div
                    style={{
                      display: "flex",
                      gap: "8px",
                      "margin-bottom": "14px",
                      "flex-wrap": "wrap",
                    }}
                  >
                    <input
                      type="text"
                      style={{ flex: 1, "min-width": "220px" }}
                      placeholder="Nhập username người bạn muốn kết bạn (vd: minh_tran)..."
                      value={friendInput()}
                      onInput={(e) => setFriendInput(e.currentTarget.value)}
                    />
                    <button
                      class="btn-primary"
                      onClick={async () => {
                        if (!friendInput().trim()) return;
                        try {
                          const rel = await api.sendFriendRequest(friendInput().trim());
                          setRelationships((prev) => [
                            rel,
                            ...prev.filter((r) => r.target_user.id !== rel.target_user.id),
                          ]);
                          setSocialFeedback(
                            `Đã gửi lời mời kết bạn tới @${rel.target_user.username}`
                          );
                          setFriendInput("");
                        } catch (e: any) {
                          setSocialFeedback(e?.message ?? "Lỗi kết bạn");
                        }
                      }}
                    >
                      Kết bạn
                    </button>
                    <button
                      class="btn-ghost"
                      onClick={async () => {
                        if (!friendInput().trim()) return;
                        setUserSearchResults(await api.searchUsers(friendInput().trim()));
                      }}
                    >
                      Tìm kiếm
                    </button>
                  </div>

                  <Show when={socialFeedback()}>
                    <div class="alert-info" style={{ "margin-bottom": "12px" }}>
                      {socialFeedback()}
                    </div>
                  </Show>

                  <Show when={userSearchResults().length > 0}>
                    <div style={{ "margin-bottom": "16px" }}>
                      <div class="cat-label">Kết quả tìm người dùng</div>
                      <For each={userSearchResults()}>
                        {(u) => (
                          <div class="member-row">
                            <span>
                              <strong>{u.display_name}</strong> (@{u.username})
                            </span>
                            <div style={{ display: "flex", gap: "6px" }}>
                              <button
                                class="btn-primary"
                                onClick={async () => {
                                  const dm = await api.createDm([u.id]);
                                  setDms((prev) =>
                                    prev.some((x) => x.id === dm.id) ? prev : [dm, ...prev]
                                  );
                                  await openChannel(dm.id);
                                }}
                              >
                                Nhắn tin / Gọi
                              </button>
                            </div>
                          </div>
                        )}
                      </For>
                    </div>
                  </Show>

                  <div class="cat-label">Danh sách Bạn bè ({relationships().length})</div>
                  <For each={relationships()}>
                    {(rel) => (
                      <div class="member-row">
                        <div style={{ display: "flex", "align-items": "center", gap: "8px" }}>
                          <span class={`presence-dot presence-${rel.target_user.status}`} />
                          <div>
                            <strong>{rel.target_user.display_name}</strong>{" "}
                            <span style={{ color: "var(--text-muted)" }}>
                              @{rel.target_user.username} •{" "}
                              {rel.kind === "friend"
                                ? "Bạn bè"
                                : rel.kind === "pending_incoming"
                                ? "Lời mời kết bạn đến"
                                : rel.kind === "pending_outgoing"
                                ? "Đang chờ đồng ý"
                                : "Đã chặn"}
                            </span>
                          </div>
                        </div>

                        <div style={{ display: "flex", gap: "6px" }}>
                          <Show when={rel.kind === "pending_incoming"}>
                            <button
                              class="btn-accent"
                              onClick={async () => {
                                const updated = await api.acceptFriend(rel.target_user.id);
                                setRelationships((prev) =>
                                  prev.map((r) =>
                                    r.target_user.id === updated.target_user.id ? updated : r
                                  )
                                );
                              }}
                            >
                              Chấp nhận
                            </button>
                          </Show>

                          <Show when={rel.kind === "friend"}>
                            <button
                              class="btn-primary"
                              onClick={async () => {
                                const dm = await api.createDm([rel.target_user.id]);
                                setDms((prev) =>
                                  prev.some((x) => x.id === dm.id) ? prev : [dm, ...prev]
                                );
                                await openChannel(dm.id);
                              }}
                            >
                              💬 Nhắn tin
                            </button>
                            <button
                              class="btn-accent"
                              onClick={async () => {
                                const dm = await api.createDm([rel.target_user.id]);
                                setDms((prev) =>
                                  prev.some((x) => x.id === dm.id) ? prev : [dm, ...prev]
                                );
                                await openChannel(dm.id);
                                await joinVoiceRoom(dm.id, true);
                              }}
                            >
                              📞 Gọi ngay
                            </button>
                          </Show>

                          <button
                            class="btn-ghost"
                            onClick={async () => {
                              await api.removeRelationship(rel.target_user.id);
                              setRelationships((prev) =>
                                prev.filter((r) => r.target_user.id !== rel.target_user.id)
                              );
                            }}
                          >
                            {rel.kind === "blocked" ? "Bỏ chặn" : "Xóa"}
                          </button>
                        </div>
                      </div>
                    )}
                  </For>
                </div>
              }
            >
              {/* Channel Top Bar (Includes 1-Click Direct Call & Screen Share inside DMs!) */}
              <div class="channel-topbar">
                <div>
                  <strong># {activeChannel()?.name ?? "Kênh"}</strong>
                  <Show when={activeChannel()?.topic}>
                    <span
                      style={{
                        "margin-left": "10px",
                        "font-size": "0.82rem",
                        color: "var(--text-muted)",
                      }}
                    >
                      {activeChannel()!.topic}
                    </span>
                  </Show>
                </div>

                <div style={{ display: "flex", gap: "6px", "align-items": "center" }}>
                  <Show when={selectedGuildId() === null && selectedChannelId()}>
                    {(dmId) => (
                      <>
                        <button
                          class={
                            activeVoiceChannelId() === dmId() ? "btn-danger" : "btn-accent"
                          }
                          onClick={() => {
                            if (activeVoiceChannelId() === dmId()) {
                              void leaveVoiceRoom();
                            } else {
                              void joinVoiceRoom(dmId(), true);
                            }
                          }}
                        >
                          {activeVoiceChannelId() === dmId() ? "🛑 Kết thúc gọi" : "📞 Gọi Thoại"}
                        </button>
                        <button
                          class="btn-primary"
                          onClick={async () => {
                            if (activeVoiceChannelId() !== dmId()) {
                              await joinVoiceRoom(dmId(), true);
                            }
                            await toggleScreenShare();
                          }}
                        >
                          🖥️ Chia sẻ MH
                        </button>
                      </>
                    )}
                  </Show>

                  <input
                    type="text"
                    placeholder="Tìm tin nhắn..."
                    style={{ width: "175px", padding: "4px 8px" }}
                    value={searchQuery()}
                    onInput={(e) => setSearchQuery(e.currentTarget.value)}
                    onKeyDown={async (e) => {
                      if (e.key === "Enter" && searchQuery().trim()) {
                        setSearchResults(
                          await api.searchMessages(searchQuery().trim(), selectedGuildId())
                        );
                      }
                    }}
                  />
                </div>
              </div>

              {/* Zero-Black-Screen Video Call & High-Clarity Screen-Share Stage */}
              <Show
                when={
                  cameraActive() || screenActive() || remoteTileList().length > 0
                }
              >
                <div class="media-stage">
                  <div
                    style={{
                      display: "flex",
                      "justify-content": "space-between",
                      "align-items": "center",
                      "font-size": "0.78rem",
                      gap: "8px",
                      "flex-wrap": "wrap",
                    }}
                  >
                    <div>
                      <Show when={screenActive()}>
                        <span class="pill pill-ok">
                          🖥️ Đang chia sẻ: {sharedSourceLabel()} ({screenRes()})
                        </span>{" "}
                      </Show>
                      <Show when={captureMetrics()}>
                        {(cm) => (
                          <span class="pill">
                            Nguồn: {cm().captureRes} → Phát P2P: {cm().encodedRes} @{" "}
                            {cm().actualFps} fps ({cm().outboundKbps} kbps)
                          </span>
                        )}
                      </Show>
                    </div>
                    <button
                      class="btn-ghost"
                      style={{ padding: "2px 8px" }}
                      onClick={() =>
                        setVideoGridMode((m) => (m === "grid" ? "spotlight" : "grid"))
                      }
                    >
                      Bố cục: {videoGridMode() === "grid" ? "Lưới" : "Phóng lớn"}
                    </button>
                  </div>

                  <div
                    class={`video-grid ${
                      videoGridMode() === "spotlight" ? "spotlight" : ""
                    }`}
                  >
                    <Show when={localScreenStream()}>
                      {(stream) => (
                        <div class="video-tile speaking">
                          <video
                            autoplay
                            muted
                            playsinline
                            ref={(el) => {
                              el.srcObject = stream();
                              void el.play().catch(() => {});
                            }}
                          />
                          <div class="tile-overlay">
                            <span>🖥️ Màn hình của bạn ({screenRes()})</span>
                            <button
                              class="btn-danger"
                              style={{ padding: "2px 6px" }}
                              onClick={() => void toggleScreenShare()}
                            >
                              Dừng
                            </button>
                          </div>
                        </div>
                      )}
                    </Show>

                    <Show when={localCameraStream()}>
                      {(stream) => (
                        <div class="video-tile">
                          <video
                            autoplay
                            muted
                            playsinline
                            ref={(el) => {
                              el.srcObject = stream();
                              void el.play().catch(() => {});
                            }}
                          />
                          <div class="tile-overlay">
                            <span>📷 Camera của bạn</span>
                          </div>
                        </div>
                      )}
                    </Show>

                    <For each={remoteTileList()}>
                      {(tile) => {
                        const isPaused = () =>
                          Boolean(disabledRemoteUsers()[tile.user_id]);
                        const senderName = () =>
                          voiceParticipants().find((p) => p.user_id === tile.user_id)
                            ?.display_name ?? `Thành viên ${tile.user_id.slice(-5)}`;
                        return (
                          <div class="video-tile speaking">
                            <Show
                              when={!isPaused()}
                              fallback={
                                <div style={{ color: "var(--text-muted)" }}>
                                  Đã tắt nhận hình ảnh người này
                                </div>
                              }
                            >
                              <img
                                src={tile.data_url}
                                alt={senderName()}
                                style={{
                                  width: "100%",
                                  height: "100%",
                                  "max-height": "46vh",
                                  "object-fit": "contain",
                                  background: "#000",
                                }}
                              />
                            </Show>
                            <div class="tile-overlay">
                              <span>
                                {tile.source === "screen" ? "🖥️" : "📷"} {senderName()} (
                                {tile.width}x{tile.height})
                              </span>
                              <button
                                class="btn-ghost"
                                style={{ padding: "1px 6px", "font-size": "0.72rem" }}
                                onClick={() => toggleRemoteUserVideo(tile.user_id)}
                              >
                                {isPaused() ? "Xem lại" : "Tắt hình"}
                              </button>
                            </div>
                          </div>
                        );
                      }}
                    </For>
                  </div>
                </div>
              </Show>

              <Show when={searchResults() !== null}>
                <div
                  style={{
                    background: "var(--bg-secondary)",
                    "border-bottom": "1px solid var(--border-subtle)",
                    "max-height": "200px",
                    "overflow-y": "auto",
                    padding: "10px 16px",
                  }}
                >
                  <div
                    style={{
                      display: "flex",
                      "justify-content": "space-between",
                      "margin-bottom": "6px",
                    }}
                  >
                    <span class="cat-label">
                      Kết quả cho "{searchQuery()}" ({searchResults()!.length})
                    </span>
                    <button class="btn-ghost" onClick={() => setSearchResults(null)}>
                      Đóng
                    </button>
                  </div>
                  <For each={searchResults()!}>
                    {(hit) => (
                      <div
                        class="msg-item"
                        style={{ cursor: "pointer" }}
                        onClick={() => {
                          setSearchResults(null);
                          void openChannel(hit.channel_id);
                        }}
                      >
                        <strong>{hit.author_display_name}</strong>: {hit.content}
                      </div>
                    )}
                  </For>
                </div>
              </Show>

              <VirtualMessageList
                messages={messages()}
                currentUserId={currentUser()!.id}
                serverBaseUrl={api.baseUrl}
                hasMoreOlder={hasMoreMessages()}
                loadingOlder={loadingMessages()}
                onLoadOlder={() => void loadOlderMessages()}
                onReply={(m) => setReplyTarget(m)}
                onEdit={async (m, content) => {
                  try {
                    const updated = await api.editMessage(m.channel_id, m.id, content);
                    void nativeCacheMessages([updated]);
                    setMessages((prev) =>
                      prev.map((x) => (x.id === updated.id ? updated : x))
                    );
                  } catch (e: any) {
                    setUiBannerError(e?.message ?? "Không thể sửa tin nhắn");
                  }
                }}
                onDelete={async (m) => {
                  try {
                    await api.deleteMessage(m.channel_id, m.id);
                    void nativeDeleteLocalMessage(m.id);
                    setMessages((prev) => prev.filter((x) => x.id !== m.id));
                  } catch (e: any) {
                    setUiBannerError(e?.message ?? "Không có quyền xóa tin nhắn");
                  }
                }}
              />

              <div class="composer-bar">
                <Show when={replyTarget()}>
                  {(rt) => (
                    <div
                      style={{
                        display: "flex",
                        "justify-content": "space-between",
                        "font-size": "0.78rem",
                        color: "var(--brand-primary)",
                      }}
                    >
                      <span>
                        Đang trả lời <strong>{rt().author_display_name}</strong>:{" "}
                        {rt().content.slice(0, 60)}
                      </span>
                      <button
                        class="btn-ghost"
                        style={{ padding: "1px 6px" }}
                        onClick={() => setReplyTarget(null)}
                      >
                        Hủy
                      </button>
                    </div>
                  )}
                </Show>

                <Show when={typingUser()}>
                  <div style={{ "font-size": "0.75rem", color: "var(--text-muted)" }}>
                    ✍️ {typingUser()} đang nhập tin nhắn...
                  </div>
                </Show>

                <div class="composer-row">
                  <input
                    type="text"
                    placeholder={`Nhắn tin tới #${activeChannel()?.name ?? "kênh"}...`}
                    value={draftText()}
                    onInput={(e) => {
                      setDraftText(e.currentTarget.value);
                      const cid = selectedChannelId();
                      if (cid && e.currentTarget.value.length === 1) {
                        api.sendWs({ op: "typing_start", d: { channel_id: cid } });
                      }
                    }}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" && !e.shiftKey) {
                        e.preventDefault();
                        void handleSendMessage();
                      }
                    }}
                  />
                  <button class="btn-primary" onClick={() => void handleSendMessage()}>
                    Gửi
                  </button>
                </div>
              </div>
            </Show>
          </main>

          {/* 4. Member Sidebar */}
          <Show when={showMembersPanel() && selectedGuildId() && guildDetails()}>
            {(gd) => (
              <aside class="member-sidebar">
                <div class="cat-label">Thành viên ({gd().members.length})</div>
                <For each={gd().members}>
                  {(m) => (
                    <div class="member-row">
                      <div
                        style={{
                          display: "flex",
                          "align-items": "center",
                          gap: "7px",
                          "min-width": 0,
                        }}
                      >
                        <span class={`presence-dot presence-${m.user.status}`} />
                        <div style={{ "min-width": 0 }}>
                          <div
                            style={{
                              "font-size": "0.84rem",
                              "font-weight": 600,
                              overflow: "hidden",
                              "text-overflow": "ellipsis",
                              "white-space": "nowrap",
                            }}
                          >
                            {m.user.display_name}{" "}
                            {gd().guild.owner_id === m.user.id ? "👑" : ""}
                          </div>
                          <Show when={m.user.custom_status}>
                            <div
                              style={{
                                "font-size": "0.72rem",
                                color: "var(--text-muted)",
                              }}
                            >
                              {m.user.custom_status}
                            </div>
                          </Show>
                        </div>
                      </div>
                    </div>
                  )}
                </For>
              </aside>
            )}
          </Show>
        </div>

        {/* Modals */}
        <Show when={activeModal() === "create_guild"}>
          <div class="modal-backdrop" onClick={() => setActiveModal(null)}>
            <div class="modal-panel" onClick={(e) => e.stopPropagation()}>
              <h3>Tạo hoặc Tham gia Máy chủ Cộng đồng</h3>

              <div class="field-group">
                <label>Tên máy chủ mới</label>
                <input
                  type="text"
                  placeholder="vd: Hội Anh Em Gaming"
                  value={newGuildName()}
                  onInput={(e) => setNewGuildName(e.currentTarget.value)}
                />
              </div>
              <div class="field-group">
                <label>Mô tả</label>
                <input
                  type="text"
                  placeholder="Phòng thoại & chia sẻ màn hình siêu nhẹ"
                  value={newGuildDesc()}
                  onInput={(e) => setNewGuildDesc(e.currentTarget.value)}
                />
              </div>
              <button
                class="btn-primary"
                onClick={async () => {
                  if (!newGuildName().trim()) return;
                  const created = await api.createGuild(
                    newGuildName().trim(),
                    newGuildDesc().trim() || undefined
                  );
                  setGuilds((prev) => [...prev, created.guild]);
                  setNewGuildName("");
                  setNewGuildDesc("");
                  setActiveModal(null);
                  await selectGuild(created.guild.id);
                }}
              >
                Tạo máy chủ
              </button>

              <hr style={{ "border-color": "var(--border-subtle)" }} />

              <div class="field-group">
                <label>Hoặc tham gia máy chủ công khai bằng mã lời mời</label>
                <div style={{ display: "flex", gap: "8px" }}>
                  <input
                    type="text"
                    style={{ flex: 1 }}
                    placeholder="Nhập mã lời mời máy chủ..."
                    value={inviteJoinCode()}
                    onInput={(e) => setInviteJoinCode(e.currentTarget.value)}
                  />
                  <button
                    class="btn-accent"
                    onClick={async () => {
                      const code = inviteJoinCode().trim();
                      if (!code) return;
                      const joined = await api.joinInvite(code);
                      setGuilds((prev) =>
                        prev.some((g) => g.id === joined.guild.id)
                          ? prev
                          : [...prev, joined.guild]
                      );
                      setInviteJoinCode("");
                      setActiveModal(null);
                      await selectGuild(joined.guild.id);
                    }}
                  >
                    Tham gia
                  </button>
                </div>
              </div>
            </div>
          </div>
        </Show>

        <Show when={activeModal() === "create_channel" && selectedGuildId()}>
          <div class="modal-backdrop" onClick={() => setActiveModal(null)}>
            <div class="modal-panel" onClick={(e) => e.stopPropagation()}>
              <h3>Tạo Kênh Mới</h3>
              <div class="field-group">
                <label>Loại kênh</label>
                <select
                  value={newChKind()}
                  onChange={(e) => setNewChKind(e.currentTarget.value as ChannelKind)}
                >
                  <option value="text">Kênh Văn Bản (#)</option>
                  <option value="voice">Phòng Thoại P2P (🔊)</option>
                  <option value="meeting_video">Phòng Họp Video & Chia sẻ MH (📹)</option>
                </select>
              </div>
              <div class="field-group">
                <label>Tên kênh</label>
                <input
                  type="text"
                  value={newChName()}
                  onInput={(e) => setNewChName(e.currentTarget.value)}
                  placeholder="vd: sanh-voice-2"
                />
              </div>
              <label style={{ display: "flex", gap: "8px", "align-items": "center" }}>
                <input
                  type="checkbox"
                  checked={newChPrivate()}
                  onChange={(e) => setNewChPrivate(e.currentTarget.checked)}
                />
                Kênh riêng tư
              </label>
              <div style={{ display: "flex", gap: "8px", "justify-content": "flex-end" }}>
                <button class="btn-ghost" onClick={() => setActiveModal(null)}>
                  Hủy
                </button>
                <button
                  class="btn-primary"
                  onClick={async () => {
                    const gid = selectedGuildId();
                    if (!gid || !newChName().trim()) return;
                    const ch = await api.createChannel(gid, {
                      kind: newChKind(),
                      name: newChName().trim(),
                      is_private: newChPrivate(),
                    });
                    setNewChName("");
                    setNewChPrivate(false);
                    setActiveModal(null);
                    setGuildDetails(await api.getGuildDetails(gid));
                    if (ch.kind === "text") await openChannel(ch.id);
                  }}
                >
                  Tạo kênh
                </button>
              </div>
            </div>
          </div>
        </Show>

        {/* Manage Guild Modal — Includes 1-Click Direct Add Friend to Server (Zero Code Copying!) */}
        <Show when={activeModal() === "manage_guild" && guildDetails()}>
          {(gd) => (
            <div class="modal-backdrop" onClick={() => setActiveModal(null)}>
              <div class="modal-panel" onClick={(e) => e.stopPropagation()}>
                <h3>Mời Bạn Bè &amp; Quản Trị: {gd().guild.name}</h3>

                <div>
                  <div class="cat-label">
                    Mời thẳng Bạn bè vào Máy chủ (1 cú nhấp — không cần gửi mã)
                  </div>
                  <For
                    each={relationships().filter(
                      (r) =>
                        r.kind === "friend" &&
                        !gd().members.some((m) => m.user.id === r.target_user.id)
                    )}
                    fallback={
                      <div style={{ "font-size": "0.82rem", color: "var(--text-muted)" }}>
                        Tất cả bạn bè của bạn đều đã ở trong máy chủ này (hoặc kết bạn thêm ở mục DM).
                      </div>
                    }
                  >
                    {(rel) => (
                      <div class="member-row">
                        <span>
                          <strong>{rel.target_user.display_name}</strong> (@
                          {rel.target_user.username})
                        </span>
                        <button
                          class="btn-accent"
                          onClick={async () => {
                            await api.addFriendDirectlyToGuild(
                              gd().guild.id,
                              rel.target_user.id
                            );
                            setGuildDetails(await api.getGuildDetails(gd().guild.id));
                          }}
                        >
                          + Thêm vào máy chủ
                        </button>
                      </div>
                    )}
                  </For>
                </div>

                <div style={{ display: "flex", gap: "8px", "align-items": "center", "flex-wrap": "wrap" }}>
                  <button
                    class="btn-ghost"
                    disabled={inviteLoading()}
                    onClick={async () => {
                      setUiBannerError(null);
                      setInviteLoading(true);
                      setInviteCopied(false);
                      try {
                        const inv = await api.createInvite(gd().guild.id, 50, 48);
                        setGeneratedInvite(inv.code);
                        try {
                          await navigator.clipboard?.writeText(inv.code);
                          setInviteCopied(true);
                        } catch {
                          // clipboard optional
                        }
                      } catch (err: any) {
                        setUiBannerError(err?.message || "Không thể tạo mã mời lúc này.");
                      } finally {
                        setInviteLoading(false);
                      }
                    }}
                  >
                    {inviteLoading()
                      ? "Đang tạo mã mời..."
                      : "Hoặc tạo mã mời công khai cho người lạ"}
                  </button>
                  <Show when={generatedInvite()}>
                    <span class="pill pill-ok" style={{ display: "inline-flex", gap: "8px", "align-items": "center" }}>
                      <span>
                        Mã mời: <strong>{generatedInvite()}</strong>
                      </span>
                      <button
                        class="btn-ghost"
                        style={{ padding: "2px 8px", "font-size": "0.75rem" }}
                        onClick={async () => {
                          const code = generatedInvite();
                          if (!code) return;
                          try {
                            await navigator.clipboard?.writeText(code);
                            setInviteCopied(true);
                          } catch {
                            // ignore clipboard restriction
                          }
                        }}
                      >
                        {inviteCopied() ? "✓ Đã sao chép" : "📋 Sao chép"}
                      </button>
                    </span>
                  </Show>
                </div>

                <Show when={isGuildOwnerOrAdmin()}>
                  <hr style={{ "border-color": "var(--border-subtle)" }} />
                  <h4>Vai trò &amp; Phân quyền</h4>
                  <div style={{ display: "flex", gap: "8px", "flex-wrap": "wrap" }}>
                    <input
                      type="text"
                      placeholder="Tên vai trò mới"
                      value={newRoleName()}
                      onInput={(e) => setNewRoleName(e.currentTarget.value)}
                    />
                    <input
                      type="color"
                      value={newRoleColor()}
                      onInput={(e) => setNewRoleColor(e.currentTarget.value)}
                    />
                    <label style={{ display: "flex", gap: "5px", "align-items": "center" }}>
                      <input
                        type="checkbox"
                        checked={newRoleModPreset()}
                        onChange={(e) => setNewRoleModPreset(e.currentTarget.checked)}
                      />
                      Quyền Điều hành
                    </label>
                    <button
                      class="btn-primary"
                      onClick={async () => {
                        if (!newRoleName().trim()) return;
                        const bits = newRoleModPreset()
                          ? PermBits.VIEW_CHANNEL |
                            PermBits.SEND_MESSAGES |
                            PermBits.MANAGE_MESSAGES |
                            PermBits.KICK_MEMBERS |
                            PermBits.CONNECT_VOICE |
                            PermBits.SPEAK
                          : PermBits.VIEW_CHANNEL |
                            PermBits.SEND_MESSAGES |
                            PermBits.CONNECT_VOICE |
                            PermBits.SPEAK;
                        await api.createRole(gd().guild.id, {
                          name: newRoleName().trim(),
                          color: newRoleColor(),
                          permissions_bits: bits,
                        });
                        setNewRoleName("");
                        setGuildDetails(await api.getGuildDetails(gd().guild.id));
                      }}
                    >
                      Tạo vai trò
                    </button>
                  </div>
                </Show>

                <hr style={{ "border-color": "var(--border-subtle)" }} />
                <Show
                  when={gd().guild.owner_id === currentUser()?.id}
                  fallback={
                    <button
                      class="btn-danger"
                      onClick={async () => {
                        const gid = gd().guild.id;
                        await api.leaveGuild(gid);
                        setGuilds((prev) => prev.filter((x) => x.id !== gid));
                        setActiveModal(null);
                        await selectGuild(null);
                      }}
                    >
                      Rời khỏi máy chủ
                    </button>
                  }
                >
                  <div class="field-group">
                    <label style={{ color: "var(--danger)" }}>
                      Nhập "{gd().guild.name}" để xác nhận xóa máy chủ:
                    </label>
                    <div style={{ display: "flex", gap: "8px" }}>
                      <input
                        type="text"
                        style={{ flex: 1 }}
                        value={deleteConfirmName()}
                        onInput={(e) => setDeleteConfirmName(e.currentTarget.value)}
                      />
                      <button
                        class="btn-danger"
                        disabled={deleteConfirmName().trim() !== gd().guild.name}
                        onClick={async () => {
                          const gid = gd().guild.id;
                          await api.deleteGuild(gid, deleteConfirmName().trim());
                          setDeleteConfirmName("");
                          setGuilds((prev) => prev.filter((x) => x.id !== gid));
                          setActiveModal(null);
                          await selectGuild(null);
                        }}
                      >
                        Xóa máy chủ
                      </button>
                    </div>
                  </div>
                </Show>
              </div>
            </div>
          )}
        </Show>

        {/* Settings Modal */}
        <Show when={activeModal() === "settings"}>
          <div class="modal-backdrop" onClick={() => setActiveModal(null)}>
            <div class="modal-panel" onClick={(e) => e.stopPropagation()}>
              <div
                style={{
                  display: "flex",
                  "justify-content": "space-between",
                  "align-items": "center",
                }}
              >
                <h3>Cài đặt Oncord v{APP_VERSION}</h3>
                <button class="btn-ghost" onClick={() => setActiveModal(null)}>
                  Đóng
                </button>
              </div>

              <div style={{ display: "flex", gap: "6px", "flex-wrap": "wrap" }}>
                <button
                  class={settingsTab() === "audio" ? "btn-primary" : "btn-ghost"}
                  onClick={() => setSettingsTab("audio")}
                >
                  🎙 Âm thanh &amp; DSP
                </button>
                <button
                  class={settingsTab() === "theme" ? "btn-primary" : "btn-ghost"}
                  onClick={() => {
                    setSettingsTab("theme");
                    setThemeJsonText(JSON.stringify(activeTheme(), null, 2));
                  }}
                >
                  🎨 Giao diện Theme
                </button>
                <button
                  class={settingsTab() === "account" ? "btn-primary" : "btn-ghost"}
                  onClick={() => setSettingsTab("account")}
                >
                  👤 Hồ sơ &amp; Chạy nền
                </button>
                <button
                  class={settingsTab() === "diagnostics" ? "btn-primary" : "btn-ghost"}
                  onClick={async () => {
                    setSettingsTab("diagnostics");
                    setServerDiag(await api.getServerDiagnostics());
                  }}
                >
                  📊 Chẩn đoán &amp; Cập nhật
                </button>
              </div>

              <Show when={settingsTab() === "audio"}>
                <div class="settings-grid">
                  <div class="field-group">
                    <label>Thiết bị Microphone</label>
                    <select
                      value={selectedMicId()}
                      onChange={async (e) => {
                        setSelectedMicId(e.currentTarget.value);
                        await nativeSelectAudioDevices(
                          e.currentTarget.value,
                          selectedSpeakerId()
                        );
                      }}
                    >
                      <For each={audioDevices().inputs}>
                        {(d) => <option value={d.id}>{d.name}</option>}
                      </For>
                    </select>
                  </div>

                  <div class="field-group">
                    <label>Thiết bị Loa đầu ra</label>
                    <select
                      value={selectedSpeakerId()}
                      onChange={async (e) => {
                        setSelectedSpeakerId(e.currentTarget.value);
                        await nativeSelectAudioDevices(
                          selectedMicId(),
                          e.currentTarget.value
                        );
                      }}
                    >
                      <For each={audioDevices().outputs}>
                        {(d) => <option value={d.id}>{d.name}</option>}
                      </For>
                    </select>
                  </div>

                  <div class="field-group">
                    <label>
                      Âm lượng Mic ({Math.round(dspConfig().input_gain * 100)}%)
                    </label>
                    <input
                      type="range"
                      min="0"
                      max="2"
                      step="0.05"
                      value={dspConfig().input_gain}
                      onInput={(e) => {
                        const next = {
                          ...dspConfig(),
                          input_gain: Number(e.currentTarget.value),
                        };
                        setDspConfig(next);
                        void nativeUpdateVoiceDsp(next, voiceQuality());
                      }}
                    />
                  </div>

                  <div class="field-group">
                    <label>
                      Âm lượng Loa ({Math.round(dspConfig().output_gain * 100)}%)
                    </label>
                    <input
                      type="range"
                      min="0"
                      max="2"
                      step="0.05"
                      value={dspConfig().output_gain}
                      onInput={(e) => {
                        const next = {
                          ...dspConfig(),
                          output_gain: Number(e.currentTarget.value),
                        };
                        setDspConfig(next);
                        void nativeUpdateVoiceDsp(next, voiceQuality());
                      }}
                    />
                  </div>

                  <div class="field-group">
                    <label>Chất lượng nén Opus</label>
                    <select
                      value={voiceQuality()}
                      onChange={(e) => {
                        const q = e.currentTarget.value as VoiceQualityPreset;
                        setVoiceQuality(q);
                        void nativeUpdateVoiceDsp(dspConfig(), q);
                      }}
                    >
                      <option value="low_bandwidth">Mạng yếu (16 kbps + FEC)</option>
                      <option value="balanced">Cân bằng (32 kbps + FEC)</option>
                      <option value="high_fidelity">Chất lượng cao (64 kbps)</option>
                    </select>
                  </div>
                </div>

                <div style={{ display: "flex", "flex-direction": "column", gap: "6px" }}>
                  <label style={{ display: "flex", gap: "8px", "align-items": "center" }}>
                    <input
                      type="checkbox"
                      checked={dspConfig().noise_suppression}
                      onChange={(e) => {
                        const next = {
                          ...dspConfig(),
                          noise_suppression: e.currentTarget.checked,
                        };
                        setDspConfig(next);
                        void nativeUpdateVoiceDsp(next, voiceQuality());
                      }}
                    />
                    Khử tiếng ồn nền AI (RNNoise 48 kHz)
                  </label>

                  <label style={{ display: "flex", gap: "8px", "align-items": "center" }}>
                    <input
                      type="checkbox"
                      checked={dspConfig().push_to_talk}
                      onChange={(e) => {
                        const next = {
                          ...dspConfig(),
                          push_to_talk: e.currentTarget.checked,
                        };
                        setDspConfig(next);
                        void nativeUpdateVoiceDsp(next, voiceQuality());
                      }}
                    />
                    Chế độ Push-to-Talk (Giữ phím V để nói)
                  </label>

                  <label style={{ display: "flex", gap: "8px", "align-items": "center" }}>
                    <input
                      type="checkbox"
                      checked={sfxEnabled()}
                      onChange={(e) => {
                        setSfxEnabled(e.currentTarget.checked);
                        void nativeSetSfxEnabled(e.currentTarget.checked);
                        if (e.currentTarget.checked) void nativePlaySfx("unmute");
                      }}
                    />
                    Hiệu ứng âm thanh giao diện (Vào/ra phòng, Tắt/bật mic, Chuông gọi — Tổng hợp 0 MB RAM)
                  </label>
                </div>

                <div
                  style={{
                    background: "var(--bg-tertiary)",
                    padding: "10px",
                    "border-radius": "var(--radius-md)",
                  }}
                >
                  <div
                    style={{
                      display: "flex",
                      "justify-content": "space-between",
                      "align-items": "center",
                      "margin-bottom": "6px",
                    }}
                  >
                    <span>
                      Kiểm tra Microphone (
                      {voiceTelemetry()?.mic_level_db.toFixed(1) ?? "-96.0"} dB)
                    </span>
                    <button
                      class={micTestRunning() ? "btn-danger" : "btn-accent"}
                      disabled={Boolean(activeVoiceChannelId())}
                      onClick={async () => {
                        if (micTestRunning()) {
                          await nativeStopVoiceSession();
                          setMicTestRunning(false);
                        } else {
                          await nativeStartMicTest(true);
                          setMicTestRunning(true);
                        }
                      }}
                    >
                      {micTestRunning() ? "Dừng nghe thử" : "Nghe thử Mic"}
                    </button>
                  </div>
                  <div class="meter-track">
                    <div
                      class="meter-fill"
                      style={{
                        width: `${Math.max(
                          0,
                          Math.min(
                            100,
                            ((voiceTelemetry()?.mic_level_db ?? -96) + 72) * 1.5
                          )
                        )}%`,
                      }}
                    />
                  </div>
                </div>
              </Show>

              <Show when={settingsTab() === "theme"}>
                <div style={{ display: "flex", gap: "8px", "flex-wrap": "wrap" }}>
                  <For each={BUILTIN_THEME_PRESETS}>
                    {(preset) => (
                      <button
                        class={
                          activeTheme().id === preset.id ? "btn-primary" : "btn-ghost"
                        }
                        onClick={async () => {
                          setActiveTheme(preset);
                          applyThemeTokensToDom(preset);
                          await nativeSaveThemePreset(preset);
                          setThemeJsonText(JSON.stringify(preset, null, 2));
                        }}
                      >
                        {preset.name}
                      </button>
                    )}
                  </For>
                </div>

                <div class="alert-info">
                  Tương phản WCAG 2.1: <strong>{contrastRatio().toFixed(2)}:1</strong>
                </div>

                <Show when={themeFeedback()}>
                  <div class="alert-error">{themeFeedback()}</div>
                </Show>

                <div class="field-group">
                  <label>Xuất / Nhập JSON Theme</label>
                  <textarea
                    rows={5}
                    value={themeJsonText()}
                    onInput={(e) => setThemeJsonText(e.currentTarget.value)}
                  />
                  <button
                    class="btn-primary"
                    onClick={async () => {
                      try {
                        const parsed = JSON.parse(themeJsonText()) as ThemePreset;
                        const err = validateThemePreset(parsed);
                        if (err) {
                          setThemeFeedback(err);
                          return;
                        }
                        setThemeFeedback(null);
                        setActiveTheme(parsed);
                        applyThemeTokensToDom(parsed);
                        await nativeSaveThemePreset(parsed);
                      } catch (e: any) {
                        setThemeFeedback(`JSON lỗi: ${e?.message ?? e}`);
                      }
                    }}
                  >
                    Áp dụng JSON Theme
                  </button>
                </div>
              </Show>

              <Show when={settingsTab() === "account"}>
                <div class="settings-grid">
                  <div class="field-group">
                    <label>Trạng thái trực tuyến</label>
                    <select
                      value={currentUser()!.status}
                      onChange={async (e) => {
                        const status = e.currentTarget.value as PresenceStatus;
                        api.sendWs({
                          op: "update_presence",
                          d: {
                            status,
                            custom_status: currentUser()?.custom_status ?? null,
                          },
                        });
                        setCurrentUser(await api.updateMe({ status_pref: status }));
                      }}
                    >
                      <option value="online">🟢 Trực tuyến</option>
                      <option value="idle">🌙 Vắng mặt</option>
                      <option value="dnd">⛔ Không làm phiền</option>
                    </select>
                  </div>

                  <div class="field-group">
                    <label>Trạng thái tùy chỉnh</label>
                    <input
                      type="text"
                      value={currentUser()?.custom_status ?? ""}
                      onChange={async (e) => {
                        const cs = e.currentTarget.value;
                        api.sendWs({
                          op: "update_presence",
                          d: { status: currentUser()!.status, custom_status: cs },
                        });
                        setCurrentUser(await api.updateMe({ custom_status: cs }));
                      }}
                    />
                  </div>
                </div>

                <label style={{ display: "flex", gap: "8px", "align-items": "center" }}>
                  <input
                    type="checkbox"
                    checked={autostartEnabled()}
                    onChange={async (e) => {
                      setAutostartEnabled(
                        await nativeSetAutostart(e.currentTarget.checked)
                      );
                    }}
                  />
                  Khởi động Oncord cùng Windows (chế độ siêu nhẹ dưới khay hệ thống)
                </label>

                <button class="btn-danger" onClick={() => void handleLogout()}>
                  Đăng xuất
                </button>
              </Show>

              <Show when={settingsTab() === "diagnostics"}>
                <Show when={memSnapshot()}>
                  {(m) => (
                    <div class="alert-info">
                      <strong>Bộ nhớ cây tiến trình thực tế:</strong> Core{" "}
                      {m().main_process_private_mb.toFixed(2)} MB + WebView2 (
                      {m().webview_children_count} tiến trình){" "}
                      {m().webview_private_mb.toFixed(2)} MB ={" "}
                      <strong>{m().total_private_mb.toFixed(2)} MB</strong>
                    </div>
                  )}
                </Show>

                <div style={{ display: "flex", gap: "8px", "align-items": "center" }}>
                  <button
                    class="btn-primary"
                    onClick={async () => {
                      setUpdateStatusMsg("Đang kiểm tra bản cập nhật trên Cloud...");
                      const msg = await nativeCheckAndInstallUpdate(
                        `${api.baseUrl}/api/v1/updates/latest.json`
                      );
                      setUpdateStatusMsg(msg);
                    }}
                  >
                    Kiểm tra bản cập nhật mới
                  </button>
                  <Show when={updateStatusMsg()}>
                    <span>{updateStatusMsg()}</span>
                  </Show>
                </div>

                <Show when={serverDiag()}>
                  <pre
                    style={{
                      background: "var(--bg-tertiary)",
                      padding: "10px",
                      "border-radius": "var(--radius-md)",
                      "font-size": "0.78rem",
                      "overflow-x": "auto",
                    }}
                  >
                    {JSON.stringify(serverDiag(), null, 2)}
                  </pre>
                </Show>
              </Show>
            </div>
          </div>
        </Show>
      </div>
    </Show>
  );
}
