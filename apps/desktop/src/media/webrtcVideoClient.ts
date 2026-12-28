import { MediaOptimizationMode } from "../types";

export interface ScreenShareOptions {
  resolution: "480p" | "720p" | "1080p" | "1440p" | "4k";
  fps: 15 | 30 | 60;
  includeSystemAudio: boolean;
  optimizationMode: MediaOptimizationMode;
}

export interface RemoteMediaTile {
  key: string;
  userId: string;
  source: "camera_video" | "screen_video" | "screen_audio";
  stream: MediaStream;
}

export interface PipelineMetricsSnapshot {
  captureSourceLabel: string;
  captureRes: string;
  captureFps: number;
  encodedRes: string;
  encodedFps: number;
  outboundKbps: number;
  encoderImpl: string;
  inboundStreams: Array<{
    trackId: string;
    decodedRes: string;
    decodedFps: number;
    decoderImpl: string;
  }>;
}

const RES_MAP: Record<
  ScreenShareOptions["resolution"],
  { width: number; height: number; maxBitrateBps: number }
> = {
  "480p": { width: 854, height: 480, maxBitrateBps: 1_200_000 },
  "720p": { width: 1280, height: 720, maxBitrateBps: 2_800_000 },
  "1080p": { width: 1920, height: 1080, maxBitrateBps: 6_000_000 },
  "1440p": { width: 2560, height: 1440, maxBitrateBps: 11_000_000 },
  "4k": { width: 3840, height: 2160, maxBitrateBps: 20_000_000 },
};

/**
 * Lazy-loaded WebRTC Video & High-Clarity Screen-Share SFU Client.
 * Only instantiated in Mode B when video/screen-share is active — consumes 0 MB RAM otherwise!
 */
export class WebrtcVideoSfuClient {
  private pc: RTCPeerConnection | null = null;
  private channelId: string;
  private localUserId: string;
  private iceServers: RTCIceServer[];
  private sendWs: (payload: unknown) => void;
  private onRemoteTilesChanged: (tiles: RemoteMediaTile[]) => void;

  private cameraStream: MediaStream | null = null;
  private screenStream: MediaStream | null = null;
  private remoteTiles = new Map<string, RemoteMediaTile>();
  private trackOwnerLookup = new Map<
    string,
    { userId: string; source: "camera_video" | "screen_video" | "screen_audio" }
  >();
  private prevBytesSent = 0;
  private prevStatsTs = 0;

  constructor(params: {
    channelId: string;
    localUserId: string;
    iceServers: RTCIceServer[];
    sendWs: (payload: unknown) => void;
    onRemoteTilesChanged: (tiles: RemoteMediaTile[]) => void;
  }) {
    this.channelId = params.channelId;
    this.localUserId = params.localUserId;
    this.iceServers = params.iceServers;
    this.sendWs = params.sendWs;
    this.onRemoteTilesChanged = params.onRemoteTilesChanged;
  }

  private ensurePeerConnection(): RTCPeerConnection {
    if (this.pc) return this.pc;

    const pc = new RTCPeerConnection({
      iceServers: this.iceServers,
      bundlePolicy: "max-bundle",
    });

    pc.onicecandidate = (ev) => {
      if (ev.candidate) {
        this.sendWs({
          op: "rtc_ice_candidate",
          d: {
            channel_id: this.channelId,
            plane: "video_webview",
            candidate: ev.candidate.candidate,
            sdp_mid: ev.candidate.sdpMid,
            sdp_mline_index: ev.candidate.sdpMLineIndex,
          },
        });
      }
    };

    pc.ontrack = (ev) => {
      const stream = ev.streams[0] ?? new MediaStream([ev.track]);
      const meta = this.trackOwnerLookup.get(ev.track.id) ?? this.parseStreamConvention(stream.id, ev.track.kind);
      const key = `${meta.userId}:${meta.source}:${ev.track.id}`;

      this.remoteTiles.set(key, {
        key,
        userId: meta.userId,
        source: meta.source,
        stream,
      });
      this.emitTiles();

      ev.track.onended = () => {
        this.remoteTiles.delete(key);
        this.emitTiles();
      };
    };

    this.pc = pc;
    return pc;
  }

  private parseStreamConvention(
    streamId: string,
    kind: string
  ): { userId: string; source: "camera_video" | "screen_video" | "screen_audio" } {
    if (streamId.includes("-scr-")) {
      const uid = streamId.split("-scr-")[1] ?? "remote";
      return {
        userId: uid,
        source: kind === "audio" ? "screen_audio" : "screen_video",
      };
    }
    if (streamId.includes("-cam-")) {
      const uid = streamId.split("-cam-")[1] ?? "remote";
      return { userId: uid, source: "camera_video" };
    }
    return {
      userId: "remote",
      source: kind === "audio" ? "screen_audio" : "camera_video",
    };
  }

  private emitTiles(): void {
    this.onRemoteTilesChanged(Array.from(this.remoteTiles.values()));
  }

  async connectViewerSession(): Promise<void> {
    const pc = this.ensurePeerConnection();
    await this.negotiateOffer(pc);
  }

  async enableCamera(
    deviceId?: string,
    resolution: "480p" | "720p" | "1080p" = "720p",
    onDisconnected?: () => void
  ): Promise<MediaStream> {
    this.disableCamera();
    const target = RES_MAP[resolution];
    const stream = await navigator.mediaDevices.getUserMedia({
      audio: false, // Mic voice is handled natively in Rust (`oncord-audio`) so it never duplicates or drops!
      video: {
        deviceId: deviceId && deviceId !== "default" ? { exact: deviceId } : undefined,
        width: { ideal: target.width },
        height: { ideal: target.height },
        frameRate: { ideal: 30, max: 30 },
      },
    });

    // Override stream ID metaphor via track contentHint
    const vTrack = stream.getVideoTracks()[0];
    if (vTrack) {
      if ("contentHint" in vTrack) {
        vTrack.contentHint = "motion";
      }
      vTrack.onended = () => {
        this.disableCamera();
        onDisconnected?.();
      };
    }

    this.cameraStream = stream;
    const pc = this.ensurePeerConnection();
    const sender = pc.addTrack(vTrack, stream);
    await this.tuneSenderParameters(sender, target.maxBitrateBps, 30, "balanced");
    await this.negotiateOffer(pc);
    return stream;
  }

  disableCamera(): void {
    if (!this.cameraStream) return;
    for (const track of this.cameraStream.getTracks()) {
      track.stop();
      if (this.pc) {
        const sender = this.pc.getSenders().find((s) => s.track === track);
        if (sender) this.pc.removeTrack(sender);
      }
    }
    this.cameraStream = null;
    if (this.pc) {
      void this.negotiateOffer(this.pc);
    }
  }

  async startScreenShare(
    opts: ScreenShareOptions,
    onStoppedByOs?: () => void
  ): Promise<{ stream: MediaStream; sourceLabel: string; hasSystemAudio: boolean }> {
    this.stopScreenShare();
    const spec = RES_MAP[opts.resolution];

    const displayConstraints: DisplayMediaStreamOptions = {
      video: {
        width: { ideal: spec.width, max: spec.width },
        height: { ideal: spec.height, max: spec.height },
        frameRate: { ideal: opts.fps, max: opts.fps },
      },
      audio: opts.includeSystemAudio
        ? ({
            echoCancellation: false,
            noiseSuppression: false,
            autoGainControl: false,
            systemAudio: "include",
          } as MediaTrackConstraints)
        : false,
    };

    const rawStream = await navigator.mediaDevices.getDisplayMedia(displayConstraints);
    this.screenStream = rawStream;

    const vTrack = rawStream.getVideoTracks()[0];
    if (!vTrack) {
      throw new Error("Không nhận được luồng hình ảnh từ nguồn chia sẻ màn hình.");
    }

    // Prioritize crisp text & code pixels when `text_and_detail` is selected!
    if ("contentHint" in vTrack) {
      vTrack.contentHint = opts.optimizationMode === "text_and_detail" ? "detail" : "motion";
    }

    vTrack.onended = () => {
      this.stopScreenShare();
      onStoppedByOs?.();
    };

    const pc = this.ensurePeerConnection();
    const degradation: RTCDegradationPreference =
      opts.optimizationMode === "text_and_detail"
        ? "maintain-resolution"
        : opts.optimizationMode === "resource_saver"
        ? "maintain-framerate"
        : "balanced";

    const bitrateBudget =
      opts.optimizationMode === "resource_saver"
        ? Math.floor(spec.maxBitrateBps * 0.55)
        : spec.maxBitrateBps;

    const vSender = pc.addTrack(vTrack, rawStream);
    await this.tuneSenderParameters(vSender, bitrateBudget, opts.fps, degradation);

    const aTrack = rawStream.getAudioTracks()[0];
    if (aTrack) {
      pc.addTrack(aTrack, rawStream);
    }

    await this.negotiateOffer(pc);
    return {
      stream: rawStream,
      sourceLabel: vTrack.label || "Màn hình / Cửa sổ đang chia sẻ",
      hasSystemAudio: Boolean(aTrack),
    };
  }

  stopScreenShare(): void {
    if (!this.screenStream) return;
    for (const track of this.screenStream.getTracks()) {
      track.stop();
      if (this.pc) {
        const sender = this.pc.getSenders().find((s) => s.track === track);
        if (sender) this.pc.removeTrack(sender);
      }
    }
    this.screenStream = null;
    if (this.pc) {
      void this.negotiateOffer(this.pc);
    }
  }

  private async tuneSenderParameters(
    sender: RTCRtpSender,
    maxBitrate: number,
    maxFramerate: number,
    degradationPreference: RTCDegradationPreference
  ): Promise<void> {
    try {
      const params = sender.getParameters();
      if (!params.encodings || params.encodings.length === 0) {
        params.encodings = [{}];
      }
      params.encodings[0].maxBitrate = maxBitrate;
      params.encodings[0].maxFramerate = maxFramerate;
      (params as RTCRtpSendParameters & { degradationPreference?: RTCDegradationPreference }).degradationPreference =
        degradationPreference;
      await sender.setParameters(params);
    } catch {
      // Browser/WebView implementation may ignore unsupported optional encoding knobs cleanly
    }
  }

  private async negotiateOffer(pc: RTCPeerConnection): Promise<void> {
    const offer = await pc.createOffer();
    await pc.setLocalDescription(offer);
    if (offer.sdp) {
      this.sendWs({
        op: "rtc_offer",
        d: {
          channel_id: this.channelId,
          plane: "video_webview",
          sdp: offer.sdp,
        },
      });
    }
  }

  async handleServerAnswer(sdp: string): Promise<void> {
    if (!this.pc) return;
    await this.pc.setRemoteDescription({ type: "answer", sdp });
  }

  async handleServerRenegotiateOffer(
    sdp: string,
    trackOwners: Array<{
      stream_id: string;
      track_id: string;
      user_id: string;
      source: "camera_video" | "screen_video" | "screen_audio" | "mic_audio";
    }>
  ): Promise<void> {
    for (const m of trackOwners) {
      if (m.source !== "mic_audio") {
        this.trackOwnerLookup.set(m.track_id, {
          userId: m.user_id,
          source: m.source,
        });
      }
    }
    const pc = this.ensurePeerConnection();
    await pc.setRemoteDescription({ type: "offer", sdp });
    const answer = await pc.createAnswer();
    await pc.setLocalDescription(answer);
    if (answer.sdp) {
      this.sendWs({
        op: "rtc_answer",
        d: {
          channel_id: this.channelId,
          plane: "video_webview",
          sdp: answer.sdp,
        },
      });
    }
  }

  async handleServerIceCandidate(
    candidate: string,
    sdpMid?: string | null,
    sdpMLineIndex?: number | null
  ): Promise<void> {
    if (!this.pc) return;
    await this.pc.addIceCandidate({
      candidate,
      sdpMid: sdpMid ?? undefined,
      sdpMLineIndex: sdpMLineIndex ?? undefined,
    });
  }

  /**
   * Collects real WebRTC pipeline diagnostics separating:
   * 1) Source screen/camera capture settings
   * 2) Actual encoded resolution/FPS/bitrate/hardware encoder
   * 3) Actual received & decoded resolution/FPS on viewers
   */
  async collectPipelineMetrics(): Promise<PipelineMetricsSnapshot | null> {
    if (!this.pc) return null;
    const activeTrack =
      this.screenStream?.getVideoTracks()[0] ?? this.cameraStream?.getVideoTracks()[0];
    const settings = activeTrack?.getSettings();
    const captureRes =
      settings?.width && settings?.height ? `${settings.width}x${settings.height}` : "—";
    const captureFps = Math.round(settings?.frameRate ?? 0);

    let encodedRes = "—";
    let encodedFps = 0;
    let encoderImpl = "—";
    let outboundKbps = 0;
    const inboundStreams: PipelineMetricsSnapshot["inboundStreams"] = [];

    const stats = await this.pc.getStats();
    stats.forEach((report) => {
      if (report.type === "outbound-rtp" && report.kind === "video") {
        if (report.frameWidth && report.frameHeight) {
          encodedRes = `${report.frameWidth}x${report.frameHeight}`;
        }
        encodedFps = Math.round(report.framesPerSecond ?? 0);
        encoderImpl = report.encoderImplementation ?? "WebRTC";
        const now = report.timestamp ?? performance.now();
        const bytes = report.bytesSent ?? 0;
        if (this.prevStatsTs > 0 && now > this.prevStatsTs && bytes >= this.prevBytesSent) {
          outboundKbps = Math.round(((bytes - this.prevBytesSent) * 8) / (now - this.prevStatsTs));
        }
        this.prevBytesSent = bytes;
        this.prevStatsTs = now;
      } else if (report.type === "inbound-rtp" && report.kind === "video") {
        inboundStreams.push({
          trackId: report.trackIdentifier ?? report.id,
          decodedRes:
            report.frameWidth && report.frameHeight
              ? `${report.frameWidth}x${report.frameHeight}`
              : "Đang tạm dừng",
          decodedFps: Math.round(report.framesPerSecond ?? 0),
          decoderImpl: report.decoderImplementation ?? "WebRTC",
        });
      }
    });

    return {
      captureSourceLabel: activeTrack?.label || "Chưa phát hình",
      captureRes,
      captureFps,
      encodedRes,
      encodedFps,
      outboundKbps,
      encoderImpl,
      inboundStreams,
    };
  }

  destroy(): void {
    this.disableCamera();
    this.stopScreenShare();
    this.remoteTiles.clear();
    this.trackOwnerLookup.clear();
    if (this.pc) {
      this.pc.close();
      this.pc = null;
    }
    this.emitTiles();
  }
}
