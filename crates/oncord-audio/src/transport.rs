use crate::opus_ffi::SafeOpusDecoder;
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305, Key, Nonce,
};
use std::collections::BTreeMap;

pub const VOICE_PACKET_MAGIC: [u8; 2] = *b"OC";
pub const PKT_AUDIO_OPUS: u8 = 0x01;
pub const PKT_PING: u8 = 0x02;
pub const PKT_PONG: u8 = 0x03;
pub const HEADER_LEN: usize = 16;

#[derive(Debug, Clone, Copy)]
pub struct VoicePacketHeader {
    pub pkt_type: u8,
    pub flags: u8,
    pub ssrc: u32,
    pub seq: u32,
    pub timestamp: u32,
}

impl VoicePacketHeader {
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut buf = [0u8; HEADER_LEN];
        buf[0..2].copy_from_slice(&VOICE_PACKET_MAGIC);
        buf[2] = self.pkt_type;
        buf[3] = self.flags;
        buf[4..8].copy_from_slice(&self.ssrc.to_be_bytes());
        buf[8..12].copy_from_slice(&self.seq.to_be_bytes());
        buf[12..16].copy_from_slice(&self.timestamp.to_be_bytes());
        buf
    }

    pub fn decode(buf: &[u8]) -> Option<Self> {
        if buf.len() < HEADER_LEN || buf[0..2] != VOICE_PACKET_MAGIC {
            return None;
        }
        Some(Self {
            pkt_type: buf[2],
            flags: buf[3],
            ssrc: u32::from_be_bytes([buf[4], buf[5], buf[6], buf[7]]),
            seq: u32::from_be_bytes([buf[8], buf[9], buf[10], buf[11]]),
            timestamp: u32::from_be_bytes([buf[12], buf[13], buf[14], buf[15]]),
        })
    }

    pub fn nonce(&self) -> [u8; 12] {
        let mut n = [0u8; 12];
        n[0..4].copy_from_slice(&self.ssrc.to_be_bytes());
        n[4..8].copy_from_slice(&self.seq.to_be_bytes());
        n[8..12].copy_from_slice(&self.timestamp.to_be_bytes());
        n
    }
}

pub fn encrypt_voice_packet(
    key_bytes: &[u8; 32],
    header: &VoicePacketHeader,
    plaintext: &[u8],
) -> Result<Vec<u8>, String> {
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key_bytes));
    let aad = header.encode();
    let nonce = header.nonce();
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad: &aad,
            },
        )
        .map_err(|_| "Lỗi mã hóa gói âm thanh AEAD".to_string())?;

    let mut out = Vec::with_capacity(HEADER_LEN + ciphertext.len());
    out.extend_from_slice(&aad);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

pub fn decrypt_voice_packet(
    key_bytes: &[u8; 32],
    datagram: &[u8],
) -> Result<(VoicePacketHeader, Vec<u8>), String> {
    let header =
        VoicePacketHeader::decode(datagram).ok_or_else(|| "Header gói thoại không hợp lệ".to_string())?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key_bytes));
    let aad = &datagram[..HEADER_LEN];
    let ciphertext = &datagram[HEADER_LEN..];
    let nonce = header.nonce();
    let plaintext = cipher
        .decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| "Xác thực AEAD gói thoại thất bại".to_string())?;
    Ok((header, plaintext))
}

/// Bounded per-speaker adaptive jitter buffer with Opus PLC & In-Band FEC recovery.
/// Strict cap (`MAX_BUFFERED_FRAMES = 12` = 240 ms) guarantees zero unbounded RAM growth!
pub struct SpeakerJitterDecoder {
    decoder: SafeOpusDecoder,
    queue: BTreeMap<u32, Vec<u8>>,
    next_expected_seq: Option<u32>,
    primed: bool,
    pub packets_received: u64,
    pub packets_lost: u64,
    pub jitter_estimate_ms: f32,
}

const MIN_BUFFER_FRAMES: usize = 2; // 40 ms initial cushion
const MAX_BUFFERED_FRAMES: usize = 12; // 240 ms hard cap

impl SpeakerJitterDecoder {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            decoder: SafeOpusDecoder::new()?,
            queue: BTreeMap::new(),
            next_expected_seq: None,
            primed: false,
            packets_received: 0,
            packets_lost: 0,
            jitter_estimate_ms: 0.0,
        })
    }

    pub fn push_packet(&mut self, seq: u32, opus_payload: Vec<u8>) {
        if let Some(expected) = self.next_expected_seq {
            if seq < expected && expected.wrapping_sub(seq) < 10_000 {
                // Late packet already concealed/played — drop without bloating buffer
                return;
            }
        }
        self.packets_received += 1;
        self.queue.insert(seq, opus_payload);

        // Enforce strict upper memory & latency bound
        while self.queue.len() > MAX_BUFFERED_FRAMES {
            if let Some((&oldest_seq, _)) = self.queue.iter().next() {
                self.queue.remove(&oldest_seq);
                self.next_expected_seq = Some(oldest_seq.wrapping_add(1));
            }
        }

        if self.queue.len() >= MIN_BUFFER_FRAMES {
            self.primed = true;
        }
    }

    /// Pulls and decodes 20 ms (960 samples) for audio render mixing.
    pub fn pop_20ms_pcm(&mut self, out_pcm_960: &mut [f32]) -> bool {
        if !self.primed {
            out_pcm_960.fill(0.0);
            return false;
        }

        let target_seq = match self.next_expected_seq {
            Some(seq) => seq,
            None => match self.queue.keys().next().copied() {
                Some(first) => first,
                None => {
                    self.primed = false;
                    out_pcm_960.fill(0.0);
                    return false;
                }
            },
        };

        if let Some(pkt) = self.queue.remove(&target_seq) {
            self.next_expected_seq = Some(target_seq.wrapping_add(1));
            if self
                .decoder
                .decode_20ms(Some(&pkt), false, out_pcm_960)
                .is_err()
            {
                out_pcm_960.fill(0.0);
            }
            true
        } else if let Some(next_pkt) = self.queue.get(&target_seq.wrapping_add(1)) {
            // Packet `target_seq` was lost, but `target_seq + 1` is already here -> decode Opus In-Band FEC!
            self.packets_lost += 1;
            self.next_expected_seq = Some(target_seq.wrapping_add(1));
            if self
                .decoder
                .decode_20ms(Some(next_pkt), true, out_pcm_960)
                .is_err()
            {
                out_pcm_960.fill(0.0);
            }
            true
        } else if !self.queue.is_empty() {
            // Gap > 1 packet: run Opus Packet Loss Concealment (PLC)
            self.packets_lost += 1;
            self.next_expected_seq = Some(target_seq.wrapping_add(1));
            let _ = self.decoder.decode_20ms(None, false, out_pcm_960);
            true
        } else {
            // Buffer drained cleanly (speaker paused talking / DTX silence)
            self.primed = false;
            self.next_expected_seq = None;
            out_pcm_960.fill(0.0);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::{AudioDspConfig, VoiceDspPipeline};
    use crate::opus_ffi::{SafeOpusEncoder, FRAME_SAMPLES};
    use oncord_protocol::VoiceQualityPreset;

    #[test]
    fn end_to_end_dsp_opus_aead_and_jitter_plc_roundtrip() {
        let mut dsp = VoiceDspPipeline::new();
        let cfg = AudioDspConfig {
            noise_suppression: true,
            push_to_talk: true,
            ..Default::default()
        };
        let mut enc = SafeOpusEncoder::new(VoiceQualityPreset::Balanced).expect("opus encoder");
        let mut jitter = SpeakerJitterDecoder::new().expect("jitter decoder");
        let key = [0x42u8; 32];

        let mut opus_buf = [0u8; 512];
        for seq in 1..=5u32 {
            // Generate 20 ms 440 Hz tone at 48 kHz
            let mut pcm = [0.0f32; FRAME_SAMPLES];
            for (i, s) in pcm.iter_mut().enumerate() {
                let t = (seq as usize * FRAME_SAMPLES + i) as f32 / 48_000.0;
                *s = 0.35 * (2.0 * std::f32::consts::PI * 440.0 * t).sin();
            }

            let (tx, _db, _vad) = dsp.process_capture_20ms(&mut pcm, &cfg, true, false, 0.0);
            assert!(tx);

            let len = enc.encode_20ms(&pcm, &mut opus_buf).expect("encode");
            assert!(len > 0 && len < 200);

            let hdr = VoicePacketHeader {
                pkt_type: PKT_AUDIO_OPUS,
                flags: 1,
                ssrc: 1001,
                seq,
                timestamp: seq * 960,
            };
            let encrypted = encrypt_voice_packet(&key, &hdr, &opus_buf[..len]).expect("encrypt");

            // Simulate losing packet seq == 3 to exercise Opus In-Band FEC recovery!
            if seq != 3 {
                let (dec_hdr, dec_payload) = decrypt_voice_packet(&key, &encrypted).expect("decrypt");
                assert_eq!(dec_hdr.seq, seq);
                jitter.push_packet(dec_hdr.seq, dec_payload);
            }
        }

        let mut decoded_pcm = [0.0f32; FRAME_SAMPLES];
        let mut active_frames = 0;
        for _ in 0..5 {
            if jitter.pop_20ms_pcm(&mut decoded_pcm) {
                active_frames += 1;
            }
        }
        assert_eq!(active_frames, 5);
        assert_eq!(jitter.packets_lost, 1); // seq 3 recovered via FEC
    }
}
