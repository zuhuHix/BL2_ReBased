//! Real-time Wwise `.wem` audio decoder, software stereo mixer, and `cpal` output engine.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Lanes `A1` (`lane/a1-wwise-audio-crates`), `WA2`
//! (`lane/wa2-wwise-combat-shield-ffyl-and-spatial-audio`), and `WD8`
//! (`lane/wd8-combat-surface-and-ambient-audio`).
//!
//! Uses the three maintainer-approved audio crates (2026-12-08, `THIRD_PARTY.md`):
//! - `ww2ogg` (`0.1.0`, `BSD-3-Clause`): converts Wwise RIFF Vorbis `.wem` blobs (`fmt ` tag `0xFFFF`) to standard
//!   Ogg Vorbis streams;
//! - `lewton` (`0.10.2`, `MIT OR Apache-2.0`): decodes Ogg Vorbis streams to `f32` PCM;
//! - `cpal` (`0.18.2`, `Apache-2.0`): opens the host OS audio output device (WASAPI on Windows) when available,
//!   degrading cleanly to a silent/headless mixer when no output device exists.
//!
//! All `.wem` conversion, Vorbis decoding, and resampling to the mixer's sample rate happen off the audio callback
//! thread and are cached per [`WwiseSourceRef`]. The `cpal` output callback only locks the [`AudioMixer`] mutex and
//! mixes pre-decoded stereo `f32` buffers.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::io::Cursor;
use std::path::Path;
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use lewton::inside_ogg::OggStreamReader;
use lewton::samples::InterleavedSamples;
use ow_assets::wwise::{SWITCH_FIRST_PERSON, WwiseAudioStore, WwiseError, WwiseSourceRef, parse_wem_header};
use ow_core::num::sqrt_f64;
use ww2ogg::{CodebookLibrary, ForcePacketFormat, WwiseRiffVorbis};

/// Maximum number of concurrent one-shot voices in [`AudioMixer`].
pub const MAX_ONESHOT_VOICES: usize = 32;

/// Maximum number of concurrent named looping ambience voices in [`AudioMixer`].
pub const MAX_LOOP_VOICES: usize = 8;

/// Maximum number of decoded [`PcmClip`]s retained in [`AudioEngine`]'s clip cache.
pub const MAX_CACHED_CLIPS: usize = 256;

/// Maximum decoded PCM sample memory (bytes) retained in [`AudioEngine`]'s clip cache (64 MiB).
pub const MAX_CACHED_CLIP_BYTES: usize = 64 * 1024 * 1024;

/// Maximum number of resolved event-name lookups cached in [`AudioEngine`].
pub const MAX_CACHED_EVENTS: usize = 1024;

/// Maximum per-voice gain accepted by [`AudioMixer`].
const MAX_VOICE_GAIN: f32 = 4.0;

#[inline]
fn sanitize_sample(s: f32) -> f32 {
    if s.is_finite() { s } else { 0.0 }
}

#[inline]
fn sanitize_gain(gain: f32, max_gain: f32) -> f32 {
    if gain.is_finite() { gain.clamp(0.0, max_gain) } else { 0.0 }
}

#[inline]
fn sanitize_pan(pan: f32) -> f32 {
    if pan.is_finite() { pan.clamp(-1.0, 1.0) } else { 0.0 }
}

/// Fallback output sample rate used when running headless or without an audio output device.
pub const DEFAULT_HEADLESS_SAMPLE_RATE: u32 = 48_000;

/// RIFF WAVE format tag for uncompressed linear PCM.
const WAVE_FORMAT_PCM: u16 = 0x0001;
/// RIFF WAVE format tag for IEEE 32-bit floating-point PCM.
const WAVE_FORMAT_IEEE_FLOAT: u16 = 0x0003;
/// RIFF WAVE format tag for Wwise-modified Vorbis.
const WAVE_FORMAT_WWISE_VORBIS: u16 = 0xFFFF;

/// Codebook library selection for `ww2ogg`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WwiseCodebooks {
    /// Built-in aoTuV 6.03 packed codebooks (`CodebookLibrary::aotuv_codebooks()`).
    Aotuv,
    /// Built-in standard packed codebooks (`CodebookLibrary::default_codebooks()`).
    Default,
}

/// Errors returned while decoding `.wem` or `.wav` audio.
#[derive(Debug)]
pub enum AudioError {
    Wwise(WwiseError),
    UnsupportedFormat(u16),
    UnsupportedBitDepth(u16),
    InvalidPcm(String),
    WemConvert(String),
    VorbisDecode(String),
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AudioError::Wwise(e) => write!(f, "wwise header error: {e}"),
            AudioError::UnsupportedFormat(tag) => write!(f, "unsupported RIFF WAVE format tag 0x{tag:04x}"),
            AudioError::UnsupportedBitDepth(bits) => write!(f, "unsupported PCM bit depth {bits}"),
            AudioError::InvalidPcm(msg) => write!(f, "invalid PCM audio: {msg}"),
            AudioError::WemConvert(msg) => write!(f, "ww2ogg conversion failed: {msg}"),
            AudioError::VorbisDecode(msg) => write!(f, "Ogg Vorbis decode failed: {msg}"),
        }
    }
}

impl std::error::Error for AudioError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            AudioError::Wwise(e) => Some(e),
            _ => None,
        }
    }
}

impl From<WwiseError> for AudioError {
    fn from(e: WwiseError) -> Self {
        AudioError::Wwise(e)
    }
}

/// Decoded interleaved `f32` PCM audio clip.
#[derive(Debug, Clone, PartialEq)]
pub struct PcmClip {
    pub sample_rate: u32,
    pub channels: u16,
    /// Interleaved `f32` samples (length is a multiple of `channels`).
    pub samples: Vec<f32>,
}

impl PcmClip {
    /// Number of multi-channel sample frames in this clip.
    pub fn frame_count(&self) -> usize {
        let ch = usize::from(self.channels);
        if ch == 0 { 0 } else { self.samples.len() / ch }
    }

    /// Clip duration in seconds.
    pub fn duration_seconds(&self) -> f64 {
        if self.sample_rate == 0 {
            0.0
        } else {
            self.frame_count() as f64 / f64::from(self.sample_rate)
        }
    }

    /// Peak absolute sample amplitude across all channels.
    pub fn peak_amplitude(&self) -> f32 {
        let mut peak = 0.0f32;
        for &s in &self.samples {
            let a = s.abs();
            if a > peak {
                peak = a;
            }
        }
        peak
    }

    /// Linearly resamples this clip to `target_sample_rate` while preserving its channel count.
    pub fn resample(&self, target_sample_rate: u32) -> PcmClip {
        if target_sample_rate == 0 || self.sample_rate == 0 || self.channels == 0 || self.samples.is_empty() {
            return PcmClip {
                sample_rate: target_sample_rate.max(self.sample_rate),
                channels: self.channels,
                samples: Vec::new(),
            };
        }
        if self.sample_rate == target_sample_rate {
            return self.clone();
        }
        let ch = usize::from(self.channels);
        let src_frames = self.frame_count();
        if src_frames == 0 {
            return PcmClip { sample_rate: target_sample_rate, channels: self.channels, samples: Vec::new() };
        }
        let ratio = f64::from(self.sample_rate) / f64::from(target_sample_rate);
        let dst_frames = ((src_frames as f64) * f64::from(target_sample_rate) / f64::from(self.sample_rate))
            .round()
            .max(1.0) as usize;
        let mut out = Vec::with_capacity(dst_frames * ch);
        for dst_i in 0..dst_frames {
            let src_pos = (dst_i as f64) * ratio;
            let idx0 = (src_pos.floor() as usize).min(src_frames - 1);
            let idx1 = (idx0 + 1).min(src_frames - 1);
            let frac = (src_pos - idx0 as f64) as f32;
            let inv = 1.0 - frac;
            for c in 0..ch {
                let s0 = self.samples[idx0 * ch + c];
                let s1 = self.samples[idx1 * ch + c];
                out.push(s0 * inv + s1 * frac);
            }
        }
        PcmClip { sample_rate: target_sample_rate, channels: self.channels, samples: out }
    }

    /// Converts to stereo (`channels == 2`) and linearly resamples to `target_sample_rate`.
    pub fn to_stereo_at_rate(&self, target_sample_rate: u32) -> PcmClip {
        let resampled = self.resample(target_sample_rate);
        if resampled.channels == 2 {
            return resampled;
        }
        let ch = usize::from(resampled.channels);
        if ch == 0 || resampled.samples.is_empty() {
            return PcmClip { sample_rate: resampled.sample_rate, channels: 2, samples: Vec::new() };
        }
        let frames = resampled.frame_count();
        let mut stereo = Vec::with_capacity(frames * 2);
        if ch == 1 {
            for &s in &resampled.samples {
                stereo.push(s);
                stereo.push(s);
            }
        } else {
            // Take front-left / front-right channels for >2-channel sources.
            for frame in 0..frames {
                stereo.push(resampled.samples[frame * ch]);
                stereo.push(resampled.samples[frame * ch + 1]);
            }
        }
        PcmClip { sample_rate: resampled.sample_rate, channels: 2, samples: stereo }
    }
}

/// Converts a Wwise Vorbis `.wem` blob to standard Ogg Vorbis bytes using the chosen `ww2ogg` codebook library.
pub fn convert_wem_to_ogg(wem_bytes: &[u8], codebooks: WwiseCodebooks) -> Result<Vec<u8>, AudioError> {
    let cb = match codebooks {
        WwiseCodebooks::Aotuv => CodebookLibrary::aotuv_codebooks(),
        WwiseCodebooks::Default => CodebookLibrary::default_codebooks(),
    }
    .map_err(|e| AudioError::WemConvert(e.to_string()))?;

    let mut converter = WwiseRiffVorbis::builder(Cursor::new(wem_bytes), cb)
        .inline_codebooks(false)
        .full_setup(false)
        .force_packet_format(ForcePacketFormat::NoForce)
        .build()
        .map_err(|e| AudioError::WemConvert(e.to_string()))?;

    let mut ogg_bytes = Vec::with_capacity(wem_bytes.len());
    converter
        .generate_ogg(&mut ogg_bytes)
        .map_err(|e| AudioError::WemConvert(e.to_string()))?;
    Ok(ogg_bytes)
}

/// Decodes a standard Ogg Vorbis byte stream into a [`PcmClip`] via `lewton`.
pub fn decode_ogg_to_pcm(ogg_bytes: &[u8]) -> Result<PcmClip, AudioError> {
    let mut reader = OggStreamReader::new(Cursor::new(ogg_bytes))
        .map_err(|e| AudioError::VorbisDecode(e.to_string()))?;
    let sample_rate = reader.ident_hdr.audio_sample_rate;
    let channels = u16::from(reader.ident_hdr.audio_channels);
    if sample_rate == 0 || channels == 0 {
        return Err(AudioError::VorbisDecode(format!(
            "invalid Vorbis stream header: {sample_rate} Hz, {channels} channels"
        )));
    }

    let mut samples = Vec::new();
    while let Some(packet) = reader
        .read_dec_packet_generic::<InterleavedSamples<f32>>()
        .map_err(|e| AudioError::VorbisDecode(e.to_string()))?
    {
        samples.extend(packet.samples.into_iter().map(sanitize_sample));
    }

    if samples.is_empty() {
        return Err(AudioError::VorbisDecode("decoded zero PCM samples".to_string()));
    }
    Ok(PcmClip { sample_rate, channels, samples })
}

/// Decodes a Wwise `.wem` Vorbis blob using a specific codebook library (useful for tests and diagnostics).
pub fn decode_wem_with_codebooks(wem_bytes: &[u8], codebooks: WwiseCodebooks) -> Result<PcmClip, AudioError> {
    let ogg = convert_wem_to_ogg(wem_bytes, codebooks)?;
    decode_ogg_to_pcm(&ogg)
}

/// Decodes a Wwise `.wem` (Wwise Vorbis `0xFFFF`) or plain PCM/float WAV (`0x0001` / `0x0003`) into a [`PcmClip`].
///
/// For Wwise Vorbis (`0xFFFF`), tries `ww2ogg` aoTuV 6.03 codebooks first (which BL2's Wwise bank v62 Vorbis
/// streams use), falling back to `ww2ogg` default codebooks if conversion or Vorbis decoding fails.
pub fn decode_wem_to_pcm(wem_bytes: &[u8]) -> Result<PcmClip, AudioError> {
    let hdr = parse_wem_header(wem_bytes)?;
    match hdr.format_tag {
        WAVE_FORMAT_WWISE_VORBIS => match decode_wem_with_codebooks(wem_bytes, WwiseCodebooks::Aotuv) {
            Ok(clip) => Ok(clip),
            Err(aotuv_err) => decode_wem_with_codebooks(wem_bytes, WwiseCodebooks::Default).map_err(|def_err| {
                AudioError::VorbisDecode(format!("aoTuV failed ({aotuv_err}); default failed ({def_err})"))
            }),
        },
        WAVE_FORMAT_PCM | WAVE_FORMAT_IEEE_FLOAT => decode_plain_wav(wem_bytes),
        other => Err(AudioError::UnsupportedFormat(other)),
    }
}

/// Decodes plain uncompressed PCM (`0x0001`) or IEEE float (`0x0003`) RIFF/WAVE bytes into `f32` PCM.
fn decode_plain_wav(bytes: &[u8]) -> Result<PcmClip, AudioError> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(AudioError::InvalidPcm("missing RIFF/WAVE header".to_string()));
    }
    let mut pos = 12usize;
    let mut format_tag = None;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits_per_sample = 0u16;
    let mut data_slice: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let tag = &bytes[pos..pos + 4];
        let len = u32::from_le_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]]) as usize;
        let body_start = pos + 8;
        let body_end = body_start.saturating_add(len);
        if body_end > bytes.len() {
            return Err(AudioError::InvalidPcm("truncated RIFF chunk".to_string()));
        }
        if tag == b"fmt " {
            if len < 16 {
                return Err(AudioError::InvalidPcm("fmt chunk shorter than 16 bytes".to_string()));
            }
            format_tag = Some(u16::from_le_bytes([bytes[body_start], bytes[body_start + 1]]));
            channels = u16::from_le_bytes([bytes[body_start + 2], bytes[body_start + 3]]);
            sample_rate = u32::from_le_bytes([
                bytes[body_start + 4],
                bytes[body_start + 5],
                bytes[body_start + 6],
                bytes[body_start + 7],
            ]);
            bits_per_sample = u16::from_le_bytes([bytes[body_start + 14], bytes[body_start + 15]]);
        } else if tag == b"data" {
            data_slice = Some(&bytes[body_start..body_end]);
            if format_tag.is_some() {
                break;
            }
        }
        pos = body_end.saturating_add(len & 1);
    }

    let format_tag = format_tag.ok_or_else(|| AudioError::InvalidPcm("missing fmt chunk".to_string()))?;
    let data = data_slice.ok_or_else(|| AudioError::InvalidPcm("missing data chunk".to_string()))?;
    if channels == 0 || sample_rate == 0 {
        return Err(AudioError::InvalidPcm(format!(
            "invalid channel count ({channels}) or sample rate ({sample_rate})"
        )));
    }

    let bytes_per_sample = match (format_tag, bits_per_sample) {
        (WAVE_FORMAT_PCM, 8) => 1usize,
        (WAVE_FORMAT_PCM, 16) => 2usize,
        (WAVE_FORMAT_PCM, 24) => 3usize,
        (WAVE_FORMAT_PCM, 32) => 4usize,
        (WAVE_FORMAT_IEEE_FLOAT, 32) => 4usize,
        (_, bits) => return Err(AudioError::UnsupportedBitDepth(bits)),
    };
    let frame_bytes = bytes_per_sample * usize::from(channels);
    if !data.len().is_multiple_of(frame_bytes) {
        return Err(AudioError::InvalidPcm(format!(
            "data length {} is not a multiple of frame size {frame_bytes}",
            data.len()
        )));
    }

    let sample_count = data.len() / bytes_per_sample;
    let mut samples = Vec::with_capacity(sample_count);
    match (format_tag, bits_per_sample) {
        (WAVE_FORMAT_PCM, 8) => {
            for &b in data {
                samples.push((f32::from(b) - 128.0) / 128.0);
            }
        }
        (WAVE_FORMAT_PCM, 16) => {
            for chunk in data.chunks_exact(2) {
                let s = i16::from_le_bytes([chunk[0], chunk[1]]);
                samples.push(f32::from(s) / 32_768.0);
            }
        }
        (WAVE_FORMAT_PCM, 24) => {
            for chunk in data.chunks_exact(3) {
                let sign_ext = if chunk[2] & 0x80 != 0 { 0xFF } else { 0x00 };
                let s = i32::from_le_bytes([chunk[0], chunk[1], chunk[2], sign_ext]);
                samples.push(s as f32 / 8_388_608.0);
            }
        }
        (WAVE_FORMAT_PCM, 32) => {
            for chunk in data.chunks_exact(4) {
                let s = i32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                samples.push((f64::from(s) / 2_147_483_648.0) as f32);
            }
        }
        (WAVE_FORMAT_IEEE_FLOAT, 32) => {
            for chunk in data.chunks_exact(4) {
                let raw = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                samples.push(sanitize_sample(raw));
            }
        }
        _ => unreachable!(),
    }

    Ok(PcmClip { sample_rate, channels, samples })
}

#[derive(Debug, Clone)]
struct ActiveVoice {
    clip: Arc<PcmClip>,
    frame_cursor: usize,
    gain: f32,
    pan: f32,
}

/// Stereo `f32` software mixer supporting up to 32 concurrent one-shot voices and named looping ambience voices.
#[derive(Debug)]
pub struct AudioMixer {
    output_sample_rate: u32,
    master_gain: f32,
    oneshots: Vec<ActiveVoice>,
    loops: BTreeMap<String, ActiveVoice>,
}

impl AudioMixer {
    /// Creates an empty stereo mixer running at `output_sample_rate` Hz.
    pub fn new(output_sample_rate: u32) -> Self {
        Self {
            output_sample_rate: output_sample_rate.max(1),
            master_gain: 1.0,
            oneshots: Vec::with_capacity(MAX_ONESHOT_VOICES),
            loops: BTreeMap::new(),
        }
    }

    pub fn output_sample_rate(&self) -> u32 {
        self.output_sample_rate
    }

    pub fn master_gain(&self) -> f32 {
        self.master_gain
    }

    pub fn set_master_gain(&mut self, gain: f32) {
        self.master_gain = sanitize_gain(gain, MAX_VOICE_GAIN);
    }

    /// Triggers a one-shot stereo clip (expects `clip.channels == 2` and `clip.sample_rate == self.output_sample_rate`).
    ///
    /// If [`MAX_ONESHOT_VOICES`] are already active, evicts the oldest active one-shot voice.
    pub fn push_oneshot(&mut self, clip: Arc<PcmClip>, gain: f32, pan: f32) {
        if clip.frame_count() == 0 {
            return;
        }
        if self.oneshots.len() >= MAX_ONESHOT_VOICES {
            self.oneshots.remove(0);
        }
        self.oneshots.push(ActiveVoice {
            clip,
            frame_cursor: 0,
            gain: sanitize_gain(gain, MAX_VOICE_GAIN),
            pan: sanitize_pan(pan),
        });
    }

    /// Starts or replaces a named looping ambience voice (capped at [`MAX_LOOP_VOICES`]).
    pub fn set_loop(&mut self, tag: &str, clip: Arc<PcmClip>, gain: f32, pan: f32) {
        if clip.frame_count() == 0 {
            return;
        }
        if !self.loops.contains_key(tag) && self.loops.len() >= MAX_LOOP_VOICES
            && let Some(evict_key) = self.loops.keys().next().cloned()
        {
            self.loops.remove(&evict_key);
        }
        self.loops.insert(
            tag.to_string(),
            ActiveVoice {
                clip,
                frame_cursor: 0,
                gain: sanitize_gain(gain, MAX_VOICE_GAIN),
                pan: sanitize_pan(pan),
            },
        );
    }

    /// Updates gain on an active named looping voice; returns `true` if the tag existed.
    pub fn set_loop_gain(&mut self, tag: &str, gain: f32) -> bool {
        if let Some(v) = self.loops.get_mut(tag) {
            v.gain = sanitize_gain(gain, MAX_VOICE_GAIN);
            true
        } else {
            false
        }
    }

    /// Stops and removes a named looping voice; returns `true` if one was active.
    pub fn stop_loop(&mut self, tag: &str) -> bool {
        self.loops.remove(tag).is_some()
    }

    /// Stops all one-shot and looping voices immediately.
    pub fn stop_all(&mut self) {
        self.oneshots.clear();
        self.loops.clear();
    }

    /// Total number of currently active voices (one-shots + loops).
    pub fn active_voice_count(&self) -> usize {
        self.oneshots.len() + self.loops.len()
    }

    /// Number of active one-shot voices.
    pub fn oneshot_voice_count(&self) -> usize {
        self.oneshots.len()
    }

    /// Number of active named looping voices.
    pub fn loop_voice_count(&self) -> usize {
        self.loops.len()
    }

    /// Mixes into an interleaved stereo `f32` buffer (`out.len()` should be even), clamping outputs to `[-1.0, 1.0]`.
    pub fn mix_into_stereo(&mut self, out: &mut [f32]) {
        self.mix_into_channels(out, 2);
    }

    /// Mixes into an interleaved `f32` buffer with `channels` channels (1 = mono downmix, 2+ = stereo on L/R).
    pub fn mix_into_channels(&mut self, out: &mut [f32], channels: usize) {
        for s in out.iter_mut() {
            *s = 0.0;
        }
        if channels == 0 || out.len() < channels {
            return;
        }
        let frames = out.len() / channels;
        let master = self.master_gain;

        for frame in 0..frames {
            let mut left = 0.0f32;
            let mut right = 0.0f32;

            for voice in &mut self.oneshots {
                let total = voice.clip.frame_count();
                if voice.frame_cursor < total {
                    let (l, r) = read_stereo_frame(&voice.clip, voice.frame_cursor);
                    let (gl, gr) = pan_gains(voice.gain, voice.pan);
                    left += l * gl;
                    right += r * gr;
                    voice.frame_cursor += 1;
                }
            }

            for voice in self.loops.values_mut() {
                let total = voice.clip.frame_count();
                if total > 0 {
                    let idx = voice.frame_cursor % total;
                    let (l, r) = read_stereo_frame(&voice.clip, idx);
                    let (gl, gr) = pan_gains(voice.gain, voice.pan);
                    left += l * gl;
                    right += r * gr;
                    voice.frame_cursor = (idx + 1) % total;
                }
            }

            let out_l = sanitize_sample(left * master).clamp(-1.0, 1.0);
            let out_r = sanitize_sample(right * master).clamp(-1.0, 1.0);
            let base = frame * channels;
            if channels == 1 {
                out[base] = sanitize_sample((out_l + out_r) * 0.5).clamp(-1.0, 1.0);
            } else {
                out[base] = out_l;
                out[base + 1] = out_r;
            }
        }

        self.oneshots.retain(|v| v.frame_cursor < v.clip.frame_count());
    }
}

fn read_stereo_frame(clip: &PcmClip, frame: usize) -> (f32, f32) {
    let ch = usize::from(clip.channels);
    if ch == 2 {
        let base = frame * 2;
        (clip.samples[base], clip.samples[base + 1])
    } else if ch == 1 {
        let s = clip.samples[frame];
        (s, s)
    } else if ch > 2 {
        let base = frame * ch;
        (clip.samples[base], clip.samples[base + 1])
    } else {
        (0.0, 0.0)
    }
}

fn pan_gains(gain: f32, pan: f32) -> (f32, f32) {
    let g = sanitize_gain(gain, MAX_VOICE_GAIN);
    let p = sanitize_pan(pan);
    let left = g * (1.0 - p.max(0.0));
    let right = g * (1.0 + p.min(0.0));
    (left, right)
}

/// Default reference distance in Unreal Units (full gain within this radius; **UNVERIFIED** host stand-in).
pub const DEFAULT_SPATIAL_REF_DISTANCE_UU: f32 = 250.0;

/// Maximum stereo pan magnitude applied by [`compute_spatial_gain_pan`] so hard-side sources remain audible in both
/// ears (**UNVERIFIED** host stand-in).
pub const SPATIAL_MAX_PAN: f32 = 0.85;

/// Minimum attenuated gain threshold below which [`AudioEngine::play_event_spatial`] skips voice playback
/// (**UNVERIFIED** host stand-in).
const SPATIAL_SILENCE_GAIN_EPS: f32 = 1e-4;

/// 3D listener pose in Unreal Units (`Z`-up) for stereo panning and distance attenuation (**UNVERIFIED** host
/// stand-in; BL2's Wwise 3D positioning curves and obstruction/occlusion are not modelled here).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialAudioListener {
    pub eye: [f64; 3],
    pub forward: [f64; 3],
    pub right: [f64; 3],
}

/// Computes attenuated `(gain, pan)` for a 3D sound at `source` relative to `listener` (**UNVERIFIED** host stand-in).
///
/// - Strict finite/NaN guards: any non-finite vector component, gain, or distance bound returns `(0.0, 0.0)`.
/// - Attenuation: full `base_gain` (clamped to `0.0..=4.0`) for distances `<= ref_distance_uu`, smooth
///   inverse-clamped rolloff `(ref_d / dist) * (max_d - dist) / (max_d - ref_d)` between `ref_distance_uu` and
///   `max_distance_uu`, and exact `0.0` at/beyond `max_distance_uu`.
/// - Stereo pan: `dot(to_source_unit, normalize(listener.right))` clamped to `[-0.85, 0.85]`; returns `0.0` at zero
///   distance, directly ahead/behind, or when `listener.right` is degenerate.
pub fn compute_spatial_gain_pan(
    listener: &SpatialAudioListener,
    source: [f64; 3],
    base_gain: f32,
    ref_distance_uu: f32,
    max_distance_uu: f32,
) -> (f32, f32) {
    if !base_gain.is_finite()
        || base_gain <= 0.0
        || !ref_distance_uu.is_finite()
        || ref_distance_uu < 0.0
        || !max_distance_uu.is_finite()
        || max_distance_uu <= 0.0
        || !listener.eye.iter().all(|c| c.is_finite())
        || !listener.forward.iter().all(|c| c.is_finite())
        || !listener.right.iter().all(|c| c.is_finite())
        || !source.iter().all(|c| c.is_finite())
    {
        return (0.0, 0.0);
    }

    let base = sanitize_gain(base_gain, MAX_VOICE_GAIN);
    if base <= 0.0 {
        return (0.0, 0.0);
    }

    let dx = source[0] - listener.eye[0];
    let dy = source[1] - listener.eye[1];
    let dz = source[2] - listener.eye[2];
    let dist_sq = dx * dx + dy * dy + dz * dz;
    if !dist_sq.is_finite() {
        return (0.0, 0.0);
    }
    let dist = sqrt_f64(dist_sq);
    let max_d = f64::from(max_distance_uu);
    if !dist.is_finite() || dist >= max_d {
        return (0.0, 0.0);
    }

    let ref_d = f64::from(ref_distance_uu).min(max_d);
    let attenuation = if dist <= ref_d || ref_d >= max_d {
        1.0
    } else if ref_d > 0.0 {
        let span = max_d - ref_d;
        if span <= 0.0 {
            1.0
        } else {
            ((ref_d / dist) * ((max_d - dist) / span)).clamp(0.0, 1.0)
        }
    } else {
        let rem = ((max_d - dist) / max_d).clamp(0.0, 1.0);
        rem * rem
    };

    let gain = sanitize_gain(base * (attenuation as f32), MAX_VOICE_GAIN);
    if gain <= 0.0 {
        return (0.0, 0.0);
    }

    let pan = if dist <= 1e-6 {
        0.0
    } else {
        let rx = listener.right[0];
        let ry = listener.right[1];
        let rz = listener.right[2];
        let right_sq = rx * rx + ry * ry + rz * rz;
        let right_len = if right_sq.is_finite() { sqrt_f64(right_sq) } else { 0.0 };
        if !right_len.is_finite() || right_len <= 1e-9 {
            0.0
        } else {
            let dot = ((dx / dist) * rx + (dy / dist) * ry + (dz / dist) * rz) / right_len;
            if dot.is_finite() {
                (dot as f32).clamp(-SPATIAL_MAX_PAN, SPATIAL_MAX_PAN)
            } else {
                0.0
            }
        }
    };

    (gain, pan)
}

/// Real-time host audio engine combining [`WwiseAudioStore`], decoded [`PcmClip`] cache, [`AudioMixer`], and an
/// optional `cpal` output stream.
///
/// Degrades gracefully to a silent/headless mixer whenever no OS audio output device is available (CI, headless
/// `--slice-gate`, RDP) or when the cooked folder contains no `.pck` archives.
pub struct AudioEngine {
    _stream: Option<cpal::Stream>,
    mixer: Arc<Mutex<AudioMixer>>,
    store: Option<WwiseAudioStore>,
    clip_cache: BTreeMap<WwiseSourceRef, Arc<PcmClip>>,
    clip_cache_order: VecDeque<WwiseSourceRef>,
    clip_cache_bytes: usize,
    event_layers_cache: BTreeMap<(String, Vec<u32>), Vec<Vec<WwiseSourceRef>>>,
    event_cache_order: VecDeque<(String, Vec<u32>)>,
    pick_counter: u64,
    output_sample_rate: u32,
    has_output_device: bool,
}

impl AudioEngine {
    /// Creates an audio engine for `cooked_dir`, opening the default OS audio device if available and indexing BL2's
    /// Wwise `.pck` archives. Never panics or returns a fatal error if audio hardware or archives are absent.
    pub fn new_optional(cooked_dir: impl AsRef<Path>) -> Self {
        let (stream, mixer, output_sample_rate) = open_optional_output_stream();
        let has_output_device = stream.is_some();
        let store = WwiseAudioStore::open(cooked_dir.as_ref()).ok();
        Self {
            _stream: stream,
            mixer,
            store,
            clip_cache: BTreeMap::new(),
            clip_cache_order: VecDeque::new(),
            clip_cache_bytes: 0,
            event_layers_cache: BTreeMap::new(),
            event_cache_order: VecDeque::new(),
            pick_counter: 0,
            output_sample_rate,
            has_output_device,
        }
    }

    /// Creates a headless audio engine (never touches hardware audio devices) at `sample_rate` Hz.
    pub fn new_headless(cooked_dir: Option<&Path>, sample_rate: u32) -> Self {
        let rate = sample_rate.max(1);
        let store = cooked_dir.and_then(|dir| WwiseAudioStore::open(dir).ok());
        Self {
            _stream: None,
            mixer: Arc::new(Mutex::new(AudioMixer::new(rate))),
            store,
            clip_cache: BTreeMap::new(),
            clip_cache_order: VecDeque::new(),
            clip_cache_bytes: 0,
            event_layers_cache: BTreeMap::new(),
            event_cache_order: VecDeque::new(),
            pick_counter: 0,
            output_sample_rate: rate,
            has_output_device: false,
        }
    }

    /// Returns `true` if a live `cpal` audio output stream is running.
    pub fn has_output_device(&self) -> bool {
        self.has_output_device
    }

    /// Returns the mixer's output sample rate in Hz.
    pub fn output_sample_rate(&self) -> u32 {
        self.output_sample_rate
    }

    /// Returns the opened [`WwiseAudioStore`], if base `.pck` archives were found.
    pub fn store(&self) -> Option<&WwiseAudioStore> {
        self.store.as_ref()
    }

    /// Returns a handle to the underlying mutex-guarded [`AudioMixer`].
    pub fn mixer(&self) -> &Arc<Mutex<AudioMixer>> {
        &self.mixer
    }

    /// Number of decoded clips currently cached in memory.
    pub fn cached_clip_count(&self) -> usize {
        self.clip_cache.len()
    }

    /// Sets the mixer master gain (`0.0..=4.0`).
    pub fn set_master_gain(&mut self, gain: f32) {
        if let Ok(mut mixer) = self.mixer.lock() {
            mixer.set_master_gain(gain);
        }
    }

    /// Resolves and plays a one-shot Wwise event at center pan (`0.0`) with `gain` using default
    /// `[SWITCH_FIRST_PERSON]` switch priority.
    ///
    /// Decodes the selected `.wem` once off the audio thread and caches it; subsequent triggers reuse the cached
    /// stereo `Arc<PcmClip>` with sub-millisecond latency. Returns `true` if a voice was queued.
    pub fn play_event(&mut self, event_name: &str, gain: f32) -> bool {
        self.play_event_panned_with_switches(event_name, &[SWITCH_FIRST_PERSON], gain, 0.0)
    }

    /// Resolves and plays a one-shot Wwise event at center pan (`0.0`) with explicit Wwise switch priorities.
    pub fn play_event_with_switches(&mut self, event_name: &str, switches: &[u32], gain: f32) -> bool {
        self.play_event_panned_with_switches(event_name, switches, gain, 0.0)
    }

    /// Resolves and plays a one-shot Wwise event with `gain` and stereo `pan` (`-1.0..=1.0`) using default
    /// `[SWITCH_FIRST_PERSON]` switch priority.
    pub fn play_event_panned(&mut self, event_name: &str, gain: f32, pan: f32) -> bool {
        self.play_event_panned_with_switches(event_name, &[SWITCH_FIRST_PERSON], gain, pan)
    }

    /// Resolves and plays a one-shot Wwise event with explicit Wwise switch priorities, `gain`, and stereo `pan`.
    ///
    /// Events with multiple `HIRC_ACTION_PLAY` (`0x0403`) actions (such as `Play_Fs_Walk`, which layers a surface
    /// footstep with first-person armor foley) trigger one variation per Play action simultaneously with equal-power
    /// layer scaling (`1 / sqrt(layers)`), deduplicating identical `.wem` sources within the same trigger.
    pub fn play_event_panned_with_switches(
        &mut self,
        event_name: &str,
        switches: &[u32],
        gain: f32,
        pan: f32,
    ) -> bool {
        let clips = self.resolve_and_decode_next_layers(event_name, switches);
        if clips.is_empty() {
            return false;
        }
        let layer_gain = if clips.len() > 1 {
            gain / (sqrt_f64(clips.len() as f64) as f32)
        } else {
            gain
        };
        if let Ok(mut mixer) = self.mixer.lock() {
            for clip in clips {
                mixer.push_oneshot(clip, layer_gain, pan);
            }
            true
        } else {
            false
        }
    }

    /// Resolves and plays a one-shot 3D spatialized Wwise event at world `source` relative to `listener` using
    /// [`compute_spatial_gain_pan`] (**UNVERIFIED** host stand-in).
    ///
    /// Reuses the existing event-layer and decoded PCM clip caches so zero audio-thread allocation occurs.
    /// Returns `false` without queueing a voice when the source is silent (at/beyond `max_distance_uu` or invalid
    /// coordinates) or when `event_name` fails to resolve.
    pub fn play_event_spatial(
        &mut self,
        event_name: &str,
        switches: &[u32],
        listener: &SpatialAudioListener,
        source: [f64; 3],
        base_gain: f32,
        max_distance_uu: f32,
    ) -> bool {
        if !max_distance_uu.is_finite() || max_distance_uu <= 0.0 {
            return false;
        }
        let ref_distance_uu = DEFAULT_SPATIAL_REF_DISTANCE_UU.min(max_distance_uu * 0.25);
        let (gain, pan) =
            compute_spatial_gain_pan(listener, source, base_gain, ref_distance_uu, max_distance_uu);
        if gain <= SPATIAL_SILENCE_GAIN_EPS {
            return false;
        }
        self.play_event_panned_with_switches(event_name, switches, gain, pan)
    }

    /// Resolves and starts (or replaces) a named looping ambience event under `tag` with `gain` using default
    /// `[SWITCH_FIRST_PERSON]` switch priority.
    pub fn play_looping_event(&mut self, tag: &str, event_name: &str, gain: f32) -> bool {
        self.play_looping_event_with_switches(tag, event_name, &[SWITCH_FIRST_PERSON], gain)
    }

    /// Resolves and starts (or replaces) a named looping ambience event under `tag` with explicit switch priorities.
    pub fn play_looping_event_with_switches(
        &mut self,
        tag: &str,
        event_name: &str,
        switches: &[u32],
        gain: f32,
    ) -> bool {
        let clips = self.resolve_and_decode_next_layers(event_name, switches);
        let Some(clip) = clips.into_iter().next() else {
            return false;
        };
        if let Ok(mut mixer) = self.mixer.lock() {
            mixer.set_loop(tag, clip, gain, 0.0);
            true
        } else {
            false
        }
    }

    /// Stops a named looping ambience voice started via [`Self::play_looping_event`].
    pub fn stop_loop(&mut self, tag: &str) -> bool {
        if let Ok(mut mixer) = self.mixer.lock() {
            mixer.stop_loop(tag)
        } else {
            false
        }
    }

    /// Returns the number of currently active voices in the mixer (one-shots + loops).
    pub fn active_voice_count(&self) -> usize {
        self.mixer.lock().map(|m| m.active_voice_count()).unwrap_or(0)
    }

    /// Pre-decodes and caches every distinct `.wem` source for `event_name`. Returns the number of cached clips.
    pub fn prewarm_event(&mut self, event_name: &str) -> usize {
        self.prewarm_event_max_with_switches(event_name, &[SWITCH_FIRST_PERSON], usize::MAX)
    }

    /// Pre-decodes and caches up to `max_clips` distinct `.wem` sources for `event_name` using default
    /// `[SWITCH_FIRST_PERSON]` switch priority. Returns the number of clips cached for this event.
    pub fn prewarm_event_max(&mut self, event_name: &str, max_clips: usize) -> usize {
        self.prewarm_event_max_with_switches(event_name, &[SWITCH_FIRST_PERSON], max_clips)
    }

    /// Pre-decodes and caches up to `max_clips` distinct `.wem` sources for `event_name` with explicit switch
    /// priorities, interleaving across multi-action layers so every simultaneous Play layer is warmed.
    pub fn prewarm_event_max_with_switches(
        &mut self,
        event_name: &str,
        switches: &[u32],
        max_clips: usize,
    ) -> usize {
        let layers = self.lookup_event_layers(event_name, switches);
        let max_len = layers.iter().map(Vec::len).max().unwrap_or(0);
        let mut count = 0usize;
        let mut seen: Vec<WwiseSourceRef> = Vec::new();
        for idx in 0..max_len {
            for layer in &layers {
                if count >= max_clips {
                    return count;
                }
                if let Some(&src) = layer.get(idx)
                    && !seen.contains(&src)
                {
                    seen.push(src);
                    if self.load_or_decode_clip(src).is_some() {
                        count += 1;
                    }
                }
            }
        }
        count
    }

    /// Returns `true` if `event_name` resolves to at least one playable `.wem` source in the opened store.
    pub fn has_event(&mut self, event_name: &str) -> bool {
        self.has_event_with_switches(event_name, &[SWITCH_FIRST_PERSON])
    }

    /// Returns `true` if `event_name` resolves to at least one playable `.wem` source under `switches`.
    pub fn has_event_with_switches(&mut self, event_name: &str, switches: &[u32]) -> bool {
        !self.lookup_event_layers(event_name, switches).is_empty()
    }

    fn lookup_event_layers(&mut self, event_name: &str, switches: &[u32]) -> Vec<Vec<WwiseSourceRef>> {
        let key = (event_name.to_string(), switches.to_vec());
        if let Some(cached) = self.event_layers_cache.get(&key) {
            return cached.clone();
        }
        let layers = self
            .store
            .as_ref()
            .map(|store| store.resolve_event_action_layers_with_switches(event_name, switches))
            .unwrap_or_default();
        if !layers.is_empty() {
            while self.event_layers_cache.len() >= MAX_CACHED_EVENTS {
                if let Some(old) = self.event_cache_order.pop_front() {
                    self.event_layers_cache.remove(&old);
                } else {
                    break;
                }
            }
            self.event_cache_order.push_back(key.clone());
            self.event_layers_cache.insert(key, layers.clone());
        }
        layers
    }

    fn resolve_and_decode_next_layers(&mut self, event_name: &str, switches: &[u32]) -> Vec<Arc<PcmClip>> {
        let layers = self.lookup_event_layers(event_name, switches);
        if layers.is_empty() {
            return Vec::new();
        }
        // Deterministic round-robin across container variations (random container rule is UNVERIFIED).
        let pick = self.pick_counter as usize;
        self.pick_counter = self.pick_counter.wrapping_add(1);
        let mut chosen_clips = Vec::with_capacity(layers.len());
        let mut used_sources: Vec<WwiseSourceRef> = Vec::with_capacity(layers.len());
        for layer in layers {
            if layer.is_empty() {
                continue;
            }
            let start = pick % layer.len();
            for offset in 0..layer.len() {
                let candidate = layer[(start + offset) % layer.len()];
                if used_sources.contains(&candidate) {
                    continue;
                }
                if let Some(clip) = self.load_or_decode_clip(candidate) {
                    used_sources.push(candidate);
                    chosen_clips.push(clip);
                    break;
                }
            }
        }
        chosen_clips
    }

    fn load_or_decode_clip(&mut self, src: WwiseSourceRef) -> Option<Arc<PcmClip>> {
        if let Some(clip) = self.clip_cache.get(&src) {
            return Some(Arc::clone(clip));
        }
        let store = self.store.as_ref()?;
        let wem = store.read_wem(&src).ok()?;
        let decoded = decode_wem_to_pcm(&wem).ok()?;
        let ready = Arc::new(decoded.to_stereo_at_rate(self.output_sample_rate));
        let clip_bytes = ready.samples.len().saturating_mul(std::mem::size_of::<f32>());
        if clip_bytes <= MAX_CACHED_CLIP_BYTES {
            while self.clip_cache.len() >= MAX_CACHED_CLIPS
                || self.clip_cache_bytes.saturating_add(clip_bytes) > MAX_CACHED_CLIP_BYTES
            {
                let Some(evict) = self.clip_cache_order.pop_front() else {
                    break;
                };
                if let Some(removed) = self.clip_cache.remove(&evict) {
                    let removed_bytes = removed.samples.len().saturating_mul(std::mem::size_of::<f32>());
                    self.clip_cache_bytes = self.clip_cache_bytes.saturating_sub(removed_bytes);
                }
            }
            self.clip_cache.insert(src, Arc::clone(&ready));
            self.clip_cache_order.push_back(src);
            self.clip_cache_bytes = self.clip_cache_bytes.saturating_add(clip_bytes);
        }
        Some(ready)
    }
}

fn open_optional_output_stream() -> (Option<cpal::Stream>, Arc<Mutex<AudioMixer>>, u32) {
    let host = cpal::default_host();
    let Some(device) = host.default_output_device() else {
        return (None, Arc::new(Mutex::new(AudioMixer::new(DEFAULT_HEADLESS_SAMPLE_RATE))), DEFAULT_HEADLESS_SAMPLE_RATE);
    };
    let Ok(supported) = device.default_output_config() else {
        return (None, Arc::new(Mutex::new(AudioMixer::new(DEFAULT_HEADLESS_SAMPLE_RATE))), DEFAULT_HEADLESS_SAMPLE_RATE);
    };
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let sample_rate = config.sample_rate.max(1);
    let channels = usize::from(config.channels.max(1));
    let mixer = Arc::new(Mutex::new(AudioMixer::new(sample_rate)));

    let err_fn = |_err: cpal::Error| {
        // Audio callback errors degrade silently; never panic on device disconnect.
    };

    let stream_res = match sample_format {
        SampleFormat::F32 => {
            let mixer_cb = Arc::clone(&mixer);
            device.build_output_stream(
                config,
                move |data: &mut [f32], _| {
                    if let Ok(mut m) = mixer_cb.lock() {
                        m.mix_into_channels(data, channels);
                    } else {
                        for s in data.iter_mut() {
                            *s = 0.0;
                        }
                    }
                },
                err_fn,
                None,
            )
        }
        SampleFormat::I16 => {
            let mixer_cb = Arc::clone(&mixer);
            let mut scratch = Vec::with_capacity(4096);
            device.build_output_stream(
                config,
                move |data: &mut [i16], _| {
                    scratch.resize(data.len(), 0.0);
                    if let Ok(mut m) = mixer_cb.lock() {
                        m.mix_into_channels(&mut scratch, channels);
                    } else {
                        scratch.fill(0.0);
                    }
                    for (dst, &src) in data.iter_mut().zip(&scratch) {
                        let scaled = (src.clamp(-1.0, 1.0) * 32_767.0).round();
                        *dst = scaled as i16;
                    }
                },
                err_fn,
                None,
            )
        }
        SampleFormat::U16 => {
            let mixer_cb = Arc::clone(&mixer);
            let mut scratch = Vec::with_capacity(4096);
            device.build_output_stream(
                config,
                move |data: &mut [u16], _| {
                    scratch.resize(data.len(), 0.0);
                    if let Ok(mut m) = mixer_cb.lock() {
                        m.mix_into_channels(&mut scratch, channels);
                    } else {
                        scratch.fill(0.0);
                    }
                    for (dst, &src) in data.iter_mut().zip(&scratch) {
                        let scaled = ((src.clamp(-1.0, 1.0) * 0.5 + 0.5) * 65_535.0).round();
                        *dst = scaled as u16;
                    }
                },
                err_fn,
                None,
            )
        }
        _ => return (None, mixer, sample_rate),
    };

    match stream_res {
        Ok(stream) => {
            if stream.play().is_ok() {
                (Some(stream), mixer, sample_rate)
            } else {
                (None, mixer, sample_rate)
            }
        }
        Err(_) => (None, mixer, sample_rate),
    }
}

/// Ground material category used to route map-default footstep audio cues (**UNVERIFIED** host stand-in;
/// BL2 uses per-triangle `PhysicalMaterial` traces to set Wwise's `Ground_Textures` switch dynamically).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FootstepSurface {
    Concrete,
    Metal,
    Snow,
    Dirt,
}

/// Maps a Borderlands 2 map package or display name to a default [`FootstepSurface`] (**UNVERIFIED** host stand-in).
///
/// - Snowy / glacial maps (`Ice_P`, `Glacial_P`, `SouthernShelf_P`, plus `Frostburn` / `Tundra`) -> [`FootstepSurface::Snow`]
/// - Sanctuary (`Sanctuary_P`, `SanctuaryAir_P`) -> [`FootstepSurface::Concrete`]
/// - Hyperion / metallic maps (`Hyperion`, `Opportunity`, `HypInterlude_P`) -> [`FootstepSurface::Metal`]
/// - All other maps -> [`FootstepSurface::Dirt`]
pub fn footstep_surface_for_map(map_name: &str) -> FootstepSurface {
    let trimmed = map_name.trim();
    let stem = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed);
    let lower = stem.to_ascii_lowercase();
    let lower = lower.strip_suffix(".upk").unwrap_or(&lower);

    if lower == "ice_p"
        || lower == "ice"
        || lower.starts_with("ice_")
        || lower.contains("glacial")
        || lower.contains("southernshelf")
        || lower.contains("southern_shelf")
        || lower.contains("frostburn")
        || lower.contains("tundra")
    {
        FootstepSurface::Snow
    } else if lower.contains("sanctuary") {
        FootstepSurface::Concrete
    } else if lower.contains("hyperion")
        || lower.contains("opportunity")
        || lower.starts_with("hyp")
    {
        FootstepSurface::Metal
    } else {
        FootstepSurface::Dirt
    }
}

/// Maps a [`FootstepSurface`] to its corresponding [`cues::PlayAudioCue`] variant (**UNVERIFIED** host stand-in).
pub const fn footstep_cue_for_surface(surface: FootstepSurface) -> cues::PlayAudioCue {
    match surface {
        FootstepSurface::Concrete => cues::PlayAudioCue::Footstep,
        FootstepSurface::Metal => cues::PlayAudioCue::FootstepMetal,
        FootstepSurface::Snow => cues::PlayAudioCue::FootstepSnow,
        FootstepSurface::Dirt => cues::PlayAudioCue::FootstepDirt,
    }
}

/// Maps a Borderlands 2 map package or display name to its default looping ambient [`cues::PlayAudioCue`], if one
/// is currently wired (**UNVERIFIED** host stand-in).
pub fn ambient_cue_for_map(map_name: &str) -> Option<cues::PlayAudioCue> {
    if map_name.trim().to_ascii_lowercase().contains("sanctuary") {
        Some(cues::PlayAudioCue::SanctuaryAmbience)
    } else {
        None
    }
}

/// Maps any of Borderlands 2's 6 Vault Hunter class keys (or character/internal class names) to an action-skill
/// activation [`cues::PlayAudioCue`] (**UNVERIFIED** host stand-in routing).
///
/// - `Siren` / `Maya` -> [`cues::PlayAudioCue::PhaselockCast`]
/// - `Commando` / `Axton` / `Soldier` -> [`cues::PlayAudioCue::ActionSkillTurretDeploy`]
/// - `Assassin` / `Zer0` / `Zero` -> [`cues::PlayAudioCue::ActionSkillCloak`]
/// - `Gunzerker` / `Salvador` / `Mercenary` -> [`cues::PlayAudioCue::WeaponEquip`] (dual-wield draw stand-in)
/// - `Mechromancer` / `Gaige` / `Tulip` -> [`cues::PlayAudioCue::ActionSkillTurretDeploy`] (Deathtrap deploy stand-in)
/// - `Psycho` / `Krieg` / `Lilac` -> [`cues::PlayAudioCue::MeleeSwing`] (Buzz Axe Rampage stand-in)
/// - Unknown / fallback -> [`cues::PlayAudioCue::PhaselockCast`]
pub fn action_skill_cue_for_class(class_key: &str) -> cues::PlayAudioCue {
    let lower = class_key.trim().to_ascii_lowercase();
    if lower.contains("siren") || lower.contains("maya") {
        cues::PlayAudioCue::PhaselockCast
    } else if lower.contains("commando") || lower.contains("axton") || lower.contains("soldier") {
        cues::PlayAudioCue::ActionSkillTurretDeploy
    } else if lower.contains("assassin") || lower.contains("zer0") || lower == "zero" {
        cues::PlayAudioCue::ActionSkillCloak
    } else if lower.contains("gunzerker") || lower.contains("salvador") || lower.contains("mercenary") {
        cues::PlayAudioCue::WeaponEquip
    } else if lower.contains("mechromancer") || lower.contains("gaige") || lower.contains("tulip") {
        cues::PlayAudioCue::ActionSkillTurretDeploy
    } else if lower.contains("psycho") || lower.contains("krieg") || lower.contains("lilac") {
        cues::PlayAudioCue::MeleeSwing
    } else {
        cues::PlayAudioCue::PhaselockCast
    }
}

pub mod cues;

#[cfg(test)]
mod tests;
