use oncord_protocol::VoiceQualityPreset;
use std::os::raw::{c_int, c_uchar};

pub const SAMPLE_RATE: i32 = 48_000;
pub const CHANNELS: i32 = 1;
/// 20 ms frame at 48 kHz = 960 samples.
pub const FRAME_SAMPLES: usize = 960;
pub const MAX_OPUS_PACKET_BYTES: usize = 1275;

const OPUS_OK: c_int = 0;
const OPUS_APPLICATION_VOIP: c_int = 2048;

const OPUS_SET_BITRATE_REQUEST: c_int = 4002;
const OPUS_SET_INBAND_FEC_REQUEST: c_int = 4012;
const OPUS_SET_PACKET_LOSS_PERC_REQUEST: c_int = 4014;
const OPUS_SET_DTX_REQUEST: c_int = 4016;

#[repr(C)]
pub struct OpusEncoder {
    _private: [u8; 0],
}

#[repr(C)]
pub struct OpusDecoder {
    _private: [u8; 0],
}

extern "C" {
    fn opus_encoder_create(
        Fs: i32,
        channels: c_int,
        application: c_int,
        error: *mut c_int,
    ) -> *mut OpusEncoder;
    fn opus_encoder_destroy(st: *mut OpusEncoder);
    fn opus_encode_float(
        st: *mut OpusEncoder,
        pcm: *const f32,
        frame_size: c_int,
        data: *mut c_uchar,
        max_data_bytes: i32,
    ) -> i32;
    fn opus_encoder_ctl(st: *mut OpusEncoder, request: c_int, ...) -> c_int;

    fn opus_decoder_create(Fs: i32, channels: c_int, error: *mut c_int) -> *mut OpusDecoder;
    fn opus_decoder_destroy(st: *mut OpusDecoder);
    fn opus_decode_float(
        st: *mut OpusDecoder,
        data: *const c_uchar,
        len: i32,
        pcm: *mut f32,
        frame_size: c_int,
        decode_fec: c_int,
    ) -> c_int;
}

pub struct SafeOpusEncoder {
    ptr: *mut OpusEncoder,
}

// Safety: Each SafeOpusEncoder owns its opaque C state exclusively and is only accessed via `&mut self`.
unsafe impl Send for SafeOpusEncoder {}

impl SafeOpusEncoder {
    pub fn new(preset: VoiceQualityPreset) -> Result<Self, String> {
        let mut err: c_int = 0;
        let ptr = unsafe {
            opus_encoder_create(SAMPLE_RATE, CHANNELS, OPUS_APPLICATION_VOIP, &mut err)
        };
        if err != OPUS_OK || ptr.is_null() {
            return Err(format!("Không thể khởi tạo Opus encoder (mã lỗi {err})"));
        }
        let mut enc = Self { ptr };
        enc.apply_preset(preset)?;
        Ok(enc)
    }

    pub fn apply_preset(&mut self, preset: VoiceQualityPreset) -> Result<(), String> {
        let (bitrate, loss_perc, dtx): (c_int, c_int, c_int) = match preset {
            VoiceQualityPreset::LowBandwidth => (16_000, 20, 1),
            VoiceQualityPreset::Balanced => (32_000, 12, 1),
            VoiceQualityPreset::HighFidelity => (64_000, 5, 0),
        };
        unsafe {
            if opus_encoder_ctl(self.ptr, OPUS_SET_BITRATE_REQUEST, bitrate) != OPUS_OK {
                return Err("Không thể đặt bitrate cho Opus".into());
            }
            let _ = opus_encoder_ctl(self.ptr, OPUS_SET_INBAND_FEC_REQUEST, 1 as c_int);
            let _ = opus_encoder_ctl(self.ptr, OPUS_SET_PACKET_LOSS_PERC_REQUEST, loss_perc);
            let _ = opus_encoder_ctl(self.ptr, OPUS_SET_DTX_REQUEST, dtx);
        }
        Ok(())
    }

    pub fn encode_20ms(&mut self, pcm_960: &[f32], out_buf: &mut [u8]) -> Result<usize, String> {
        if pcm_960.len() != FRAME_SAMPLES {
            return Err(format!(
                "Opus yêu cầu khung 960 mẫu (20 ms @ 48 kHz), nhận được {}",
                pcm_960.len()
            ));
        }
        let len = unsafe {
            opus_encode_float(
                self.ptr,
                pcm_960.as_ptr(),
                FRAME_SAMPLES as c_int,
                out_buf.as_mut_ptr(),
                out_buf.len().min(MAX_OPUS_PACKET_BYTES) as i32,
            )
        };
        if len < 0 {
            return Err(format!("Lỗi mã hóa Opus: {len}"));
        }
        Ok(len as usize)
    }
}

impl Drop for SafeOpusEncoder {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { opus_encoder_destroy(self.ptr) };
        }
    }
}

pub struct SafeOpusDecoder {
    ptr: *mut OpusDecoder,
}

unsafe impl Send for SafeOpusDecoder {}

impl SafeOpusDecoder {
    pub fn new() -> Result<Self, String> {
        let mut err: c_int = 0;
        let ptr = unsafe { opus_decoder_create(SAMPLE_RATE, CHANNELS, &mut err) };
        if err != OPUS_OK || ptr.is_null() {
            return Err(format!("Không thể khởi tạo Opus decoder (mã lỗi {err})"));
        }
        Ok(Self { ptr })
    }

    /// Decodes a 20 ms Opus packet into 960 float samples.
    pub fn decode_20ms(
        &mut self,
        packet: Option<&[u8]>,
        use_inband_fec: bool,
        out_pcm_960: &mut [f32],
    ) -> Result<usize, String> {
        if out_pcm_960.len() < FRAME_SAMPLES {
            return Err("Buffer đầu ra PCM quá nhỏ (cần >= 960 mẫu)".into());
        }
        let (ptr, len) = match packet {
            Some(p) if !p.is_empty() => (p.as_ptr(), p.len() as i32),
            _ => (std::ptr::null(), 0), // Packet Loss Concealment (PLC)
        };
        let samples = unsafe {
            opus_decode_float(
                self.ptr,
                ptr,
                len,
                out_pcm_960.as_mut_ptr(),
                FRAME_SAMPLES as c_int,
                i32::from(use_inband_fec),
            )
        };
        if samples < 0 {
            return Err(format!("Lỗi giải mã Opus: {samples}"));
        }
        Ok(samples as usize)
    }
}

impl Drop for SafeOpusDecoder {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { opus_decoder_destroy(self.ptr) };
        }
    }
}
