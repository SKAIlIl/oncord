use crate::opus_ffi::FRAME_SAMPLES;
use nnnoiseless::DenoiseState;
use serde::{Deserialize, Serialize};

/// 10 ms frame size used by RNNoise at 48 kHz.
const RNNOISE_FRAME: usize = DenoiseState::FRAME_SIZE; // 480 samples

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioDspConfig {
    pub input_gain: f32,            // 0.0 ..= 2.0 (1.0 = unity)
    pub output_gain: f32,           // 0.0 ..= 2.0
    pub noise_suppression: bool,    // Neural RNNoise denoiser
    pub echo_suppression: bool,     // Far-end reference acoustic echo suppression gate
    pub auto_gain_control: bool,    // Smooth RMS envelope AGC
    pub push_to_talk: bool,         // true = PTT mode, false = VAD mode
    pub vad_threshold: f32,         // 0.05 ..= 0.95 neural VAD / energy threshold
}

impl Default for AudioDspConfig {
    fn default() -> Self {
        Self {
            input_gain: 1.0,
            output_gain: 1.0,
            noise_suppression: true,
            echo_suppression: true,
            auto_gain_control: false, // Off by default so natural voice dynamics aren't distorted unnecessarily
            push_to_talk: false,
            vad_threshold: 0.45,
        }
    }
}

pub struct VoiceDspPipeline {
    denoiser: Box<DenoiseState<'static>>,
    agc_gain: f32,
    vad_hangover_frames: u8,
}

impl VoiceDspPipeline {
    pub fn new() -> Self {
        Self {
            denoiser: DenoiseState::new(),
            agc_gain: 1.0,
            vad_hangover_frames: 0,
        }
    }

    /// Processes a 20 ms mono 48 kHz frame (960 samples in `-1.0..=1.0`).
    /// Returns `(should_transmit, rms_level_db, vad_probability)`.
    pub fn process_capture_20ms(
        &mut self,
        pcm_960: &mut [f32],
        cfg: &AudioDspConfig,
        ptt_pressed: bool,
        muted: bool,
        far_end_playback_rms: f32,
    ) -> (bool, f32, f32) {
        debug_assert_eq!(pcm_960.len(), FRAME_SAMPLES);

        if muted {
            pcm_960.fill(0.0);
            self.vad_hangover_frames = 0;
            return (false, -96.0, 0.0);
        }

        // 1. Apply manual input volume
        if (cfg.input_gain - 1.0).abs() > 1e-3 {
            for s in pcm_960.iter_mut() {
                *s *= cfg.input_gain;
            }
        }

        // 2. Neural Noise Suppression + Neural VAD (two 10 ms sub-frames of 480 samples)
        let mut vad_prob_sum = 0.0f32;
        if cfg.noise_suppression {
            let mut in_buf = [0.0f32; RNNOISE_FRAME];
            let mut out_buf = [0.0f32; RNNOISE_FRAME];
            for chunk in pcm_960.chunks_exact_mut(RNNOISE_FRAME) {
                for (i, sample) in chunk.iter().enumerate() {
                    // RNNoise expects 16-bit PCM scale (-32768.0 .. 32767.0)
                    in_buf[i] = (*sample * 32767.0).clamp(-32768.0, 32767.0);
                }
                let vad = self.denoiser.process_frame(&mut out_buf, &in_buf);
                vad_prob_sum += vad;
                for (i, out_s) in out_buf.iter().enumerate() {
                    chunk[i] = (*out_s / 32767.0).clamp(-1.0, 1.0);
                }
            }
            vad_prob_sum *= 0.5;
        } else {
            // Lightweight energy-based VAD when neural noise suppression is toggled off
            let rms = compute_rms(pcm_960);
            vad_prob_sum = (rms * 18.0).clamp(0.0, 1.0);
        }

        // 3. Acoustic Echo Suppression (attenuates residual speaker bleed when far-end is speaking)
        if cfg.echo_suppression && far_end_playback_rms > 0.03 {
            let near_rms = compute_rms(pcm_960);
            if near_rms < far_end_playback_rms * 0.65 && vad_prob_sum < 0.75 {
                let atten = 0.15;
                for s in pcm_960.iter_mut() {
                    *s *= atten;
                }
                vad_prob_sum *= 0.3;
            }
        }

        // 4. Optional Automatic Gain Control (AGC) with soft limiting
        if cfg.auto_gain_control {
            let rms = compute_rms(pcm_960);
            if rms > 0.004 {
                let target_rms = 0.12f32;
                let desired_gain = (target_rms / rms).clamp(0.5, 4.0);
                // Smooth attack/release to prevent pumping artifacts
                let alpha = if desired_gain < self.agc_gain { 0.25 } else { 0.05 };
                self.agc_gain = self.agc_gain * (1.0 - alpha) + desired_gain * alpha;
            }
            for s in pcm_960.iter_mut() {
                let amplified = *s * self.agc_gain;
                // Soft clipper (cubic/tanh-like knee above 0.85)
                *s = soft_clip(amplified);
            }
        } else {
            for s in pcm_960.iter_mut() {
                *s = (*s).clamp(-1.0, 1.0);
            }
        }

        let final_rms = compute_rms(pcm_960);
        let rms_db = if final_rms > 1e-5 {
            20.0 * final_rms.log10()
        } else {
            -96.0
        };

        // 5. Gate transmission via Push-to-Talk or VAD with 240 ms hangover (12 frames)
        let should_tx = if cfg.push_to_talk {
            ptt_pressed
        } else if vad_prob_sum >= cfg.vad_threshold {
            self.vad_hangover_frames = 12;
            true
        } else if self.vad_hangover_frames > 0 {
            self.vad_hangover_frames -= 1;
            true
        } else {
            false
        };

        if !should_tx {
            pcm_960.fill(0.0);
        }

        (should_tx, rms_db, vad_prob_sum)
    }
}

impl Default for VoiceDspPipeline {
    fn default() -> Self {
        Self::new()
    }
}

pub fn compute_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|s| s * s).sum();
    (sum_sq / samples.len() as f32).sqrt()
}

#[inline]
fn soft_clip(x: f32) -> f32 {
    if x.abs() <= 0.85 {
        x
    } else {
        x.signum() * (0.85 + 0.15 * ((x.abs() - 0.85) * 4.0).tanh())
    }
}
