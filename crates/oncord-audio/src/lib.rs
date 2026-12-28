pub mod dsp;
pub mod opus_ffi;
pub mod transport;

use crate::dsp::{compute_rms, AudioDspConfig, VoiceDspPipeline};
use crate::opus_ffi::{SafeOpusEncoder, FRAME_SAMPLES, SAMPLE_RATE};
use crate::transport::{
    decrypt_voice_packet, encrypt_voice_packet, SpeakerJitterDecoder, VoicePacketHeader,
    PKT_AUDIO_OPUS, PKT_PING, PKT_PONG,
};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use oncord_protocol::{ConnectionQualityStats, VoiceQualityPreset};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::net::UdpSocket;
use tokio::sync::watch;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioDeviceInventory {
    pub inputs: Vec<AudioDeviceInfo>,
    pub outputs: Vec<AudioDeviceInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveVoiceTelemetry {
    pub connected: bool,
    pub channel_id: Option<String>,
    pub muted: bool,
    pub deafened: bool,
    pub speaking: bool,
    pub mic_level_db: f32,
    pub vad_probability: f32,
    pub stats: ConnectionQualityStats,
}

impl Default for LiveVoiceTelemetry {
    fn default() -> Self {
        Self {
            connected: false,
            channel_id: None,
            muted: false,
            deafened: false,
            speaking: false,
            mic_level_db: -96.0,
            vad_probability: 0.0,
            stats: ConnectionQualityStats {
                rtt_ms: 0.0,
                jitter_ms: 0.0,
                packet_loss_pct: 0.0,
                audio_bitrate_kbps: 0.0,
                video_bitrate_kbps: 0.0,
                candidate_type: "udp_direct".into(),
            },
        }
    }
}

/// Enumerates real OS WASAPI audio input and output devices (including OS Default sentinel).
pub fn list_audio_devices() -> AudioDeviceInventory {
    let host = cpal::default_host();
    let default_in_name = host.default_input_device().and_then(|d| d.name().ok());
    let default_out_name = host.default_output_device().and_then(|d| d.name().ok());

    let mut inputs = vec![AudioDeviceInfo {
        id: "default".into(),
        name: match &default_in_name {
            Some(n) => format!("Mặc định hệ thống ({n})"),
            None => "Mặc định hệ thống".into(),
        },
        is_default: true,
    }];
    if let Ok(devs) = host.input_devices() {
        for dev in devs {
            if let Ok(name) = dev.name() {
                inputs.push(AudioDeviceInfo {
                    is_default: default_in_name.as_deref() == Some(name.as_str()),
                    id: name.clone(),
                    name,
                });
            }
        }
    }

    let mut outputs = vec![AudioDeviceInfo {
        id: "default".into(),
        name: match &default_out_name {
            Some(n) => format!("Mặc định hệ thống ({n})"),
            None => "Mặc định hệ thống".into(),
        },
        is_default: true,
    }];
    if let Ok(devs) = host.output_devices() {
        for dev in devs {
            if let Ok(name) = dev.name() {
                outputs.push(AudioDeviceInfo {
                    is_default: default_out_name.as_deref() == Some(name.as_str()),
                    id: name.clone(),
                    name,
                });
            }
        }
    }

    AudioDeviceInventory { inputs, outputs }
}

struct SharedAudioState {
    dsp_config: AudioDspConfig,
    quality_preset: VoiceQualityPreset,
    input_device_id: String,
    output_device_id: String,
    capture_fifo: VecDeque<f32>,
    playback_fifo: VecDeque<f32>,
    speakers: HashMap<u32, SpeakerJitterDecoder>,
    far_end_rms: f32,
    telemetry: LiveVoiceTelemetry,
}

/// Persistent Native Voice Engine living inside `oncord.exe`.
/// Operates independently of WebView2 so closing the UI in Mode A (< 100 MB RAM) never interrupts calls!
pub struct NativeVoiceEngine {
    inner: Arc<Mutex<SharedAudioState>>,
    muted: Arc<AtomicBool>,
    deafened: Arc<AtomicBool>,
    ptt_pressed: Arc<AtomicBool>,
    sfx_enabled: Arc<AtomicBool>,
    mic_test_active: Arc<AtomicBool>,
    last_pong_rtt_us: Arc<AtomicU64>,
    stop_tx: Mutex<Option<watch::Sender<bool>>>,
}

impl NativeVoiceEngine {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(SharedAudioState {
                dsp_config: AudioDspConfig::default(),
                quality_preset: VoiceQualityPreset::Balanced,
                input_device_id: "default".into(),
                output_device_id: "default".into(),
                capture_fifo: VecDeque::with_capacity(FRAME_SAMPLES * 8),
                playback_fifo: VecDeque::with_capacity(FRAME_SAMPLES * 8),
                speakers: HashMap::new(),
                far_end_rms: 0.0,
                telemetry: LiveVoiceTelemetry::default(),
            })),
            muted: Arc::new(AtomicBool::new(false)),
            deafened: Arc::new(AtomicBool::new(false)),
            ptt_pressed: Arc::new(AtomicBool::new(false)),
            sfx_enabled: Arc::new(AtomicBool::new(true)),
            mic_test_active: Arc::new(AtomicBool::new(false)),
            last_pong_rtt_us: Arc::new(AtomicU64::new(0)),
            stop_tx: Mutex::new(None),
        }
    }

    pub fn set_sfx_enabled(&self, enabled: bool) {
        self.sfx_enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn set_muted(&self, mute: bool) -> bool {
        self.muted.store(mute, Ordering::Relaxed);
        self.inner.lock().telemetry.muted = mute;
        mute
    }

    pub fn toggle_mute(&self) -> bool {
        let next = !self.muted.load(Ordering::Relaxed);
        self.set_muted(next)
    }

    pub fn set_deafened(&self, deaf: bool) -> bool {
        self.deafened.store(deaf, Ordering::Relaxed);
        let mut guard = self.inner.lock();
        guard.telemetry.deafened = deaf;
        if deaf {
            guard.playback_fifo.clear();
        }
        deaf
    }

    pub fn set_ptt_pressed(&self, pressed: bool) {
        self.ptt_pressed.store(pressed, Ordering::Relaxed);
    }

    pub fn update_dsp_config(&self, cfg: AudioDspConfig, preset: VoiceQualityPreset) {
        let mut guard = self.inner.lock();
        guard.dsp_config = cfg;
        guard.quality_preset = preset;
    }

    pub fn select_devices(&self, input_id: String, output_id: String) {
        let mut guard = self.inner.lock();
        guard.input_device_id = input_id;
        guard.output_device_id = output_id;
    }

    pub fn telemetry(&self) -> LiveVoiceTelemetry {
        self.inner.lock().telemetry.clone()
    }

    /// Runs a pre-join local microphone check (captures mic -> RNNoise/AGC -> measures dB & optional sidetone).
    pub fn start_mic_test(&self, loopback_sidetone: bool) -> Result<(), String> {
        self.stop_session();
        self.mic_test_active.store(true, Ordering::Relaxed);
        let (tx, rx) = watch::channel(false);
        *self.stop_tx.lock() = Some(tx);

        let state = Arc::clone(&self.inner);
        let muted = Arc::clone(&self.muted);
        let ptt = Arc::clone(&self.ptt_pressed);
        let mic_test_flag = Arc::clone(&self.mic_test_active);

        std::thread::Builder::new()
            .name("oncord-mic-test".into())
            .spawn(move || {
                let _streams = spawn_wasapi_streams(&state, loopback_sidetone);
                let mut dsp = VoiceDspPipeline::new();
                let mut frame = [0.0f32; FRAME_SAMPLES];
                while !*rx.borrow() {
                    std::thread::sleep(Duration::from_millis(10));
                    loop {
                        let cfg = {
                            let mut g = state.lock();
                            if g.capture_fifo.len() < FRAME_SAMPLES {
                                break;
                            }
                            for s in frame.iter_mut() {
                                *s = g.capture_fifo.pop_front().unwrap_or(0.0);
                            }
                            g.dsp_config.clone()
                        };
                        let (speaking, db, vad) = dsp.process_capture_20ms(
                            &mut frame,
                            &cfg,
                            ptt.load(Ordering::Relaxed),
                            muted.load(Ordering::Relaxed),
                            0.0,
                        );
                        let mut g = state.lock();
                        g.telemetry.mic_level_db = db;
                        g.telemetry.vad_probability = vad;
                        g.telemetry.speaking = speaking;
                        if loopback_sidetone && speaking && g.playback_fifo.len() < FRAME_SAMPLES * 6 {
                            let gain = g.dsp_config.output_gain;
                            for s in &frame {
                                g.playback_fifo.push_back((*s * gain).clamp(-1.0, 1.0));
                            }
                        }
                    }
                }
                mic_test_flag.store(false, Ordering::Relaxed);
            })
            .map_err(|e| format!("Không thể mở luồng kiểm tra mic: {e}"))?;

        Ok(())
    }

    /// Starts an active encrypted UDP voice session with the Oncord Voice SFU.
    pub fn start_voice_session(
        &self,
        channel_id: String,
        sfu_udp_addr: SocketAddr,
        ssrc: u32,
        session_key: [u8; 32],
    ) -> Result<(), String> {
        self.stop_session();
        let (tx, mut rx) = watch::channel(false);
        *self.stop_tx.lock() = Some(tx);

        {
            let mut g = self.inner.lock();
            g.capture_fifo.clear();
            g.playback_fifo.clear();
            g.speakers.clear();
            g.telemetry.connected = true;
            g.telemetry.channel_id = Some(channel_id);
        }

        let state_audio = Arc::clone(&self.inner);
        let rx_audio = rx.clone();
        // Dedicated OS audio thread managing `cpal` WASAPI streams (with automatic hot-swap recovery if unplugged!)
        std::thread::Builder::new()
            .name("oncord-wasapi-io".into())
            .spawn(move || {
                let mut active_devs = {
                    let g = state_audio.lock();
                    (g.input_device_id.clone(), g.output_device_id.clone())
                };
                let mut streams = spawn_wasapi_streams(&state_audio, true);
                while !*rx_audio.borrow() {
                    std::thread::sleep(Duration::from_millis(250));
                    let desired = {
                        let g = state_audio.lock();
                        (g.input_device_id.clone(), g.output_device_id.clone())
                    };
                    if desired != active_devs || streams.need_reopen.load(Ordering::Relaxed) {
                        active_devs = desired;
                        drop(streams);
                        streams = spawn_wasapi_streams(&state_audio, true);
                    }
                }
            })
            .map_err(|e| format!("Không thể khởi tạo luồng âm thanh WASAPI: {e}"))?;

        let state_net = Arc::clone(&self.inner);
        let muted = Arc::clone(&self.muted);
        let deafened = Arc::clone(&self.deafened);
        let ptt = Arc::clone(&self.ptt_pressed);
        let rtt_atomic = Arc::clone(&self.last_pong_rtt_us);

        tokio::spawn(async move {
            let bind_addr: SocketAddr = if sfu_udp_addr.is_ipv6() {
                "[::]:0".parse().unwrap()
            } else {
                "0.0.0.0:0".parse().unwrap()
            };
            let sock = match UdpSocket::bind(bind_addr).await {
                Ok(s) => Arc::new(s),
                Err(e) => {
                    tracing::error!("Không thể mở socket UDP thoại: {e}");
                    state_net.lock().telemetry.connected = false;
                    return;
                }
            };

            // Receive task (decrypts incoming speakers & feeds bounded jitter buffers)
            let sock_rx = Arc::clone(&sock);
            let state_rx = Arc::clone(&state_net);
            let rtt_rx = Arc::clone(&rtt_atomic);
            let mut stop_rx = rx.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 1500];
                loop {
                    tokio::select! {
                        _ = stop_rx.changed() => break,
                        res = sock_rx.recv_from(&mut buf) => {
                            if let Ok((len, _addr)) = res {
                                if let Ok((hdr, payload)) = decrypt_voice_packet(&session_key, &buf[..len]) {
                                    match hdr.pkt_type {
                                        PKT_AUDIO_OPUS if hdr.ssrc != ssrc => {
                                            let mut g = state_rx.lock();
                                            if let Ok(dec) = match g.speakers.entry(hdr.ssrc) {
                                                std::collections::hash_map::Entry::Occupied(o) => Ok(o.into_mut()),
                                                std::collections::hash_map::Entry::Vacant(v) => {
                                                    SpeakerJitterDecoder::new().map(|d| v.insert(d))
                                                }
                                            } {
                                                dec.push_packet(hdr.seq, payload);
                                            }
                                        }
                                        PKT_PONG if payload.len() >= 8 => {
                                            let sent_us = u64::from_be_bytes(payload[..8].try_into().unwrap_or([0; 8]));
                                            let now_us = now_micros();
                                            if now_us >= sent_us {
                                                rtt_rx.store(now_us - sent_us, Ordering::Relaxed);
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                        }
                    }
                }
            });

            // 20 ms deterministic DSP + Opus Encode + Playback Mix + Telemetry loop
            let mut ticker = tokio::time::interval(Duration::from_millis(20));
            let mut dsp = VoiceDspPipeline::new();
            let mut active_preset = state_net.lock().quality_preset;
            let mut encoder = match SafeOpusEncoder::new(active_preset) {
                Ok(e) => e,
                Err(e) => {
                    tracing::error!("Lỗi khởi tạo Opus encoder: {e}");
                    return;
                }
            };

            let mut seq: u32 = 1;
            let mut timestamp: u32 = 0;
            let mut capture_frame = [0.0f32; FRAME_SAMPLES];
            let mut mix_frame = [0.0f32; FRAME_SAMPLES];
            let mut speaker_tmp = [0.0f32; FRAME_SAMPLES];
            let mut opus_out = [0u8; 600];
            let mut bytes_tx_window: u64 = 0;
            let mut last_stats_tick = Instant::now();

            // Immediate hole-punch ping so SFU learns our NAT UDP mapping right away
            let init_ping = VoicePacketHeader {
                pkt_type: PKT_PING,
                flags: 0,
                ssrc,
                seq: 0,
                timestamp: 0,
            };
            if let Ok(pkt) = encrypt_voice_packet(&session_key, &init_ping, &now_micros().to_be_bytes()) {
                let _ = sock.send_to(&pkt, sfu_udp_addr).await;
            }

            loop {
                tokio::select! {
                    _ = rx.changed() => break,
                    _ = ticker.tick() => {
                        timestamp = timestamp.wrapping_add(FRAME_SAMPLES as u32);

                        // 1. Mix all active remote speakers (20 ms slice) into playback FIFO
                        let mut active_speakers = 0usize;
                        let mut total_rx = 0u64;
                        let mut total_lost = 0u64;
                        {
                            let mut g = state_net.lock();
                            if g.quality_preset != active_preset {
                                active_preset = g.quality_preset;
                                let _ = encoder.apply_preset(active_preset);
                            }
                            mix_frame.fill(0.0);
                            for dec in g.speakers.values_mut() {
                                if dec.pop_20ms_pcm(&mut speaker_tmp) {
                                    active_speakers += 1;
                                    for (m, s) in mix_frame.iter_mut().zip(speaker_tmp.iter()) {
                                        *m += *s;
                                    }
                                }
                                total_rx += dec.packets_received;
                                total_lost += dec.packets_lost;
                            }

                            let out_gain = g.dsp_config.output_gain;
                            if active_speakers > 0 && !deafened.load(Ordering::Relaxed) {
                                for s in mix_frame.iter_mut() {
                                    *s = (*s * out_gain).clamp(-1.0, 1.0);
                                }
                                g.far_end_rms = compute_rms(&mix_frame);
                                if g.playback_fifo.len() < FRAME_SAMPLES * 8 {
                                    g.playback_fifo.extend(mix_frame.iter().copied());
                                }
                            } else {
                                g.far_end_rms *= 0.8;
                            }
                        }

                        // 2. Process local microphone capture frame (if 960 samples ready)
                        let maybe_capture = {
                            let mut g = state_net.lock();
                            if g.capture_fifo.len() >= FRAME_SAMPLES {
                                for s in capture_frame.iter_mut() {
                                    *s = g.capture_fifo.pop_front().unwrap_or(0.0);
                                }
                                Some((g.dsp_config.clone(), g.far_end_rms))
                            } else {
                                None
                            }
                        };

                        if let Some((cfg, far_rms)) = maybe_capture {
                            let (should_tx, db, vad) = dsp.process_capture_20ms(
                                &mut capture_frame,
                                &cfg,
                                ptt.load(Ordering::Relaxed),
                                muted.load(Ordering::Relaxed),
                                far_rms,
                            );
                            {
                                let mut g = state_net.lock();
                                g.telemetry.mic_level_db = db;
                                g.telemetry.vad_probability = vad;
                                g.telemetry.speaking = should_tx;
                            }

                            if should_tx {
                                if let Ok(opus_len) = encoder.encode_20ms(&capture_frame, &mut opus_out) {
                                    if opus_len > 2 { // > 2 bytes = non-DTX active speech frame
                                        seq = seq.wrapping_add(1);
                                        let hdr = VoicePacketHeader {
                                            pkt_type: PKT_AUDIO_OPUS,
                                            flags: 0x03, // speaking + FEC enabled
                                            ssrc,
                                            seq,
                                            timestamp,
                                        };
                                        if let Ok(datagram) = encrypt_voice_packet(&session_key, &hdr, &opus_out[..opus_len]) {
                                            bytes_tx_window += datagram.len() as u64;
                                            let _ = sock.send_to(&datagram, sfu_udp_addr).await;
                                        }
                                    }
                                }
                            }
                        }

                        // 3. Every 1.0s: send encrypted UDP keepalive/RTT ping & update connection quality stats
                        let elapsed = last_stats_tick.elapsed();
                        if elapsed >= Duration::from_secs(1) {
                            seq = seq.wrapping_add(1);
                            let ping_hdr = VoicePacketHeader {
                                pkt_type: PKT_PING,
                                flags: 0,
                                ssrc,
                                seq,
                                timestamp,
                            };
                            if let Ok(pkt) = encrypt_voice_packet(&session_key, &ping_hdr, &now_micros().to_be_bytes()) {
                                let _ = sock.send_to(&pkt, sfu_udp_addr).await;
                            }

                            let secs = elapsed.as_secs_f32().max(0.1);
                            let kbps = (bytes_tx_window as f32 * 8.0 / 1000.0) / secs;
                            bytes_tx_window = 0;
                            last_stats_tick = Instant::now();

                            let rtt_ms = rtt_atomic.load(Ordering::Relaxed) as f32 / 1000.0;
                            let loss_pct = if total_rx + total_lost > 0 {
                                (total_lost as f32 / (total_rx + total_lost) as f32) * 100.0
                            } else {
                                0.0
                            };

                            let mut g = state_net.lock();
                            g.telemetry.stats.rtt_ms = rtt_ms;
                            g.telemetry.stats.packet_loss_pct = loss_pct;
                            g.telemetry.stats.audio_bitrate_kbps = kbps;
                        }
                    }
                }
            }

            let mut g = state_net.lock();
            g.telemetry.connected = false;
            g.telemetry.channel_id = None;
            g.telemetry.speaking = false;
            g.speakers.clear();
            g.capture_fifo.clear();
            g.playback_fifo.clear();
        });

        Ok(())
    }

    pub fn stop_session(&self) {
        if let Some(tx) = self.stop_tx.lock().take() {
            let _ = tx.send(true);
        }
        let mut g = self.inner.lock();
        g.telemetry.connected = false;
        g.telemetry.channel_id = None;
        g.telemetry.speaking = false;
        g.speakers.clear();
        g.capture_fifo.clear();
        g.playback_fifo.clear();
    }

    /// Feeds an incoming 20 ms Opus packet received over Iroh P2P directly into that speaker's adaptive jitter buffer.
    pub fn push_remote_p2p_opus(&self, ssrc: u32, seq: u32, opus_payload: Vec<u8>) {
        if self.deafened.load(Ordering::Relaxed) {
            return;
        }
        let mut g = self.inner.lock();
        if let Ok(dec) = match g.speakers.entry(ssrc) {
            std::collections::hash_map::Entry::Occupied(o) => Ok(o.into_mut()),
            std::collections::hash_map::Entry::Vacant(v) => {
                SpeakerJitterDecoder::new().map(|d| v.insert(d))
            }
        } {
            dec.push_packet(seq, opus_payload);
        }
    }

    /// Starts a zero-Radmin P2P Voice Session over Iroh QUIC:
    /// WASAPI Capture -> 48kHz Neural RNNoise + VAD + AGC -> Opus 1.6.1 -> `on_opus_packet` callback!
    pub fn start_p2p_voice_session(
        &self,
        channel_id: String,
        local_ssrc: u32,
        on_opus_packet: Arc<dyn Fn(u32, u32, &[u8]) + Send + Sync>,
    ) -> Result<(), String> {
        self.stop_session();
        let (tx, rx) = watch::channel(false);
        *self.stop_tx.lock() = Some(tx);

        {
            let mut g = self.inner.lock();
            g.capture_fifo.clear();
            g.playback_fifo.clear();
            g.speakers.clear();
            g.telemetry.connected = true;
            g.telemetry.channel_id = Some(channel_id);
            g.telemetry.stats.candidate_type = "iroh_p2p_quic".into();
        }

        let state_audio = Arc::clone(&self.inner);
        let rx_audio = rx.clone();
        std::thread::Builder::new()
            .name("oncord-wasapi-p2p".into())
            .spawn(move || {
                let mut active_devs = {
                    let g = state_audio.lock();
                    (g.input_device_id.clone(), g.output_device_id.clone())
                };
                let mut streams = spawn_wasapi_streams(&state_audio, true);
                while !*rx_audio.borrow() {
                    std::thread::sleep(Duration::from_millis(250));
                    let desired = {
                        let g = state_audio.lock();
                        (g.input_device_id.clone(), g.output_device_id.clone())
                    };
                    if desired != active_devs || streams.need_reopen.load(Ordering::Relaxed) {
                        active_devs = desired;
                        drop(streams);
                        streams = spawn_wasapi_streams(&state_audio, true);
                    }
                }
            })
            .map_err(|e| format!("Không thể mở luồng âm thanh WASAPI: {e}"))?;

        self.play_ui_sfx("join");

        let state_net = Arc::clone(&self.inner);
        let muted = Arc::clone(&self.muted);
        let deafened = Arc::clone(&self.deafened);
        let ptt = Arc::clone(&self.ptt_pressed);

        std::thread::Builder::new()
            .name("oncord-dsp-p2p".into())
            .spawn(move || {
                let mut dsp = VoiceDspPipeline::new();
                let mut active_preset = state_net.lock().quality_preset;
                let Ok(mut encoder) = SafeOpusEncoder::new(active_preset) else {
                    return;
                };

                let mut seq: u32 = 1;
                let mut capture_frame = [0.0f32; FRAME_SAMPLES];
                let mut mix_frame = [0.0f32; FRAME_SAMPLES];
                let mut speaker_tmp = [0.0f32; FRAME_SAMPLES];
                let mut opus_out = [0u8; 600];
                let mut bytes_tx_window: u64 = 0;
                let mut last_stats_tick = Instant::now();
                let mut next_tick = Instant::now();

                while !*rx.borrow() {
                    next_tick += Duration::from_millis(20);
                    let now = Instant::now();
                    if next_tick > now {
                        std::thread::sleep(next_tick - now);
                    } else {
                        next_tick = now;
                    }
                    if *rx.borrow() {
                        break;
                    }

                    let mut active_speakers = 0usize;
                    let mut total_rx = 0u64;
                    let mut total_lost = 0u64;
                    {
                        let mut g = state_net.lock();
                        if g.quality_preset != active_preset {
                            active_preset = g.quality_preset;
                            let _ = encoder.apply_preset(active_preset);
                        }
                        mix_frame.fill(0.0);
                        for (peer_ssrc, dec) in g.speakers.iter_mut() {
                            if *peer_ssrc == local_ssrc {
                                continue;
                            }
                            if dec.pop_20ms_pcm(&mut speaker_tmp) {
                                active_speakers += 1;
                                for (m, s) in mix_frame.iter_mut().zip(speaker_tmp.iter()) {
                                    *m += *s;
                                }
                            }
                            total_rx += dec.packets_received;
                            total_lost += dec.packets_lost;
                        }

                        let out_gain = g.dsp_config.output_gain;
                        if active_speakers > 0 && !deafened.load(Ordering::Relaxed) {
                            for s in mix_frame.iter_mut() {
                                *s = (*s * out_gain).clamp(-1.0, 1.0);
                            }
                            g.far_end_rms = compute_rms(&mix_frame);
                            if g.playback_fifo.len() < FRAME_SAMPLES * 8 {
                                g.playback_fifo.extend(mix_frame.iter().copied());
                            }
                        } else {
                            g.far_end_rms *= 0.8;
                        }
                    }

                    let maybe_capture = {
                        let mut g = state_net.lock();
                        if g.capture_fifo.len() >= FRAME_SAMPLES {
                            for s in capture_frame.iter_mut() {
                                *s = g.capture_fifo.pop_front().unwrap_or(0.0);
                            }
                            Some((g.dsp_config.clone(), g.far_end_rms))
                        } else {
                            None
                        }
                    };

                    if let Some((cfg, far_rms)) = maybe_capture {
                        let (should_tx, db, vad) = dsp.process_capture_20ms(
                            &mut capture_frame,
                            &cfg,
                            ptt.load(Ordering::Relaxed),
                            muted.load(Ordering::Relaxed),
                            far_rms,
                        );
                        {
                            let mut g = state_net.lock();
                            g.telemetry.mic_level_db = db;
                            g.telemetry.vad_probability = vad;
                            g.telemetry.speaking = should_tx;
                        }

                        if should_tx {
                            if let Ok(opus_len) = encoder.encode_20ms(&capture_frame, &mut opus_out)
                            {
                                if opus_len > 2 {
                                    seq = seq.wrapping_add(1);
                                    bytes_tx_window += (opus_len + 9) as u64;
                                    on_opus_packet(local_ssrc, seq, &opus_out[..opus_len]);
                                }
                            }
                        }
                    }

                    let elapsed = last_stats_tick.elapsed();
                    if elapsed >= Duration::from_secs(1) {
                        let secs = elapsed.as_secs_f32().max(0.1);
                        let kbps = (bytes_tx_window as f32 * 8.0 / 1000.0) / secs;
                        bytes_tx_window = 0;
                        last_stats_tick = Instant::now();
                        let loss_pct = if total_rx + total_lost > 0 {
                            (total_lost as f32 / (total_rx + total_lost) as f32) * 100.0
                        } else {
                            0.0
                        };
                        let mut g = state_net.lock();
                        g.telemetry.stats.packet_loss_pct = loss_pct;
                        g.telemetry.stats.audio_bitrate_kbps = kbps;
                    }
                }
            })
            .map_err(|e| format!("Không thể khởi tạo luồng xử lý thoại P2P: {e}"))?;

        Ok(())
    }

    /// Zero-RAM mathematical acoustic sound effects (0 KB disk assets, 0 MB resident memory!).
    /// Works even in Mode A (< 100 MB RAM) when WebView2 is completely destroyed!
    pub fn play_ui_sfx(&self, kind: &str) {
        if !self.sfx_enabled.load(Ordering::Relaxed) || self.deafened.load(Ordering::Relaxed) {
            return;
        }
        let notes: &[(f32, f32)] = match kind {
            "join" => &[(523.25, 0.065), (659.25, 0.085)],      // C5 -> E5 bright join chime
            "leave" => &[(587.33, 0.065), (440.00, 0.090)],     // D5 -> A4 warm leave chime
            "mute" => &[(493.88, 0.050), (369.99, 0.065)],      // B4 -> F#4 mute
            "unmute" => &[(369.99, 0.050), (554.37, 0.065)],    // F#4 -> C#5 unmute
            "ring" => &[(659.25, 0.090), (783.99, 0.110)],      // E5 -> G5 call ring
            _ => &[(783.99, 0.055)],                            // G5 subtle message ping
        };

        let mut samples = Vec::with_capacity(9600);
        for &(freq, dur_s) in notes {
            let n = (dur_s * SAMPLE_RATE as f32) as usize;
            for i in 0..n {
                let t = i as f32 / SAMPLE_RATE as f32;
                let env = (1.0 - (i as f32 / n as f32)).powf(1.6) * (i.min(180) as f32 / 180.0);
                let wave = (2.0 * std::f32::consts::PI * freq * t).sin() * 0.14 * env;
                samples.push(wave);
            }
        }

        let is_connected = {
            let mut g = self.inner.lock();
            if g.telemetry.connected && g.playback_fifo.len() < FRAME_SAMPLES * 8 {
                let gain = g.dsp_config.output_gain;
                for s in &samples {
                    g.playback_fifo.push_back((*s * gain).clamp(-1.0, 1.0));
                }
                true
            } else {
                false
            }
        };

        if !is_connected {
            // Play brief one-shot WASAPI stream and drop immediately after 220ms so 0 RAM lingers
            std::thread::spawn(move || {
                let host = cpal::default_host();
                let Some(dev) = host.default_output_device() else {
                    return;
                };
                let Ok(sup) = dev.default_output_config() else {
                    return;
                };
                let out_rate = sup.sample_rate().0;
                let chs = sup.channels() as usize;
                let cfg: cpal::StreamConfig = sup.into();
                let mut cursor = 0.0f64;
                let step = SAMPLE_RATE as f64 / out_rate as f64;
                if let Ok(stream) = dev.build_output_stream(
                    &cfg,
                    move |out: &mut [f32], _| {
                        for frame in out.chunks_exact_mut(chs.max(1)) {
                            let val = samples.get(cursor as usize).copied().unwrap_or(0.0);
                            cursor += step;
                            frame.fill(val);
                        }
                    },
                    |_| {},
                    None,
                ) {
                    let _ = stream.play();
                    std::thread::sleep(Duration::from_millis(210));
                }
            });
        }
    }
}

impl Default for NativeVoiceEngine {
    fn default() -> Self {
        Self::new()
    }
}

struct ActiveWasapiStreams {
    _in_stream: Option<cpal::Stream>,
    _out_stream: Option<cpal::Stream>,
    need_reopen: Arc<AtomicBool>,
}

fn spawn_wasapi_streams(
    state: &Arc<Mutex<SharedAudioState>>,
    enable_output: bool,
) -> ActiveWasapiStreams {
    let host = cpal::default_host();
    let need_reopen = Arc::new(AtomicBool::new(false));
    let (in_id, out_id) = {
        let g = state.lock();
        (g.input_device_id.clone(), g.output_device_id.clone())
    };

    // Input Device
    let in_dev = if in_id == "default" {
        host.default_input_device()
    } else {
        host.input_devices()
            .ok()
            .and_then(|mut it| it.find(|d| d.name().ok().as_deref() == Some(in_id.as_str())))
            .or_else(|| host.default_input_device())
    };

    let in_stream = in_dev.and_then(|dev| {
        let sup = dev.default_input_config().ok()?;
        let sample_fmt = sup.sample_format();
        let in_rate = sup.sample_rate().0;
        let in_channels = sup.channels() as usize;
        let cfg: cpal::StreamConfig = sup.into();
        let st = Arc::clone(state);
        let reopen_err = Arc::clone(&need_reopen);

        let err_fn = move |err| {
            tracing::warn!("Thiết bị microphone bị ngắt hoặc đổi cấu hình: {err}");
            reopen_err.store(true, Ordering::Relaxed);
        };

        let stream = match sample_fmt {
            cpal::SampleFormat::I16 => dev
                .build_input_stream(
                    &cfg,
                    move |data: &[i16], _| {
                        let floats: Vec<f32> = data.iter().map(|&s| s as f32 / 32768.0).collect();
                        push_resampled_input(&st, &floats, in_rate, in_channels);
                    },
                    err_fn,
                    None,
                )
                .ok()?,
            cpal::SampleFormat::U16 => dev
                .build_input_stream(
                    &cfg,
                    move |data: &[u16], _| {
                        let floats: Vec<f32> =
                            data.iter().map(|&s| (s as f32 - 32768.0) / 32768.0).collect();
                        push_resampled_input(&st, &floats, in_rate, in_channels);
                    },
                    err_fn,
                    None,
                )
                .ok()?,
            _ => dev
                .build_input_stream(
                    &cfg,
                    move |data: &[f32], _| {
                        push_resampled_input(&st, data, in_rate, in_channels);
                    },
                    err_fn,
                    None,
                )
                .ok()?,
        };
        let _ = stream.play();
        Some(stream)
    });

    // Output Device
    let out_stream = if enable_output {
        let out_dev = if out_id == "default" {
            host.default_output_device()
        } else {
            host.output_devices()
                .ok()
                .and_then(|mut it| it.find(|d| d.name().ok().as_deref() == Some(out_id.as_str())))
                .or_else(|| host.default_output_device())
        };

        out_dev.and_then(|dev| {
            let sup = dev.default_output_config().ok()?;
            let sample_fmt = sup.sample_format();
            let out_rate = sup.sample_rate().0;
            let out_channels = sup.channels() as usize;
            let cfg: cpal::StreamConfig = sup.into();
            let st = Arc::clone(state);
            let reopen_err = Arc::clone(&need_reopen);

            let err_fn = move |err| {
                tracing::warn!("Thiết bị loa đầu ra bị ngắt hoặc đổi cấu hình: {err}");
                reopen_err.store(true, Ordering::Relaxed);
            };

            let stream = match sample_fmt {
                cpal::SampleFormat::I16 => dev
                    .build_output_stream(
                        &cfg,
                        move |data: &mut [i16], _| {
                            let mut tmp = vec![0.0f32; data.len()];
                            pop_resampled_output(&st, &mut tmp, out_rate, out_channels);
                            for (dst, &src) in data.iter_mut().zip(tmp.iter()) {
                                *dst = (src.clamp(-1.0, 1.0) * 32767.0) as i16;
                            }
                        },
                        err_fn,
                        None,
                    )
                    .ok()?,
                cpal::SampleFormat::U16 => dev
                    .build_output_stream(
                        &cfg,
                        move |data: &mut [u16], _| {
                            let mut tmp = vec![0.0f32; data.len()];
                            pop_resampled_output(&st, &mut tmp, out_rate, out_channels);
                            for (dst, &src) in data.iter_mut().zip(tmp.iter()) {
                                *dst = ((src.clamp(-1.0, 1.0) * 32767.0) + 32768.0) as u16;
                            }
                        },
                        err_fn,
                        None,
                    )
                    .ok()?,
                _ => dev
                    .build_output_stream(
                        &cfg,
                        move |data: &mut [f32], _| {
                            pop_resampled_output(&st, data, out_rate, out_channels);
                        },
                        err_fn,
                        None,
                    )
                    .ok()?,
            };
            let _ = stream.play();
            Some(stream)
        })
    } else {
        None
    };

    ActiveWasapiStreams {
        _in_stream: in_stream,
        _out_stream: out_stream,
        need_reopen,
    }
}

fn push_resampled_input(
    st: &Arc<Mutex<SharedAudioState>>,
    data: &[f32],
    in_rate: u32,
    in_channels: usize,
) {
    let mut g = st.lock();
    let ch = in_channels.max(1);
    let step = in_rate as f64 / SAMPLE_RATE as f64;
    let frames = data.len() / ch;
    if (in_rate as i32) == SAMPLE_RATE {
        for chunk in data.chunks_exact(ch) {
            let mono: f32 = chunk.iter().sum::<f32>() / chunk.len() as f32;
            if g.capture_fifo.len() < FRAME_SAMPLES * 10 {
                g.capture_fifo.push_back(mono);
            }
        }
    } else {
        let mut pos = 0.0f64;
        while (pos as usize) < frames {
            let idx = (pos as usize) * ch;
            let slice = &data[idx..(idx + ch).min(data.len())];
            let mono: f32 = slice.iter().sum::<f32>() / slice.len().max(1) as f32;
            if g.capture_fifo.len() < FRAME_SAMPLES * 10 {
                g.capture_fifo.push_back(mono);
            }
            pos += step;
        }
    }
}

fn pop_resampled_output(
    st: &Arc<Mutex<SharedAudioState>>,
    data: &mut [f32],
    out_rate: u32,
    out_channels: usize,
) {
    let mut g = st.lock();
    let ch = out_channels.max(1);
    let ratio = SAMPLE_RATE as f64 / out_rate as f64;
    let frames = data.len() / ch;
    if (out_rate as i32) == SAMPLE_RATE {
        for frame_out in data.chunks_exact_mut(ch) {
            let sample = g.playback_fifo.pop_front().unwrap_or(0.0);
            frame_out.fill(sample);
        }
    } else {
        let mut acc = 0.0f64;
        let mut cur = g.playback_fifo.pop_front().unwrap_or(0.0);
        for i in 0..frames {
            acc += ratio;
            while acc >= 1.0 {
                cur = g.playback_fifo.pop_front().unwrap_or(0.0);
                acc -= 1.0;
            }
            let start = i * ch;
            for c in 0..ch {
                data[start + c] = cur;
            }
        }
    }
}

fn now_micros() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64
}
