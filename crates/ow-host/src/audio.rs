//! Real-time Wwise `.wem` audio decoder, software stereo mixer, and `cpal` output engine.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Lanes `A1` (`lane/a1-wwise-audio-crates`), `WA2`
//! (`lane/wa2-wwise-combat-shield-ffyl-and-spatial-audio`), `WD8`
//! (`lane/wd8-combat-surface-and-ambient-audio`), `STORY-A2` (`lane/story-a2-wwise-vo-dialog-audio`),
//! `W2-AUDIO-LOC` (`lane/w2-shelf-audio-and-localization`), `WD-6`
//! (`lane/wd-6-audio-spatial-music-v3`), and `P5-13` (`lane/p5-13-wwise-eyerip-loot-combat-audio`).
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

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::io::Cursor;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use lewton::inside_ogg::OggStreamReader;
use lewton::samples::InterleavedSamples;
use ow_assets::sound_volumes::compute_sound_volume_occlusion as compute_sound_volume_occlusion_impl;
use ow_assets::wwise::{
    SWITCH_FIRST_PERSON, WwiseAudioStore, WwiseError, WwiseLayerMeta, WwiseSourceRef,
    WwiseVoCatalog, fnv1_32, parse_wem_header,
};

pub use ow_assets::sound_volumes::{
    DEFAULT_DIFFERENT_ROOM_OCCLUSION, DEFAULT_INDOOR_OUTDOOR_OCCLUSION,
    compute_sound_volume_occlusion,
};
use ow_core::num::{cos_f64, exp_f64, ln_f64, sin_f64, sqrt_f64};
use ww2ogg::{CodebookLibrary, ForcePacketFormat, WwiseRiffVorbis};

/// Maximum number of concurrent one-shot voices in [`AudioMixer`].
pub const MAX_ONESHOT_VOICES: usize = 32;

/// Maximum number of concurrent named looping ambience voices in [`AudioMixer`]
/// (sized for dual-slot music + map ambient bed + up to 8 3D `AkAmbientSound` emitters).
pub const MAX_LOOP_VOICES: usize = 16;

/// Maximum number of decoded [`PcmClip`]s retained in [`AudioEngine`]'s clip cache.
pub const MAX_CACHED_CLIPS: usize = 256;

/// Maximum decoded PCM sample memory (bytes) retained in [`AudioEngine`]'s clip cache (96 MiB;
/// **UNVERIFIED** host budget sized so Glacial/Sanctuary music, Eye-Rip/titlecard stems, and hot combat/loot clips
/// coexist without evicting prewarmed story cues).
pub const MAX_CACHED_CLIP_BYTES: usize = 96 * 1024 * 1024;

/// Maximum number of resolved event-name lookups cached in [`AudioEngine`].
pub const MAX_CACHED_EVENTS: usize = 1024;

/// Maximum number of pending dialogue lines buffered in [`DialogQueueState`].
pub const MAX_DIALOG_QUEUE_LEN: usize = 32;

/// Maximum number of decoded VO/ECHO clips retained in [`AudioEngine`]'s dialogue clip cache.
pub const MAX_CACHED_VO_CLIPS: usize = 64;

/// Maximum decoded VO/ECHO PCM memory (bytes) retained in [`AudioEngine`]'s dialogue clip cache (32 MiB).
pub const MAX_CACHED_VO_BYTES: usize = 32 * 1024 * 1024;

/// Bounded request queue capacity for [`AudioEngine`]'s background decode worker (**UNVERIFIED** host tuning).
pub const ASYNC_DECODE_QUEUE_CAPACITY: usize = 256;

/// Default cap on background `.wem` decode submissions dispatched per frame so bursts of uncached world/loot/combat
/// cues never stall the main thread or flood the decode worker (**UNVERIFIED** host tuning).
pub const MAX_DECODE_SUBMISSIONS_PER_FRAME: usize = 8;

/// Bounded overflow queue capacity for background decode jobs deferred past [`MAX_DECODE_SUBMISSIONS_PER_FRAME`]
/// (**UNVERIFIED** host tuning).
const MAX_DEFERRED_DECODE_JOBS: usize = 64;

/// Maximum staleness window (seconds) for deferred async one-shot playback requests before they are dropped
/// (**UNVERIFIED** host tuning).
pub const ASYNC_PLAYBACK_STALENESS_SEC: f64 = 0.5;

/// Extended staleness window (seconds) for deferred async 2D cinematic stems (`Ak_Play_Cin_*`, e.g.
/// `Ak_Play_Cin_Claptrap_Eye_Stolen` 14.52 s and `Ak_Play_Cin_Titlecard_Knuckledragger` 16.17 s streamed `.wem`
/// blobs in `Audio_Streaming.pck`) so a cold decode never drops silently (**UNVERIFIED** host tuning).
pub const ASYNC_CINEMATIC_PLAYBACK_STALENESS_SEC: f64 = 4.0;

/// Maximum inline Wwise switch IDs stored in stack-allocated lookup keys (covers all observed BL2 switch pairs
/// with zero heap allocation on cache hits; **UNVERIFIED** host tuning).
const INLINE_SWITCH_CAP: usize = 4;

/// Maximum simultaneous Play-action layers handled on the stack during cache-hit playback with zero heap
/// allocation (**UNVERIFIED** host tuning).
const INLINE_LAYER_CAP: usize = 4;

/// Maximum number of deferred one-shot playback requests waiting for async decode (**UNVERIFIED** host tuning).
const MAX_PENDING_ONESHOTS: usize = 64;

/// Maximum number of permanently failed decode keys remembered to avoid repeated failed disk reads
/// (**UNVERIFIED** host tuning).
const MAX_FAILED_DECODE_KEYS: usize = 512;

/// Music ducking gain applied while a voice-over or ECHO line is active (**UNVERIFIED** host tuning).
pub const DIALOG_DUCK_GAIN: f32 = 0.55;

/// Gentler ambient-bed ducking gain applied while a voice-over or ECHO line is active so the blizzard
/// soundscape stays audibly present underneath dialogue (**UNVERIFIED** host tuning).
pub const AMBIENCE_DIALOG_DUCK_GAIN: f32 = 0.70;

/// Attack duration (seconds) for music/ambient ducking when dialogue begins (**UNVERIFIED** host tuning).
pub const DIALOG_DUCK_ATTACK_SEC: f32 = 0.08;

/// Release duration (seconds) for music/ambient ducking returning to `1.0` when dialogue ends (**UNVERIFIED** host tuning).
pub const DIALOG_DUCK_RELEASE_SEC: f32 = 0.35;

/// Target linear ducking gain (`-4.5 dB` ~= `0.5957`, rounded to `0.60x`) applied to Music,
/// `WorldAmbient`, and `FootstepFoley` voices whenever any [`VoicePriority::Dialogue`] voice is
/// active (**UNVERIFIED** host DSP tuning).
pub const DIALOGUE_PRIORITY_DUCK_GAIN: f32 = 0.60;

/// Fast attack duration (seconds) for [`DialogueDuckEnvelope`] when a [`VoicePriority::Dialogue`]
/// voice begins (**UNVERIFIED** host DSP tuning).
pub const DIALOGUE_PRIORITY_DUCK_ATTACK_SEC: f32 = 0.08;

/// Smooth release duration (seconds) for [`DialogueDuckEnvelope`] returning to `1.0` after all
/// [`VoicePriority::Dialogue`] voices finish (**UNVERIFIED** host DSP tuning).
pub const DIALOGUE_PRIORITY_DUCK_RELEASE_SEC: f32 = 0.45;

/// Zero-allocation, denormal-flushed, click-free per-sample ducking envelope for ECHO / Dialogue
/// voice priority ducking (`-4.5 dB` / `0.60x`, `0.08 s` attack, `0.45 s` release; **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DialogueDuckEnvelope {
    gain: f32,
}

impl Default for DialogueDuckEnvelope {
    fn default() -> Self {
        Self::new()
    }
}

impl DialogueDuckEnvelope {
    /// Creates an idle envelope at unity gain (`1.0`).
    pub const fn new() -> Self {
        Self { gain: 1.0 }
    }

    /// Returns the current linear gain in `[DIALOGUE_PRIORITY_DUCK_GAIN, 1.0]`.
    #[inline]
    pub const fn gain(&self) -> f32 {
        self.gain
    }

    /// Resets the envelope immediately to unity (`1.0`).
    #[inline]
    pub fn reset(&mut self) {
        self.gain = 1.0;
    }

    /// Advances the envelope by `dt_sec` seconds with zero heap allocations, denormal flushing,
    /// and strict NaN/Inf/non-positive `dt_sec` guards (**UNVERIFIED** linear dB-target ramp).
    #[inline]
    pub fn step(&mut self, dialogue_active: bool, dt_sec: f32) -> f32 {
        let cur = if self.gain.is_finite() {
            self.gain.clamp(DIALOGUE_PRIORITY_DUCK_GAIN, 1.0)
        } else {
            1.0
        };
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            self.gain = cur;
            return cur;
        }
        let span = 1.0 - DIALOGUE_PRIORITY_DUCK_GAIN;
        let next = if dialogue_active {
            let delta = flush_denormal((span / DIALOGUE_PRIORITY_DUCK_ATTACK_SEC) * dt_sec);
            (cur - delta).max(DIALOGUE_PRIORITY_DUCK_GAIN)
        } else {
            let delta = flush_denormal((span / DIALOGUE_PRIORITY_DUCK_RELEASE_SEC) * dt_sec);
            (cur + delta).min(1.0)
        };
        self.gain = if next.is_finite() {
            next.clamp(DIALOGUE_PRIORITY_DUCK_GAIN, 1.0)
        } else {
            1.0
        };
        self.gain
    }
}

/// Fallback dialogue display duration (seconds) when a request specifies a non-positive or non-finite fallback
/// (**UNVERIFIED** host stand-in).
pub const DEFAULT_DIALOG_FALLBACK_SEC: f32 = 2.5;

/// Minimum allowed dialogue duration in seconds.
const MIN_DIALOG_DURATION_SEC: f32 = 0.05;

/// Maximum allowed fallback dialogue duration in seconds.
const MAX_DIALOG_FALLBACK_SEC: f32 = 120.0;

/// 1-pole high-pass cutoff (Hz) for the optional ECHO radio filter (**UNVERIFIED** host DSP polish).
const ECHO_HP_CUTOFF_HZ: f64 = 300.0;

/// 1-pole low-pass split frequency (Hz) used to isolate upper-mid vocal presence (**UNVERIFIED** host DSP polish).
const ECHO_PRESENCE_SPLIT_HZ: f64 = 1_800.0;

/// Gentle upper-mid presence boost gain for the ECHO radio filter (**UNVERIFIED** host DSP polish).
const ECHO_PRESENCE_BOOST: f64 = 0.35;

/// 1-pole high-frequency rolloff (Hz) for the ECHO radio filter (**UNVERIFIED** host DSP polish).
const ECHO_HF_ROLLOFF_HZ: f64 = 6_000.0;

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

/// Flushes non-finite (`NaN`/`Inf`) and subnormal/denormal values (`|x| < 1e-20`) to exact `0.0`
/// so real-time feedback DSP loops never poison the audio stream or incur denormal CPU spikes.
#[inline]
fn flush_denormal(x: f32) -> f32 {
    if !x.is_finite() || x.abs() < 1e-20 {
        0.0
    } else {
        x
    }
}

/// Time constant (seconds) for smooth per-sample doorway transitions of indoor reverb wet mix and
/// low-pass filter cutoffs inside [`IndoorReverbProcessor`] (**UNVERIFIED** host DSP tuning).
pub const INDOOR_REVERB_RAMP_TAU_SEC: f32 = 0.080;

/// Default exponential smoothing time constant (seconds) for [`apply_acoustic_zone_transition`]
/// across indoor/outdoor zone boundaries (**UNVERIFIED** host DSP tuning).
pub const DEFAULT_ACOUSTIC_ZONE_TRANSITION_TAU_SEC: f32 = 0.25;

/// Maximum per-step `dt` (seconds) accepted by [`apply_acoustic_zone_transition`] so frame hitches
/// or non-finite spikes never produce discontinuous acoustic jumps or NaN feedback (**UNVERIFIED**).
pub const MAX_ACOUSTIC_TRANSITION_DT_SEC: f32 = 0.1;

/// First-Hour acoustic environment zone presets mapping Windshear Waste, Southern Shelf, and
/// Sanctuary outdoor/interior spaces to bounded [`IndoorAcousticParams`] (**UNVERIFIED** host DSP
/// tuning against running `Borderlands2.exe`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FirstHourAcousticZone {
    /// Open outdoor snowstorm / exterior wasteland (`wet = 0.0`, full-bandwidth bypass).
    #[default]
    OutdoorBlizzard,
    /// Claptrap's Place — ice cave & corrugated metal shelter (resonant cave/metal tail, strong wind muffle).
    IndoorCaveMetal,
    /// Liar's Berg shacks & Captain Flynt's ironclad ship (tight wood/metal reflections, warm wind muffle).
    IndoorShackShip,
    /// Sanctuary interiors — Moxxi's, Marcus Munitions, Scooter's, Raiders HQ (intimate room reverb, muffled street).
    IndoorSanctuaryInterior,
}

impl FirstHourAcousticZone {
    /// Returns the host-tuned [`IndoorAcousticParams`] for this First-Hour zone (**UNVERIFIED**).
    pub const fn acoustic_params(self) -> IndoorAcousticParams {
        match self {
            FirstHourAcousticZone::OutdoorBlizzard => IndoorAcousticParams {
                preset: AudioReverbPreset::OutdoorDry,
                wet: 0.0,
                feedback: 0.0,
                damping: 0.0,
                lpf_cutoff_hz: 20_000.0,
                outdoor_ambient_muffle_hz: 20_000.0,
            },
            FirstHourAcousticZone::IndoorCaveMetal => IndoorAcousticParams {
                preset: AudioReverbPreset::CaveIce,
                wet: 0.34,
                feedback: 0.76,
                damping: 0.22,
                lpf_cutoff_hz: 8_200.0,
                outdoor_ambient_muffle_hz: 950.0,
            },
            FirstHourAcousticZone::IndoorShackShip => IndoorAcousticParams {
                preset: AudioReverbPreset::MetalShip,
                wet: 0.28,
                feedback: 0.68,
                damping: 0.26,
                lpf_cutoff_hz: 8_600.0,
                outdoor_ambient_muffle_hz: 1_150.0,
            },
            FirstHourAcousticZone::IndoorSanctuaryInterior => IndoorAcousticParams {
                preset: AudioReverbPreset::SmallRoom,
                wet: 0.22,
                feedback: 0.58,
                damping: 0.42,
                lpf_cutoff_hz: 6_800.0,
                outdoor_ambient_muffle_hz: 1_350.0,
            },
        }
    }

    /// Underlying [`AudioReverbPreset`] category for this zone.
    pub const fn reverb_preset(self) -> AudioReverbPreset {
        self.acoustic_params().preset
    }

    /// Concise diagnostic label for this First-Hour acoustic zone.
    pub const fn label(self) -> &'static str {
        match self {
            FirstHourAcousticZone::OutdoorBlizzard => "outdoor_blizzard",
            FirstHourAcousticZone::IndoorCaveMetal => "indoor_cave_metal",
            FirstHourAcousticZone::IndoorShackShip => "indoor_shack_ship",
            FirstHourAcousticZone::IndoorSanctuaryInterior => "indoor_sanctuary_interior",
        }
    }

    /// Classifies a zone or map/volume hint string into a [`FirstHourAcousticZone`] (**UNVERIFIED**).
    pub fn from_zone_hint(zone_hint: Option<&str>) -> Self {
        let Some(raw) = zone_hint.map(str::trim).filter(|s| !s.is_empty()) else {
            return FirstHourAcousticZone::OutdoorBlizzard;
        };
        let lower = raw.to_ascii_lowercase();
        if lower == "none"
            || lower == "dry"
            || lower == "off"
            || lower.contains("outdoor")
            || lower.contains("exterior")
            || lower.contains("blizzard")
            || lower.contains("open_air")
            || lower.contains("ext_")
        {
            return FirstHourAcousticZone::OutdoorBlizzard;
        }
        if lower.contains("claptrap")
            || lower.contains("cave")
            || lower.contains("ice")
            || lower.contains("glacier")
            || lower.contains("igloo")
            || lower.contains("cavern")
            || lower.contains("tunnel")
        {
            return FirstHourAcousticZone::IndoorCaveMetal;
        }
        if lower.contains("flynt")
            || lower.contains("ship")
            || lower.contains("liar")
            || lower.contains("berg")
            || lower.contains("shack")
            || lower.contains("hull")
            || lower.contains("metal")
            || lower.contains("cabin")
            || lower.contains("boiler")
        {
            return FirstHourAcousticZone::IndoorShackShip;
        }
        if lower.contains("sanctuary")
            || lower.contains("moxxi")
            || lower.contains("marcus")
            || lower.contains("raider")
            || lower.contains("hq")
            || lower.contains("scooter")
            || lower.contains("tannis")
            || lower.contains("clinic")
            || lower.contains("shop")
            || lower.contains("bar")
            || lower.contains("room")
            || lower.contains("interior")
            || lower.contains("indoor")
        {
            return FirstHourAcousticZone::IndoorSanctuaryInterior;
        }
        FirstHourAcousticZone::OutdoorBlizzard
    }
}

#[inline]
fn log_lerp_hz(current_hz: f32, target_hz: f32, alpha: f32) -> f32 {
    let cur = f64::from(current_hz.clamp(400.0, 20_000.0));
    let tgt = f64::from(target_hz.clamp(400.0, 20_000.0));
    let a = f64::from(alpha.clamp(0.0, 1.0));
    let interpolated = exp_f64(ln_f64(cur) + (ln_f64(tgt) - ln_f64(cur)) * a);
    if interpolated.is_finite() {
        (interpolated as f32).clamp(400.0, 20_000.0)
    } else {
        target_hz.clamp(400.0, 20_000.0)
    }
}

/// Smoothly advances `current` [`IndoorAcousticParams`] toward `target_zone`'s acoustic preset
/// using a `dt`-clamped exponential smoothing step (`dt_sec` sanitized & clamped to
/// `0.0..=MAX_ACOUSTIC_TRANSITION_DT_SEC`, `tau_sec` sanitized & clamped to `>= 1e-4` s;
/// **UNVERIFIED** host DSP tuning).
///
/// Low-pass filter cutoffs (`lpf_cutoff_hz`, `outdoor_ambient_muffle_hz`) interpolate in log-Hz
/// space for perceptually even octave sweeps without clicks or snaps. Non-finite inputs never
/// panic and always yield strictly bounded, finite [`IndoorAcousticParams`].
pub fn apply_acoustic_zone_transition(
    current: IndoorAcousticParams,
    target_zone: FirstHourAcousticZone,
    dt_sec: f32,
    tau_sec: f32,
) -> IndoorAcousticParams {
    let cur = current.sanitized();
    let tgt = target_zone.acoustic_params().sanitized();
    if !dt_sec.is_finite() || dt_sec <= 0.0 {
        return cur;
    }
    let dt = dt_sec.clamp(0.0, MAX_ACOUSTIC_TRANSITION_DT_SEC);
    let tau = if tau_sec.is_finite() && tau_sec > 0.0 {
        tau_sec.clamp(1e-4, 60.0)
    } else {
        DEFAULT_ACOUSTIC_ZONE_TRANSITION_TAU_SEC
    };
    let alpha = (1.0 - exp_f64(-f64::from(dt) / f64::from(tau))).clamp(0.0, 1.0) as f32;

    let wet = ramp_toward(cur.wet, tgt.wet, alpha);
    let feedback = ramp_toward(cur.feedback, tgt.feedback, alpha);
    let damping = ramp_toward(cur.damping, tgt.damping, alpha);
    let lpf_cutoff_hz = {
        let next = log_lerp_hz(cur.lpf_cutoff_hz, tgt.lpf_cutoff_hz, alpha);
        if (next - tgt.lpf_cutoff_hz).abs() <= 0.5 {
            tgt.lpf_cutoff_hz
        } else {
            next
        }
    };
    let outdoor_ambient_muffle_hz = {
        let next = log_lerp_hz(
            cur.outdoor_ambient_muffle_hz,
            tgt.outdoor_ambient_muffle_hz,
            alpha,
        );
        if (next - tgt.outdoor_ambient_muffle_hz).abs() <= 0.5 {
            tgt.outdoor_ambient_muffle_hz
        } else {
            next
        }
    };

    let preset = if wet <= 1e-4 && tgt.preset == AudioReverbPreset::OutdoorDry {
        AudioReverbPreset::OutdoorDry
    } else {
        tgt.preset
    };

    IndoorAcousticParams {
        preset,
        wet,
        feedback,
        damping,
        lpf_cutoff_hz,
        outdoor_ambient_muffle_hz,
    }
    .sanitized()
}

/// Acoustic environment preset mapped from cooked `WwiseSoundVolume::reverb_effect` names
/// (**UNVERIFIED** host DSP mapping; BL2's Wwise `AkAuxBus` / RoomVerb RTPC presets are not
/// modelled directly).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AudioReverbPreset {
    /// Open outdoor / dry bypass (`wet = 0.0`, no reverb or outdoor muffling applied).
    #[default]
    OutdoorDry,
    /// Small interior room, shack, cabin, shop, or Sanctuary room (`wet = 0.22`, warm damping).
    SmallRoom,
    /// Ice cave, cavern, tunnel, igloo, or mine interior (`wet = 0.34`, longer resonant tail).
    CaveIce,
    /// Metal ship hull, cargo hold, boiler, factory, or warehouse (`wet = 0.30`, brighter reflections).
    MetalShip,
    /// Large hall, chamber, arena, vault, or HQ interior (`wet = 0.36`, spacious decay).
    LargeHall,
}

/// Real-time indoor reverb and low-pass muffling parameters consumed by [`IndoorReverbProcessor`]
/// (**UNVERIFIED** host DSP tuning against running `Borderlands2.exe`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IndoorAcousticParams {
    pub preset: AudioReverbPreset,
    /// Wet reverb mix level in `0.0..=0.85` (`0.0` = dry bypass; **UNVERIFIED**).
    pub wet: f32,
    /// Schroeder comb filter feedback gain in `0.0..=0.92` (**UNVERIFIED**).
    pub feedback: f32,
    /// High-frequency comb damping factor in `0.0..=0.95` (**UNVERIFIED**).
    pub damping: f32,
    /// One-pole low-pass cutoff (Hz) applied to the indoor reverb tail (**UNVERIFIED**).
    pub lpf_cutoff_hz: f32,
    /// One-pole low-pass cutoff (Hz) applied to outdoor ambient wind beds while indoors (**UNVERIFIED**).
    pub outdoor_ambient_muffle_hz: f32,
}

impl Default for IndoorAcousticParams {
    fn default() -> Self {
        AudioReverbPreset::OutdoorDry.acoustic_params()
    }
}

impl AudioReverbPreset {
    /// Classifies a cooked `WwiseSoundVolume` `reverb_effect` string (case-insensitive substring match)
    /// into an [`AudioReverbPreset`]. Returns [`AudioReverbPreset::OutdoorDry`] for `None`, empty,
    /// or outdoor-only effect names (**UNVERIFIED** host heuristic).
    pub fn from_effect_name(effect_name: Option<&str>) -> Self {
        let Some(raw) = effect_name.map(str::trim).filter(|s| !s.is_empty()) else {
            return AudioReverbPreset::OutdoorDry;
        };
        let lower = raw.to_ascii_lowercase();

        let has_cave_ice = lower.contains("cave")
            || lower.contains("ice")
            || lower.contains("cavern")
            || lower.contains("tunnel")
            || lower.contains("grotto")
            || lower.contains("igloo")
            || lower.contains("glacier")
            || lower.contains("mine");
        let has_metal_ship = lower.contains("metal")
            || lower.contains("ship")
            || lower.contains("hull")
            || lower.contains("cargo")
            || lower.contains("boiler")
            || lower.contains("engine")
            || lower.contains("steel")
            || lower.contains("factory")
            || lower.contains("warehouse")
            || lower.contains("hangar")
            || lower.contains("flynt");
        let has_large_hall = lower.contains("hall")
            || lower.contains("large")
            || lower.contains("cathedral")
            || lower.contains("arena")
            || lower.contains("chamber")
            || lower.contains("vault")
            || lower.contains("hq")
            || lower.contains("big");
        let has_small_room = lower.contains("small")
            || lower.contains("room")
            || lower.contains("shack")
            || lower.contains("interior")
            || lower.contains("cabin")
            || lower.contains("house")
            || lower.contains("shop")
            || lower.contains("bar")
            || lower.contains("moxxi")
            || lower.contains("marcus")
            || lower.contains("scooter")
            || lower.contains("clinic")
            || lower.contains("office")
            || lower.contains("indoor")
            || lower.contains("shelter")
            || lower.contains("building")
            || lower.contains("med");

        let is_explicit_outdoor = lower == "none"
            || lower == "dry"
            || lower == "off"
            || lower.contains("outdoor")
            || lower.contains("exterior")
            || lower.contains("open_air")
            || lower.contains("blizzard")
            || lower.contains("ext_");

        if is_explicit_outdoor {
            return AudioReverbPreset::OutdoorDry;
        }
        if has_cave_ice {
            AudioReverbPreset::CaveIce
        } else if has_metal_ship {
            AudioReverbPreset::MetalShip
        } else if has_large_hall {
            AudioReverbPreset::LargeHall
        } else if has_small_room {
            AudioReverbPreset::SmallRoom
        } else if lower.contains("ext") {
            AudioReverbPreset::OutdoorDry
        } else {
            AudioReverbPreset::SmallRoom
        }
    }

    /// Returns the host-tuned [`IndoorAcousticParams`] for this preset (**UNVERIFIED** against running
    /// `Borderlands2.exe`).
    pub const fn acoustic_params(self) -> IndoorAcousticParams {
        match self {
            AudioReverbPreset::OutdoorDry => IndoorAcousticParams {
                preset: AudioReverbPreset::OutdoorDry,
                wet: 0.0,
                feedback: 0.0,
                damping: 0.0,
                lpf_cutoff_hz: 20_000.0,
                outdoor_ambient_muffle_hz: 20_000.0,
            },
            AudioReverbPreset::SmallRoom => IndoorAcousticParams {
                preset: AudioReverbPreset::SmallRoom,
                wet: 0.22,
                feedback: 0.58,
                damping: 0.42,
                lpf_cutoff_hz: 6_800.0,
                outdoor_ambient_muffle_hz: 1_350.0,
            },
            AudioReverbPreset::CaveIce => IndoorAcousticParams {
                preset: AudioReverbPreset::CaveIce,
                wet: 0.34,
                feedback: 0.78,
                damping: 0.25,
                lpf_cutoff_hz: 7_500.0,
                outdoor_ambient_muffle_hz: 950.0,
            },
            AudioReverbPreset::MetalShip => IndoorAcousticParams {
                preset: AudioReverbPreset::MetalShip,
                wet: 0.30,
                feedback: 0.72,
                damping: 0.18,
                lpf_cutoff_hz: 9_000.0,
                outdoor_ambient_muffle_hz: 1_100.0,
            },
            AudioReverbPreset::LargeHall => IndoorAcousticParams {
                preset: AudioReverbPreset::LargeHall,
                wet: 0.36,
                feedback: 0.80,
                damping: 0.30,
                lpf_cutoff_hz: 8_500.0,
                outdoor_ambient_muffle_hz: 1_200.0,
            },
        }
    }

    /// Concise diagnostic label for this preset.
    pub const fn label(self) -> &'static str {
        match self {
            AudioReverbPreset::OutdoorDry => "outdoor_dry",
            AudioReverbPreset::SmallRoom => "small_room",
            AudioReverbPreset::CaveIce => "cave_ice",
            AudioReverbPreset::MetalShip => "metal_ship",
            AudioReverbPreset::LargeHall => "large_hall",
        }
    }
}

impl IndoorAcousticParams {
    /// Clamps finite DSP parameters into stable operating bounds and resets non-finite values safely.
    pub fn sanitized(self) -> Self {
        let wet = if self.wet.is_finite() { self.wet.clamp(0.0, 0.85) } else { 0.0 };
        let feedback = if self.feedback.is_finite() { self.feedback.clamp(0.0, 0.92) } else { 0.0 };
        let damping = if self.damping.is_finite() { self.damping.clamp(0.0, 0.95) } else { 0.0 };
        let lpf_cutoff_hz = if self.lpf_cutoff_hz.is_finite() {
            self.lpf_cutoff_hz.clamp(400.0, 20_000.0)
        } else {
            20_000.0
        };
        let outdoor_ambient_muffle_hz = if self.outdoor_ambient_muffle_hz.is_finite() {
            self.outdoor_ambient_muffle_hz.clamp(400.0, 20_000.0)
        } else {
            20_000.0
        };
        Self {
            preset: self.preset,
            wet,
            feedback,
            damping,
            lpf_cutoff_hz,
            outdoor_ambient_muffle_hz,
        }
    }

    /// Resolves [`IndoorAcousticParams`] from an optional cooked `WwiseSoundVolume::reverb_effect` name.
    /// Returns dry bypass (`wet = 0.0`) when `effect_name` is `None` or outdoor-only (**UNVERIFIED**).
    pub fn from_effect_name(effect_name: Option<&str>) -> Self {
        AudioReverbPreset::from_effect_name(effect_name).acoustic_params()
    }
}

#[inline]
fn one_pole_lpf_alpha(cutoff_hz: f32, sample_rate: u32) -> f32 {
    if !cutoff_hz.is_finite() || cutoff_hz >= 19_500.0 || sample_rate == 0 {
        return 1.0;
    }
    let c = f64::from(cutoff_hz.clamp(200.0, 19_500.0));
    let dt = 1.0 / f64::from(sample_rate);
    let rc = 1.0 / (std::f64::consts::TAU * c);
    (dt / (rc + dt)).clamp(0.001, 1.0) as f32
}

#[inline]
fn scaled_delay_len(base_48k: usize, sample_rate: u32, cap: usize) -> usize {
    let scaled = ((base_48k as f64) * f64::from(sample_rate.max(1)) / 48_000.0).round() as usize;
    scaled.clamp(1, cap)
}

#[derive(Debug)]
struct FixedComb<const CAP: usize> {
    buf: [f32; CAP],
    len: usize,
    pos: usize,
    filter_store: f32,
}

impl<const CAP: usize> FixedComb<CAP> {
    fn new(len: usize) -> Self {
        Self {
            buf: [0.0; CAP],
            len: len.clamp(1, CAP),
            pos: 0,
            filter_store: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, input: f32, feedback: f32, damping: f32) -> f32 {
        let out = flush_denormal(self.buf[self.pos]);
        self.filter_store = flush_denormal(out * (1.0 - damping) + self.filter_store * damping);
        self.buf[self.pos] = flush_denormal(input + self.filter_store * feedback).clamp(-4.0, 4.0);
        self.pos += 1;
        if self.pos >= self.len {
            self.pos = 0;
        }
        out
    }

    fn clear(&mut self) {
        self.buf.fill(0.0);
        self.pos = 0;
        self.filter_store = 0.0;
    }
}

#[derive(Debug)]
struct FixedAllpass<const CAP: usize> {
    buf: [f32; CAP],
    len: usize,
    pos: usize,
}

impl<const CAP: usize> FixedAllpass<CAP> {
    fn new(len: usize) -> Self {
        Self {
            buf: [0.0; CAP],
            len: len.clamp(1, CAP),
            pos: 0,
        }
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        // Canonical Direct Form II unit-magnitude Schroeder allpass (**UNVERIFIED** host DSP):
        // H(z) = (-g + z^-N) / (1 - g * z^-N), |H(e^{jw})| == 1.0 at all frequencies including Nyquist.
        const ALLPASS_FEEDBACK: f32 = 0.5;
        let buf_out = flush_denormal(self.buf[self.pos]);
        let v = flush_denormal(flush_denormal(input) + buf_out * ALLPASS_FEEDBACK).clamp(-4.0, 4.0);
        let out = flush_denormal(buf_out - v * ALLPASS_FEEDBACK).clamp(-4.0, 4.0);
        self.buf[self.pos] = v;
        self.pos += 1;
        if self.pos >= self.len {
            self.pos = 0;
        }
        out
    }

    fn clear(&mut self) {
        self.buf.fill(0.0);
        self.pos = 0;
    }
}

/// Fixed-capacity Schroeder 4-comb + 2-allpass single-channel reverb bank (zero heap allocation
/// during audio processing; **UNVERIFIED** delay tap lengths).
#[derive(Debug)]
struct StereoReverbChannel {
    comb0: FixedComb<2560>,
    comb1: FixedComb<3072>,
    comb2: FixedComb<3584>,
    comb3: FixedComb<4096>,
    ap0: FixedAllpass<640>,
    ap1: FixedAllpass<1280>,
}

impl StereoReverbChannel {
    fn new(sample_rate: u32, stereo_spread_48k: usize) -> Self {
        Self {
            comb0: FixedComb::new(scaled_delay_len(1217 + stereo_spread_48k, sample_rate, 2560)),
            comb1: FixedComb::new(scaled_delay_len(1453 + stereo_spread_48k, sample_rate, 3072)),
            comb2: FixedComb::new(scaled_delay_len(1699 + stereo_spread_48k, sample_rate, 3584)),
            comb3: FixedComb::new(scaled_delay_len(1949 + stereo_spread_48k, sample_rate, 4096)),
            ap0: FixedAllpass::new(scaled_delay_len(241 + stereo_spread_48k, sample_rate, 640)),
            ap1: FixedAllpass::new(scaled_delay_len(521 + stereo_spread_48k, sample_rate, 1280)),
        }
    }

    #[inline]
    fn process(&mut self, input: f32, feedback: f32, damping: f32) -> f32 {
        let sum = self.comb0.process(input, feedback, damping)
            + self.comb1.process(input, feedback, damping)
            + self.comb2.process(input, feedback, damping)
            + self.comb3.process(input, feedback, damping);
        let diffused = self.ap0.process(sum * 0.25);
        flush_denormal(self.ap1.process(diffused))
    }

    fn clear(&mut self) {
        self.comb0.clear();
        self.comb1.clear();
        self.comb2.clear();
        self.comb3.clear();
        self.ap0.clear();
        self.ap1.clear();
    }
}

#[derive(Debug)]
struct IndoorReverbDsp {
    left: StereoReverbChannel,
    right: StereoReverbChannel,
}

/// Pre-allocated, lock-free, zero-heap-allocation-in-callback stereo indoor reverb + one-pole
/// low-pass muffling processor (**UNVERIFIED** host DSP tuning against running `Borderlands2.exe`).
///
/// Features:
/// - 4 parallel damped Schroeder comb filters + 2 series allpass diffusers per stereo channel
///   with a 23-sample stereo spread (`~0.48 ms` at 48 kHz);
/// - Smooth per-sample ramping of wet mix, feedback, damping, indoor LPF cutoff, and outdoor
///   ambient muffling cutoff so doorway transitions never click or pop;
/// - Bit-exact dry bypass when `OutdoorDry` has settled (`wet <= 1e-5` and bypass LPF);
/// - Strict [`flush_denormal`] guards on every state variable so `NaN`, `Inf`, and subnormals
///   can never poison the audio output stream.
#[derive(Debug)]
pub struct IndoorReverbProcessor {
    sample_rate: u32,
    target: IndoorAcousticParams,
    cur_wet: f32,
    cur_feedback: f32,
    cur_damping: f32,
    cur_lpf_alpha: f32,
    cur_outdoor_muffle_alpha: f32,
    target_lpf_alpha: f32,
    target_outdoor_muffle_alpha: f32,
    ramp_alpha: f32,
    lpf_state_l: f32,
    lpf_state_r: f32,
    ext_lpf_state_l: f32,
    ext_lpf_state_r: f32,
    was_bypassed: bool,
    dsp: Box<IndoorReverbDsp>,
}

impl IndoorReverbProcessor {
    /// Pre-allocates all fixed-size stereo delay lines once for `sample_rate` Hz in dry bypass mode.
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(1);
        let dt = 1.0 / f64::from(sr);
        let ramp_alpha = (dt / (f64::from(INDOOR_REVERB_RAMP_TAU_SEC) + dt)).clamp(1e-5, 1.0) as f32;
        Self {
            sample_rate: sr,
            target: IndoorAcousticParams::default(),
            cur_wet: 0.0,
            cur_feedback: 0.0,
            cur_damping: 0.0,
            cur_lpf_alpha: 1.0,
            cur_outdoor_muffle_alpha: 1.0,
            target_lpf_alpha: 1.0,
            target_outdoor_muffle_alpha: 1.0,
            ramp_alpha,
            lpf_state_l: 0.0,
            lpf_state_r: 0.0,
            ext_lpf_state_l: 0.0,
            ext_lpf_state_r: 0.0,
            was_bypassed: true,
            dsp: Box::new(IndoorReverbDsp {
                left: StereoReverbChannel::new(sr, 0),
                right: StereoReverbChannel::new(sr, 23),
            }),
        }
    }

    /// Sets the target [`IndoorAcousticParams`] (zero heap allocation; smooth per-sample ramp).
    pub fn set_params(&mut self, params: IndoorAcousticParams) {
        let clean = params.sanitized();
        self.target = clean;
        self.target_lpf_alpha = one_pole_lpf_alpha(clean.lpf_cutoff_hz, self.sample_rate);
        self.target_outdoor_muffle_alpha =
            one_pole_lpf_alpha(clean.outdoor_ambient_muffle_hz, self.sample_rate);
    }

    /// Sets the target preset by enum variant (zero heap allocation).
    pub fn set_preset(&mut self, preset: AudioReverbPreset) {
        self.set_params(preset.acoustic_params());
    }

    /// Resolves and sets the target preset from an optional `WwiseSoundVolume::reverb_effect` name.
    pub fn set_effect_name(&mut self, effect_name: Option<&str>) {
        self.set_params(IndoorAcousticParams::from_effect_name(effect_name));
    }

    /// Returns the currently targeted [`IndoorAcousticParams`].
    pub fn target_params(&self) -> IndoorAcousticParams {
        self.target
    }

    /// Returns the currently targeted [`AudioReverbPreset`].
    pub fn preset(&self) -> AudioReverbPreset {
        self.target.preset
    }

    /// Returns the current smoothed wet mix level (`0.0..=0.85`).
    pub fn current_wet(&self) -> f32 {
        self.cur_wet
    }

    /// Returns `true` when the processor is fully settled in dry outdoor bypass mode.
    #[inline]
    pub fn is_bypassed(&self) -> bool {
        self.target.wet <= 0.0
            && self.cur_wet <= 1e-5
            && self.target_lpf_alpha >= 0.9999
            && self.cur_lpf_alpha >= 0.9999
            && self.target_outdoor_muffle_alpha >= 0.9999
            && self.cur_outdoor_muffle_alpha >= 0.9999
    }

    /// Clears all delay buffers and filter states immediately.
    pub fn reset(&mut self) {
        self.dsp.left.clear();
        self.dsp.right.clear();
        self.lpf_state_l = 0.0;
        self.lpf_state_r = 0.0;
        self.ext_lpf_state_l = 0.0;
        self.ext_lpf_state_r = 0.0;
    }

    /// Processes a single stereo frame `(main_l, main_r)` plus outdoor ambient wind bed
    /// `(ext_amb_l, ext_amb_r)`, applying zero-allocation smooth doorway ramping, outdoor ambient
    /// low-pass muffling when indoors, and stereo Schroeder reverb.
    #[inline]
    pub fn process_frame(
        &mut self,
        main_l: f32,
        main_r: f32,
        ext_amb_l: f32,
        ext_amb_r: f32,
    ) -> (f32, f32) {
        let clean_main_l = flush_denormal(main_l).clamp(-4.0, 4.0);
        let clean_main_r = flush_denormal(main_r).clamp(-4.0, 4.0);
        let clean_ext_l = flush_denormal(ext_amb_l).clamp(-4.0, 4.0);
        let clean_ext_r = flush_denormal(ext_amb_r).clamp(-4.0, 4.0);

        if self.is_bypassed() {
            if !self.was_bypassed {
                self.reset();
                self.was_bypassed = true;
            }
            return (
                flush_denormal(clean_main_l + clean_ext_l).clamp(-1.0, 1.0),
                flush_denormal(clean_main_r + clean_ext_r).clamp(-1.0, 1.0),
            );
        }
        self.was_bypassed = false;

        let a = self.ramp_alpha;
        self.cur_wet = ramp_toward(self.cur_wet, self.target.wet, a);
        self.cur_feedback = ramp_toward(self.cur_feedback, self.target.feedback, a);
        self.cur_damping = ramp_toward(self.cur_damping, self.target.damping, a);
        self.cur_lpf_alpha = ramp_toward(self.cur_lpf_alpha, self.target_lpf_alpha, a);
        self.cur_outdoor_muffle_alpha =
            ramp_toward(self.cur_outdoor_muffle_alpha, self.target_outdoor_muffle_alpha, a);

        let muf_a = self.cur_outdoor_muffle_alpha;
        self.ext_lpf_state_l =
            flush_denormal(self.ext_lpf_state_l + muf_a * (clean_ext_l - self.ext_lpf_state_l));
        self.ext_lpf_state_r =
            flush_denormal(self.ext_lpf_state_r + muf_a * (clean_ext_r - self.ext_lpf_state_r));

        let dry_l = flush_denormal(clean_main_l + self.ext_lpf_state_l).clamp(-4.0, 4.0);
        let dry_r = flush_denormal(clean_main_r + self.ext_lpf_state_r).clamp(-4.0, 4.0);

        let wet_raw_l = self
            .dsp
            .left
            .process(dry_l * 0.5, self.cur_feedback, self.cur_damping);
        let wet_raw_r = self
            .dsp
            .right
            .process(dry_r * 0.5, self.cur_feedback, self.cur_damping);

        let lpf_a = self.cur_lpf_alpha;
        self.lpf_state_l = flush_denormal(self.lpf_state_l + lpf_a * (wet_raw_l - self.lpf_state_l));
        self.lpf_state_r = flush_denormal(self.lpf_state_r + lpf_a * (wet_raw_r - self.lpf_state_r));

        let wet = self.cur_wet;
        let dry_scale = 1.0 - wet * 0.35;
        let out_l = flush_denormal(dry_l * dry_scale + self.lpf_state_l * wet).clamp(-1.0, 1.0);
        let out_r = flush_denormal(dry_r * dry_scale + self.lpf_state_r * wet).clamp(-1.0, 1.0);
        (out_l, out_r)
    }
}

#[inline]
fn ramp_toward(current: f32, target: f32, alpha: f32) -> f32 {
    let next = (f64::from(current) + (f64::from(target) - f64::from(current)) * f64::from(alpha)) as f32;
    if !next.is_finite() || (next - target).abs() <= 1e-5 || next == current {
        target
    } else {
        next
    }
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

/// Minimum clip duration (seconds) eligible for seamless tail-to-head loop wrap crossfading (**UNVERIFIED**).
pub const SEAMLESS_LOOP_MIN_DURATION_SEC: f64 = 0.2;

/// Equal-power tail-to-head crossfade duration (seconds) folded into ambient loop clips to eliminate
/// sample-boundary clicks/thumps on short non-loop-tagged `.wem` beds such as `Ak_Play_Amb_Obj_Hologram_01`
/// (`0.736 s`) and `Ak_Play_Amb_Obj_Neon_Light_02` (`2.112 s`) (**UNVERIFIED** host tuning).
pub const SEAMLESS_LOOP_CROSSFADE_SEC: f64 = 0.035;

/// Prepares a copy of `clip` for seamless looping by folding the last `fade_frames` tail frames into
/// the first `fade_frames` head frames with an equal-power (`sin`/`cos`) overlap-add crossfade
/// (~`35 ms`, capped at `clip_frames / 8`; **UNVERIFIED** host tuning).
///
/// The original clip is never mutated; clips shorter than [`SEAMLESS_LOOP_MIN_DURATION_SEC`] (`0.2 s`)
/// or with invalid metadata are returned untouched. After folding, frame `0` begins at original frame
/// `N - fade_frames`, immediately continuing from the new final frame `N - fade_frames - 1` with zero
/// wrap discontinuity.
pub fn make_seamless_loop_clip(clip: &PcmClip) -> PcmClip {
    if clip.sample_rate == 0 || clip.channels == 0 || clip.samples.is_empty() {
        return clip.clone();
    }
    if clip.duration_seconds() < SEAMLESS_LOOP_MIN_DURATION_SEC {
        return clip.clone();
    }
    let ch = usize::from(clip.channels);
    let frames = clip.frame_count();
    let target_fade = (f64::from(clip.sample_rate) * SEAMLESS_LOOP_CROSSFADE_SEC).round() as usize;
    let fade_frames = target_fade.min(frames / 8);
    if fade_frames < 2 || frames <= fade_frames {
        return clip.clone();
    }
    let out_frames = frames - fade_frames;
    let mut out = Vec::with_capacity(out_frames * ch);
    for i in 0..fade_frames {
        let t = (i as f64) / (fade_frames as f64);
        let angle = t * std::f64::consts::FRAC_PI_2;
        let w_head = sin_f64(angle) as f32;
        let w_tail = cos_f64(angle) as f32;
        let head_base = i * ch;
        let tail_base = (out_frames + i) * ch;
        for c in 0..ch {
            let h_raw = clip.samples[head_base + c];
            let t_raw = clip.samples[tail_base + c];
            let h = if h_raw.is_finite() { h_raw } else { 0.0 };
            let tl = if t_raw.is_finite() { t_raw } else { 0.0 };
            out.push(h * w_head + tl * w_tail);
        }
    }
    for &s in &clip.samples[fade_frames * ch..out_frames * ch] {
        out.push(if s.is_finite() { s } else { 0.0 });
    }
    PcmClip {
        sample_rate: clip.sample_rate,
        channels: clip.channels,
        samples: out,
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

    /// Peak absolute finite sample amplitude across all channels (`0.0` if empty or non-finite).
    pub fn peak_amplitude(&self) -> f32 {
        let mut peak = 0.0f32;
        for &s in &self.samples {
            let a = s.abs();
            if a.is_finite() && a > peak {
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
                let s0 = sanitize_sample(self.samples[idx0 * ch + c]);
                let s1 = sanitize_sample(self.samples[idx1 * ch + c]);
                out.push(sanitize_sample(s0 * inv + s1 * frac));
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
        (fmt, bits) => {
            return Err(AudioError::InvalidPcm(format!(
                "unsupported WAV format/bit-depth pair ({fmt:#06x}, {bits}-bit)"
            )));
        }
    }

    Ok(PcmClip { sample_rate, channels, samples })
}

/// Independent playback volume bus routed inside [`AudioMixer`] (**UNVERIFIED** host bus mapping; BL2's internal
/// Wwise bus graph and RTPC attenuation hierarchy are not modelled directly).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AudioBus {
    /// Sound effects: weapons, combat impacts, footsteps, loot containers, UI, cinematics, and world ambience.
    Sfx,
    /// Exploration, zone, and combat music loops.
    Music,
    /// Story voice-over, ECHO transmissions, and NPC dialogue barks.
    Dialogue,
}

/// Independent 4-bus linear volume gains (`Master`, `SFX`, `Music`, `Dialogue`) matching
/// [`crate::pause_movie::HostUserOptions`] (`0..=100%` -> `0.0..=1.0`; **UNVERIFIED** linear volume curve).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioBusVolumes {
    pub master: f32,
    pub sfx: f32,
    pub music: f32,
    pub dialogue: f32,
}

impl Default for AudioBusVolumes {
    fn default() -> Self {
        Self {
            master: 1.0,
            sfx: 1.0,
            music: 1.0,
            dialogue: 1.0,
        }
    }
}

impl AudioBusVolumes {
    /// Converts integer percentage sliders (`0..=100`) into normalized `0.0..=1.0` bus gains (**UNVERIFIED**).
    pub fn from_percent(master_pct: u8, sfx_pct: u8, music_pct: u8, dialogue_pct: u8) -> Self {
        Self {
            master: f32::from(master_pct.min(100)) / 100.0,
            sfx: f32::from(sfx_pct.min(100)) / 100.0,
            music: f32::from(music_pct.min(100)) / 100.0,
            dialogue: f32::from(dialogue_pct.min(100)) / 100.0,
        }
    }

    /// Maps live [`crate::pause_movie::HostUserOptions`] volume sliders (`master_volume`, `sfx_volume`,
    /// `music_volume`, `voice_volume`) into sanitized `0.0..=1.0` mixer bus gains (**UNVERIFIED**).
    pub fn from_host_options(options: &crate::pause_movie::HostUserOptions) -> Self {
        Self {
            master: options.master_volume,
            sfx: options.sfx_volume,
            music: options.music_volume,
            dialogue: options.voice_volume,
        }
        .sanitized()
    }

    /// Clamps finite gains into `0.0..=1.0` and maps non-finite values safely to `0.0`.
    pub fn sanitized(self) -> Self {
        Self {
            master: sanitize_gain(self.master, 1.0),
            sfx: sanitize_gain(self.sfx, 1.0),
            music: sanitize_gain(self.music, 1.0),
            dialogue: sanitize_gain(self.dialogue, 1.0),
        }
    }
}

fn default_bus_for_loop_tag(tag: &str) -> AudioBus {
    if tag == MUSIC_AMBIENT_LOOP_TAG
        || tag == MUSIC_COMBAT_LOOP_TAG
        || tag == cues::ZONE_MUSIC_LOOP_TAG
        || tag == "music"
        || tag.starts_with("music_")
    {
        AudioBus::Music
    } else {
        AudioBus::Sfx
    }
}

/// Time constant (seconds) for smooth per-sample per-voice occlusion transitions so wall/doorway
/// damping never clicks or pops (**UNVERIFIED** host DSP tuning).
pub const OCCLUSION_RAMP_TAU_SEC: f32 = 0.050;

/// Minimum one-pole low-pass cutoff (Hz) at full wall occlusion (`occlusion == 1.0`; **UNVERIFIED**).
pub const OCCLUSION_LPF_MIN_HZ: f32 = 900.0;

/// Maximum one-pole low-pass cutoff (Hz) at zero occlusion (`occlusion == 0.0`; dry bypass; **UNVERIFIED**).
pub const OCCLUSION_LPF_MAX_HZ: f32 = 20_000.0;

/// Minimum linear gain scale at full wall occlusion (`occlusion == 1.0`; **UNVERIFIED** host DSP tuning).
pub const OCCLUSION_MIN_GAIN_SCALE: f32 = 0.45;

/// Sanitizes an occlusion factor into `0.0..=1.0` (`NaN`/`Inf` -> `0.0`).
#[inline]
pub fn sanitize_occlusion(occlusion: f32) -> f32 {
    if occlusion.is_finite() {
        occlusion.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Maps a normalized wall/doorway occlusion factor (`0.0..=1.0`) to a one-pole LPF cutoff frequency (Hz)
/// using a smooth cubic curve from `20_000 Hz` (dry) down to `900 Hz` (heavy wall damping; **UNVERIFIED**).
#[inline]
pub fn occlusion_lpf_cutoff_hz(occlusion: f32) -> f32 {
    let o = sanitize_occlusion(occlusion);
    let inv = 1.0 - o;
    (OCCLUSION_LPF_MIN_HZ + (OCCLUSION_LPF_MAX_HZ - OCCLUSION_LPF_MIN_HZ) * inv * inv * inv)
        .clamp(OCCLUSION_LPF_MIN_HZ, OCCLUSION_LPF_MAX_HZ)
}

/// Maps a normalized wall/doorway occlusion factor (`0.0..=1.0`) to a linear gain scale in
/// `[OCCLUSION_MIN_GAIN_SCALE, 1.0]` (**UNVERIFIED** host DSP tuning).
#[inline]
pub fn occlusion_gain_scale(occlusion: f32) -> f32 {
    let o = sanitize_occlusion(occlusion);
    (1.0 - o * (1.0 - OCCLUSION_MIN_GAIN_SCALE)).clamp(OCCLUSION_MIN_GAIN_SCALE, 1.0)
}

/// Voice priority tier for [`AudioMixer`] polyphony budget enforcement (**UNVERIFIED** host policy).
///
/// Higher-priority voices (`CriticalUi`, `Dialogue`, `PlayerCombat`) are never evicted by
/// lower-priority bursts (`FootstepFoley`, `WorldAmbient`) when [`MAX_ONESHOT_VOICES`] is full.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum VoicePriority {
    FootstepFoley = 0,
    WorldAmbient = 1,
    BossAndThreat = 2,
    #[default]
    PlayerCombat = 3,
    Dialogue = 4,
    CriticalUi = 5,
}

impl VoicePriority {
    /// Concise diagnostic label for this voice priority tier.
    pub const fn label(self) -> &'static str {
        match self {
            VoicePriority::FootstepFoley => "footstep_foley",
            VoicePriority::WorldAmbient => "world_ambient",
            VoicePriority::BossAndThreat => "boss_and_threat",
            VoicePriority::PlayerCombat => "player_combat",
            VoicePriority::Dialogue => "dialogue",
            VoicePriority::CriticalUi => "critical_ui",
        }
    }
}

#[derive(Debug, Clone)]
struct ActiveVoice {
    clip: Arc<PcmClip>,
    frame_cursor: usize,
    gain: f32,
    pan: f32,
    /// When `Some((gain_left, gain_right))`, overrides linear `pan_gains(gain, pan)` with explicit stereo
    /// channel gains (e.g. equal-power 3D spatialization via [`equal_power_pan_gains`]).
    stereo_gains: Option<(f32, f32)>,
    bus: AudioBus,
    priority: VoicePriority,
    /// Target per-emitter wall/doorway occlusion in `0.0..=1.0` (`0.0` = unoccluded dry).
    occlusion_target: f32,
    /// Smoothed per-sample occlusion in `0.0..=1.0` (ramped smoothly toward `occlusion_target`).
    occlusion_current: f32,
    /// Zero-alloc one-pole low-pass filter state for left channel occlusion damping.
    occlusion_lpf_l: f32,
    /// Zero-alloc one-pole low-pass filter state for right channel occlusion damping.
    occlusion_lpf_r: f32,
}

impl ActiveVoice {
    #[inline]
    fn apply_occlusion_sample(
        &mut self,
        l: f32,
        r: f32,
        sample_rate: u32,
        ramp_alpha: f32,
    ) -> (f32, f32) {
        if self.occlusion_current <= 1e-4 && self.occlusion_target <= 1e-4 {
            self.occlusion_current = 0.0;
            self.occlusion_lpf_l = 0.0;
            self.occlusion_lpf_r = 0.0;
            return (l, r);
        }
        self.occlusion_current = ramp_toward(self.occlusion_current, self.occlusion_target, ramp_alpha);
        if self.occlusion_current <= 1e-4 && self.occlusion_target <= 1e-4 {
            self.occlusion_current = 0.0;
            self.occlusion_lpf_l = 0.0;
            self.occlusion_lpf_r = 0.0;
            return (l, r);
        }
        let cutoff_hz = occlusion_lpf_cutoff_hz(self.occlusion_current);
        let alpha = one_pole_lpf_alpha(cutoff_hz, sample_rate);
        let clean_l = flush_denormal(l);
        let clean_r = flush_denormal(r);
        self.occlusion_lpf_l =
            flush_denormal(self.occlusion_lpf_l + alpha * (clean_l - self.occlusion_lpf_l));
        self.occlusion_lpf_r =
            flush_denormal(self.occlusion_lpf_r + alpha * (clean_r - self.occlusion_lpf_r));
        let occ_gain = occlusion_gain_scale(self.occlusion_current);
        (
            flush_denormal(self.occlusion_lpf_l * occ_gain),
            flush_denormal(self.occlusion_lpf_r * occ_gain),
        )
    }
}

/// Applies a subtle ECHO radio voice filter (1-pole high-pass at ~300 Hz + gentle upper-mid presence boost +
/// smooth 6 kHz HF rolloff) to a [`PcmClip`], returning a finite-clamped clip of identical length and format.
///
/// **UNVERIFIED** host DSP polish (pure Rust, zero external crates, unconditionally stable for any sample rate).
pub fn apply_echo_radio_filter(clip: &PcmClip) -> PcmClip {
    let ch = usize::from(clip.channels);
    if ch == 0 || clip.sample_rate == 0 || clip.samples.is_empty() {
        return clip.clone();
    }
    let dt = 1.0 / f64::from(clip.sample_rate);
    let two_pi = 2.0 * std::f64::consts::PI;

    let rc_hp = 1.0 / (two_pi * ECHO_HP_CUTOFF_HZ);
    let alpha_hp = rc_hp / (rc_hp + dt);

    let rc_mid = 1.0 / (two_pi * ECHO_PRESENCE_SPLIT_HZ);
    let alpha_mid = dt / (rc_mid + dt);

    let rc_hi = 1.0 / (two_pi * ECHO_HF_ROLLOFF_HZ);
    let alpha_hi = dt / (rc_hi + dt);

    let mut x_prev = vec![0.0f64; ch];
    let mut hp_prev = vec![0.0f64; ch];
    let mut mid_prev = vec![0.0f64; ch];
    let mut hi_prev = vec![0.0f64; ch];

    let frames = clip.frame_count();
    let mut out = Vec::with_capacity(frames * ch);
    for frame in 0..frames {
        let base = frame * ch;
        for c in 0..ch {
            let x = f64::from(sanitize_sample(clip.samples[base + c]));
            let hp = alpha_hp * (hp_prev[c] + x - x_prev[c]);
            let mid_lp = mid_prev[c] + alpha_mid * (hp - mid_prev[c]);
            let presence = hp - mid_lp;
            let boosted = hp + ECHO_PRESENCE_BOOST * presence;
            let smoothed = hi_prev[c] + alpha_hi * (boosted - hi_prev[c]);

            x_prev[c] = x;
            hp_prev[c] = hp;
            mid_prev[c] = mid_lp;
            hi_prev[c] = smoothed;

            out.push(sanitize_sample(smoothed as f32).clamp(-1.0, 1.0));
        }
    }

    PcmClip { sample_rate: clip.sample_rate, channels: clip.channels, samples: out }
}

/// Default maximum audible distance (Unreal Units) for in-person (`!is_echo`) spatialized VO
/// (**UNVERIFIED** host spatialization tuning).
pub const DEFAULT_IN_PERSON_VO_MAX_DISTANCE_UU: f32 = 2_200.0;

/// Default inner full-gain radius (Unreal Units) for in-person (`!is_echo`) spatialized VO
/// (**UNVERIFIED** host spatialization tuning).
pub const DEFAULT_IN_PERSON_VO_INNER_RADIUS_UU: f32 = 250.0;

/// Request to play a voice-over or ECHO dialogue line on the host dialogue queue.
#[derive(Debug, Clone, PartialEq)]
pub struct DialogLineRequest {
    pub line_id: u64,
    pub speaker: String,
    pub subtitle_text: String,
    pub portrait_hint: Option<String>,
    pub wem_source_id: Option<u32>,
    /// Optional cooked `AkEvent.ShortId` for exact numeric Wwise HIRC event resolution.
    pub ak_event_id: Option<u32>,
    pub event_name: Option<String>,
    pub is_echo: bool,
    pub priority: u8,
    pub fallback_duration_sec: f32,
    /// Optional logical speaker actor identifier (e.g. `"claptrap"`, `"hammerlock"`) for
    /// actor-presence gating and 3D spatialization of in-person (`!is_echo`) VO.
    pub speaker_actor_id: Option<String>,
    /// Optional world-space speaker position in Unreal Units (`Z`-up) for in-person (`!is_echo`)
    /// 3D VO attenuation/panning (`None` for 2D radio/ECHO transmissions).
    pub source_position_uu: Option<[f32; 3]>,
    /// Optional maximum audible distance in Unreal Units for in-person (`!is_echo`) VO
    /// (defaults to [`DEFAULT_IN_PERSON_VO_MAX_DISTANCE_UU`] when `source_position_uu` is set;
    /// ignored / unlimited for `is_echo: true` radio transmissions; **UNVERIFIED** host tuning).
    pub max_audible_distance_uu: Option<f32>,
}

impl Default for DialogLineRequest {
    fn default() -> Self {
        Self {
            line_id: 0,
            speaker: String::new(),
            subtitle_text: String::new(),
            portrait_hint: None,
            wem_source_id: None,
            ak_event_id: None,
            event_name: None,
            is_echo: false,
            priority: 0,
            fallback_duration_sec: DEFAULT_DIALOG_FALLBACK_SEC,
            speaker_actor_id: None,
            source_position_uu: None,
            max_audible_distance_uu: None,
        }
    }
}

impl DialogLineRequest {
    /// Attaches world-space spatial metadata for an in-person (`!is_echo`) dialogue request.
    /// Echo radio lines (`is_echo == true`) keep `source_position_uu = None` and unlimited distance.
    pub fn with_spatial_source(
        mut self,
        speaker_actor_id: Option<String>,
        source_position_uu: [f32; 3],
        max_audible_distance_uu: f32,
    ) -> Self {
        if !self.is_echo && source_position_uu.iter().all(|c| c.is_finite()) {
            self.speaker_actor_id = speaker_actor_id;
            self.source_position_uu = Some(source_position_uu);
            self.max_audible_distance_uu = Some(
                if max_audible_distance_uu.is_finite() && max_audible_distance_uu > 0.0 {
                    max_audible_distance_uu
                } else {
                    DEFAULT_IN_PERSON_VO_MAX_DISTANCE_UU
                },
            );
        }
        self
    }
}

/// Active voice-over or ECHO line exposed so the HUD (`EchoCallerHudState`) can stay synchronized with exact
/// voice playback duration.
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveDialogLine {
    pub line_id: u64,
    pub speaker: String,
    pub subtitle_text: String,
    pub portrait_hint: Option<String>,
    pub wem_source_id: Option<u32>,
    /// Optional cooked `AkEvent.ShortId` copied from [`DialogLineRequest::ak_event_id`].
    pub ak_event_id: Option<u32>,
    pub event_name: Option<String>,
    pub is_echo: bool,
    pub priority: u8,
    /// Total duration in seconds (`clip.duration_seconds()` when real audio decoded, else sanitized fallback).
    pub total_duration_sec: f32,
    /// Remaining playback time in seconds (`0.0..=total_duration_sec`).
    pub remaining_sec: f32,
    /// Elapsed playback time in seconds (`0.0..=total_duration_sec`).
    pub elapsed_sec: f32,
    /// `true` when decoded `.wem` PCM audio drives this line; `false` when running on fallback duration.
    pub has_audio: bool,
    /// Optional logical speaker actor identifier copied from [`DialogLineRequest::speaker_actor_id`].
    pub speaker_actor_id: Option<String>,
    /// Optional world-space speaker position copied from [`DialogLineRequest::source_position_uu`].
    pub source_position_uu: Option<[f32; 3]>,
    /// Optional maximum audible distance copied from [`DialogLineRequest::max_audible_distance_uu`].
    pub max_audible_distance_uu: Option<f32>,
}

impl ActiveDialogLine {
    /// Normalized playback progress in `[0.0, 1.0]`.
    pub fn progress(&self) -> f32 {
        if !self.total_duration_sec.is_finite() || self.total_duration_sec <= 0.0 {
            1.0
        } else {
            (self.elapsed_sec / self.total_duration_sec).clamp(0.0, 1.0)
        }
    }

    /// Returns `true` once remaining playback time has reached zero.
    pub fn is_finished(&self) -> bool {
        self.remaining_sec <= 0.0
    }
}

/// Maximum number of recently completed VO events remembered by [`DialogQueueState`] to prevent
/// immediate back-to-back replays across subsystems (**UNVERIFIED** host guard).
pub const MAX_RECENT_DIALOG_EVENTS: usize = 16;

/// Cooldown window (seconds) after a VO event completes during which an identical `event_name` or
/// `ak_event_id` is ignored by [`DialogQueueState::enqueue`] (**UNVERIFIED** host guard).
pub const DIALOG_RECENT_REPLAY_COOLDOWN_SEC: f32 = 10.0;

/// Result returned by [`DialogQueueState::enqueue`] and [`AudioEngine::enqueue_dialog`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogEnqueueOutcome {
    /// No line was active; the request started immediately.
    StartedImmediately,
    /// Higher-priority request immediately replaced the lower-priority active line.
    Preempted { replaced_line_id: u64 },
    /// Equal- or lower-priority request was queued in priority-FIFO order without overlapping.
    Queued,
    /// Queue was at [`MAX_DIALOG_QUEUE_LEN`] with strictly higher-priority lines; request was dropped.
    DroppedQueueFull,
    /// Request matched an active, queued, or recently completed VO event (`event_name` or
    /// `ak_event_id`) and was ignored to prevent overlapping or back-to-back replay (**UNVERIFIED**).
    Deduplicated,
    /// In-person (`!is_echo`) request had a resolved world-space speaker farther than its
    /// `max_audible_distance_uu` from the active listener and was suppressed (zero audio & zero
    /// subtitle; **UNVERIFIED** host spatialization guard).
    SuppressedOutOfRange,
}

#[derive(Debug, Clone)]
struct QueuedDialogEntry {
    request: DialogLineRequest,
    clip: Option<Arc<PcmClip>>,
}

#[derive(Debug, Clone)]
struct RecentDialogEvent {
    event_name_norm: Option<String>,
    ak_event_id: Option<u32>,
    remaining_cooldown_sec: f32,
}

fn normalize_dialog_event_key(event_name: Option<&str>) -> Option<String> {
    let trimmed = event_name?.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let canonical = lower.strip_prefix("ak_").unwrap_or(&lower);
    if canonical.is_empty() {
        None
    } else {
        Some(canonical.to_string())
    }
}

fn dialog_event_keys_match(
    name_a: Option<&str>,
    id_a: Option<u32>,
    name_b: Option<&str>,
    id_b: Option<u32>,
) -> bool {
    if let (Some(a), Some(b)) = (name_a, name_b)
        && a == b
    {
        return true;
    }
    if let (Some(a), Some(b)) = (id_a, id_b)
        && a == b
    {
        return true;
    }
    if let (Some(name), Some(id)) = (name_a, id_b)
        && (ow_assets::wwise::fnv1_32(name) == id
            || ow_assets::wwise::fnv1_32(&format!("ak_{name}")) == id)
    {
        return true;
    }
    if let (Some(id), Some(name)) = (id_a, name_b)
        && (ow_assets::wwise::fnv1_32(name) == id
            || ow_assets::wwise::fnv1_32(&format!("ak_{name}")) == id)
    {
        return true;
    }
    false
}

/// Transition emitted when [`DialogQueueState::advance`] promotes a queued line to active playback.
#[derive(Debug, Clone)]
pub struct DialogStartTransition {
    pub line_id: u64,
    pub clip: Option<Arc<PcmClip>>,
    pub is_echo: bool,
    pub source_position_uu: Option<[f32; 3]>,
    pub max_audible_distance_uu: Option<f32>,
}

fn sanitize_dialog_fallback_sec(sec: f32) -> f32 {
    if sec.is_finite() && sec > 0.0 {
        sec.clamp(MIN_DIALOG_DURATION_SEC, MAX_DIALOG_FALLBACK_SEC)
    } else {
        DEFAULT_DIALOG_FALLBACK_SEC
    }
}

fn step_duck_factor(current: f32, active: bool, dt_sec: f32) -> f32 {
    let cur = if current.is_finite() { current.clamp(DIALOG_DUCK_GAIN, 1.0) } else { 1.0 };
    if !dt_sec.is_finite() || dt_sec <= 0.0 {
        return cur;
    }
    let span = 1.0 - DIALOG_DUCK_GAIN;
    if active {
        let rate = span / DIALOG_DUCK_ATTACK_SEC;
        (cur - rate * dt_sec).max(DIALOG_DUCK_GAIN)
    } else {
        let rate = span / DIALOG_DUCK_RELEASE_SEC;
        (cur + rate * dt_sec).min(1.0)
    }
}

/// FIFO voice-over and ECHO dialogue queue with priority preemption and smooth music/ambient ducking tracking.
///
/// Higher-priority story/ECHO lines (`request.priority > active.priority`) cleanly replace lower-priority active
/// lines immediately; equal-priority lines queue in strict FIFO order without overlapping.
#[derive(Debug, Clone)]
pub struct DialogQueueState {
    active: Option<ActiveDialogLine>,
    active_clip: Option<Arc<PcmClip>>,
    pending: VecDeque<QueuedDialogEntry>,
    recent_events: VecDeque<RecentDialogEvent>,
    duck_factor: f32,
}

impl Default for DialogQueueState {
    fn default() -> Self {
        Self::new()
    }
}

impl DialogQueueState {
    pub fn new() -> Self {
        Self {
            active: None,
            active_clip: None,
            pending: VecDeque::new(),
            recent_events: VecDeque::new(),
            duck_factor: 1.0,
        }
    }

    /// Returns the currently active dialogue line (if any) for HUD synchronization (`EchoCallerHudState`).
    pub fn active_dialog(&self) -> Option<&ActiveDialogLine> {
        self.active.as_ref()
    }

    /// Returns the decoded stereo clip backing the active dialogue line, if real audio was decoded.
    pub fn active_clip(&self) -> Option<&Arc<PcmClip>> {
        self.active_clip.as_ref()
    }

    /// Returns `true` if a dialogue line is currently playing.
    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// Number of dialogue lines waiting in the FIFO queue behind the active line.
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    /// Current smooth music/ambient ducking multiplier (`DIALOG_DUCK_GAIN` while speaking, `1.0` when idle;
    /// **UNVERIFIED** host tuning).
    pub fn dialog_duck_factor(&self) -> f32 {
        self.duck_factor
    }

    /// Returns `true` if `event_name` or `ak_event_id` matches the currently active line, any
    /// queued pending line, or any recently completed line still within
    /// [`DIALOG_RECENT_REPLAY_COOLDOWN_SEC`].
    pub fn is_event_active_queued_or_recent(
        &self,
        event_name: Option<&str>,
        ak_event_id: Option<u32>,
    ) -> bool {
        let norm = normalize_dialog_event_key(event_name);
        if norm.is_none() && ak_event_id.is_none() {
            return false;
        }
        if let Some(active) = self.active.as_ref() {
            let active_norm = normalize_dialog_event_key(active.event_name.as_deref());
            if dialog_event_keys_match(
                norm.as_deref(),
                ak_event_id,
                active_norm.as_deref(),
                active.ak_event_id,
            ) {
                return true;
            }
        }
        for entry in &self.pending {
            let entry_norm = normalize_dialog_event_key(entry.request.event_name.as_deref());
            if dialog_event_keys_match(
                norm.as_deref(),
                ak_event_id,
                entry_norm.as_deref(),
                entry.request.ak_event_id,
            ) {
                return true;
            }
        }
        for recent in &self.recent_events {
            if recent.remaining_cooldown_sec > 0.0
                && dialog_event_keys_match(
                    norm.as_deref(),
                    ak_event_id,
                    recent.event_name_norm.as_deref(),
                    recent.ak_event_id,
                )
            {
                return true;
            }
        }
        false
    }

    fn record_recent(&mut self, event_name: Option<&str>, ak_event_id: Option<u32>, elapsed_after_sec: f32) {
        let event_name_norm = normalize_dialog_event_key(event_name);
        if event_name_norm.is_none() && ak_event_id.is_none() {
            return;
        }
        let rem = (DIALOG_RECENT_REPLAY_COOLDOWN_SEC - elapsed_after_sec.max(0.0)).max(0.0);
        if rem <= 0.0 {
            return;
        }
        self.recent_events.retain(|entry| {
            !dialog_event_keys_match(
                event_name_norm.as_deref(),
                ak_event_id,
                entry.event_name_norm.as_deref(),
                entry.ak_event_id,
            )
        });
        while self.recent_events.len() >= MAX_RECENT_DIALOG_EVENTS {
            self.recent_events.pop_front();
        }
        self.recent_events.push_back(RecentDialogEvent {
            event_name_norm,
            ak_event_id,
            remaining_cooldown_sec: rem,
        });
    }

    /// Enqueues a dialogue line with an optional decoded PCM clip.
    ///
    /// - If `request` has a non-empty `event_name` or `Some(ak_event_id)` matching an active,
    ///   pending, or recently completed line (within [`DIALOG_RECENT_REPLAY_COOLDOWN_SEC`]),
    ///   returns [`DialogEnqueueOutcome::Deduplicated`] without enqueueing a duplicate.
    /// - If idle, starts immediately.
    /// - If `request.priority > active.priority`, immediately preempts the active line.
    /// - Otherwise inserts into the bounded queue in stable priority-FIFO order (equal-priority lines strictly FIFO).
    pub fn enqueue(&mut self, request: DialogLineRequest, clip: Option<Arc<PcmClip>>) -> DialogEnqueueOutcome {
        if self.is_event_active_queued_or_recent(request.event_name.as_deref(), request.ak_event_id) {
            return DialogEnqueueOutcome::Deduplicated;
        }
        let usable_clip = clip.filter(|c| c.frame_count() > 0 && c.sample_rate > 0);
        match self.active.as_ref() {
            None => {
                self.activate(request, usable_clip);
                DialogEnqueueOutcome::StartedImmediately
            }
            Some(cur) if request.priority > cur.priority => {
                let replaced_line_id = cur.line_id;
                self.activate(request, usable_clip);
                DialogEnqueueOutcome::Preempted { replaced_line_id }
            }
            Some(_) => {
                let entry = QueuedDialogEntry { request, clip: usable_clip };
                if self.pending.len() >= MAX_DIALOG_QUEUE_LEN {
                    // Evict the oldest lowest-priority queued item if the incoming line has >= priority.
                    let mut lowest: Option<(usize, u8)> = None;
                    for (idx, item) in self.pending.iter().enumerate() {
                        if lowest.is_none_or(|(_, prio)| item.request.priority < prio) {
                            lowest = Some((idx, item.request.priority));
                        }
                    }
                    if let Some((idx, lowest_prio)) = lowest
                        && entry.request.priority >= lowest_prio
                    {
                        self.pending.remove(idx);
                    } else {
                        return DialogEnqueueOutcome::DroppedQueueFull;
                    }
                }
                // Stable priority-FIFO insertion: insert after all queued items with priority >= entry.priority.
                let insert_at = self
                    .pending
                    .iter()
                    .position(|item| item.request.priority < entry.request.priority)
                    .unwrap_or(self.pending.len());
                self.pending.insert(insert_at, entry);
                DialogEnqueueOutcome::Queued
            }
        }
    }

    /// Advances dialogue playback timers and the smooth ducking ramp by `dt_sec`.
    ///
    /// When the active line finishes and a pending line is promoted, returns [`DialogStartTransition`] so the
    /// caller can push the newly promoted clip onto [`VoiceOverBus`].
    pub fn advance(&mut self, dt_sec: f32) -> Option<DialogStartTransition> {
        let dt = if dt_sec.is_finite() && dt_sec > 0.0 { dt_sec } else { 0.0 };
        if dt > 0.0 {
            for recent in &mut self.recent_events {
                recent.remaining_cooldown_sec = (recent.remaining_cooldown_sec - dt).max(0.0);
            }
            self.recent_events
                .retain(|recent| recent.remaining_cooldown_sec > 0.0);
        }
        let mut promoted = None;

        if let Some(active) = self.active.as_mut() {
            let rem_before = active.remaining_sec.max(0.0);
            let active_dt = dt.min(rem_before);
            let leftover_dt = (dt - active_dt).max(0.0);

            active.elapsed_sec = (active.elapsed_sec + dt).min(active.total_duration_sec);
            active.remaining_sec = (active.total_duration_sec - active.elapsed_sec).max(0.0);
            self.duck_factor = step_duck_factor(self.duck_factor, true, active_dt);

            if active.remaining_sec <= 0.0 {
                let finished = self.active.take();
                self.active_clip = None;
                if let Some(done) = finished {
                    self.record_recent(done.event_name.as_deref(), done.ak_event_id, leftover_dt);
                }
                if let Some(next) = self.pending.pop_front() {
                    let line_id = next.request.line_id;
                    let is_echo = next.request.is_echo;
                    let source_position_uu = next.request.source_position_uu;
                    let max_audible_distance_uu = next.request.max_audible_distance_uu;
                    let clip_out = next.clip.clone();
                    self.activate(next.request, next.clip);
                    promoted = Some(DialogStartTransition {
                        line_id,
                        clip: clip_out,
                        is_echo,
                        source_position_uu,
                        max_audible_distance_uu,
                    });
                }
            }

            if leftover_dt > 0.0 {
                self.duck_factor = step_duck_factor(self.duck_factor, self.active.is_some(), leftover_dt);
            }
        } else if let Some(next) = self.pending.pop_front() {
            let line_id = next.request.line_id;
            let is_echo = next.request.is_echo;
            let source_position_uu = next.request.source_position_uu;
            let max_audible_distance_uu = next.request.max_audible_distance_uu;
            let clip_out = next.clip.clone();
            self.activate(next.request, next.clip);
            promoted = Some(DialogStartTransition {
                line_id,
                clip: clip_out,
                is_echo,
                source_position_uu,
                max_audible_distance_uu,
            });
            self.duck_factor = step_duck_factor(self.duck_factor, true, dt);
        } else {
            self.duck_factor = step_duck_factor(self.duck_factor, false, dt);
        }

        promoted
    }

    /// Stops any active dialogue line and clears all pending queued lines.
    pub fn clear(&mut self) {
        self.active = None;
        self.active_clip = None;
        self.pending.clear();
        self.recent_events.clear();
    }

    /// Attaches an asynchronously decoded PCM clip to the active or queued dialogue line matching `line_id`.
    ///
    /// When `line_id` is currently active, refines `total_duration_sec` and `remaining_sec` from the fallback
    /// estimate to the decoded clip's real duration (never zero-durationing an in-progress line) and returns `true`
    /// so the caller can push the clip onto [`VoiceOverBus`]. When `line_id` is still queued in `pending`, stores
    /// the clip for immediate playback on promotion and returns `false`.
    pub fn attach_decoded_clip(&mut self, line_id: u64, clip: Arc<PcmClip>) -> bool {
        if clip.frame_count() == 0 || clip.sample_rate == 0 {
            return false;
        }
        if let Some(active) = self.active.as_mut()
            && active.line_id == line_id
        {
            let raw_dur = clip.duration_seconds() as f32;
            let actual_dur = if raw_dur.is_finite() && raw_dur > 0.0 {
                raw_dur.max(MIN_DIALOG_DURATION_SEC)
            } else {
                sanitize_dialog_fallback_sec(active.total_duration_sec)
            };
            let elapsed = if active.elapsed_sec.is_finite() && active.elapsed_sec > 0.0 {
                active.elapsed_sec
            } else {
                0.0
            };
            let refined_total = actual_dur.max(elapsed + MIN_DIALOG_DURATION_SEC);
            active.total_duration_sec = refined_total;
            active.remaining_sec = (refined_total - elapsed).max(0.0);
            active.has_audio = true;
            self.active_clip = Some(clip);
            return true;
        }
        for entry in &mut self.pending {
            if entry.request.line_id == line_id {
                entry.clip = Some(clip);
                return false;
            }
        }
        false
    }

    fn activate(&mut self, request: DialogLineRequest, clip: Option<Arc<PcmClip>>) {
        let (total_duration_sec, has_audio) = match clip.as_ref() {
            Some(c) if c.frame_count() > 0 && c.sample_rate > 0 => {
                let raw_dur = c.duration_seconds() as f32;
                let dur = if raw_dur.is_finite() && raw_dur > 0.0 {
                    raw_dur.max(MIN_DIALOG_DURATION_SEC)
                } else {
                    sanitize_dialog_fallback_sec(request.fallback_duration_sec)
                };
                (dur, true)
            }
            _ => (sanitize_dialog_fallback_sec(request.fallback_duration_sec), false),
        };
        self.active = Some(ActiveDialogLine {
            line_id: request.line_id,
            speaker: request.speaker,
            subtitle_text: request.subtitle_text,
            portrait_hint: request.portrait_hint,
            wem_source_id: request.wem_source_id,
            ak_event_id: request.ak_event_id,
            event_name: request.event_name,
            is_echo: request.is_echo,
            priority: request.priority,
            total_duration_sec,
            remaining_sec: total_duration_sec,
            elapsed_sec: 0.0,
            has_audio,
            speaker_actor_id: request.speaker_actor_id,
            source_position_uu: request.source_position_uu,
            max_audible_distance_uu: request.max_audible_distance_uu,
        });
        self.active_clip = clip;
    }
}

/// Dedicated single-voice playback bus for voice-over and ECHO dialogue inside [`AudioMixer`].
///
/// Guarantees dialogue lines never overlap on the audio callback thread and applies smooth music/ambient ducking
/// (`DIALOG_DUCK_GAIN = 0.55` while speaking, smoothly ramping back to `1.0` when idle; **UNVERIFIED** host tuning).
#[derive(Debug)]
pub struct VoiceOverBus {
    active_voice: Option<ActiveVoice>,
    active_line_id: Option<u64>,
    external_active: bool,
    bus_gain: f32,
    duck_gain: f32,
    /// Lock-free shared `f32::to_bits` normalized RMS (`0.0..=1.0`) updated by the mixer thread
    /// so render-thread callers (`AudioEngine::voice_over_rms`) never contend on `AudioEngine::mixer`.
    current_rms_bits: Arc<std::sync::atomic::AtomicU32>,
}

impl Clone for VoiceOverBus {
    fn clone(&self) -> Self {
        Self {
            active_voice: self.active_voice.clone(),
            active_line_id: self.active_line_id,
            external_active: self.external_active,
            bus_gain: self.bus_gain,
            duck_gain: self.duck_gain,
            current_rms_bits: Arc::new(std::sync::atomic::AtomicU32::new(
                self.current_rms_bits.load(std::sync::atomic::Ordering::Relaxed),
            )),
        }
    }
}

impl Default for VoiceOverBus {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceOverBus {
    pub fn new() -> Self {
        Self {
            active_voice: None,
            active_line_id: None,
            external_active: false,
            bus_gain: 1.0,
            duck_gain: 1.0,
            current_rms_bits: Arc::new(std::sync::atomic::AtomicU32::new(0)),
        }
    }

    /// Returns a cloned handle to the lock-free `f32::to_bits` RMS atomic updated after each
    /// mixed audio block (and cleared to `0` on [`Self::stop`]).
    pub fn rms_atomic(&self) -> Arc<std::sync::atomic::AtomicU32> {
        Arc::clone(&self.current_rms_bits)
    }

    /// Starts or replaces the active VO clip on this bus (center-panned 2D).
    pub fn play(&mut self, line_id: u64, clip: Arc<PcmClip>, gain: f32) {
        self.play_with_stereo_gains(line_id, clip, gain, None);
    }

    /// Starts or replaces the active VO clip on this bus with explicit 3D equal-power stereo gains
    /// `(gain_left, gain_right)` for in-person (`!is_echo`) spatialized dialogue (**UNVERIFIED**).
    pub fn play_stereo(&mut self, line_id: u64, clip: Arc<PcmClip>, gain_left: f32, gain_right: f32) {
        let gl = sanitize_gain(gain_left, MAX_VOICE_GAIN);
        let gr = sanitize_gain(gain_right, MAX_VOICE_GAIN);
        self.play_with_stereo_gains(line_id, clip, gl.max(gr), Some((gl, gr)));
    }

    fn play_with_stereo_gains(
        &mut self,
        line_id: u64,
        clip: Arc<PcmClip>,
        gain: f32,
        stereo_gains: Option<(f32, f32)>,
    ) {
        if clip.frame_count() == 0 {
            self.active_voice = None;
            self.active_line_id = Some(line_id);
            self.external_active = true;
            return;
        }
        self.active_voice = Some(ActiveVoice {
            clip,
            frame_cursor: 0,
            gain: sanitize_gain(gain, MAX_VOICE_GAIN),
            pan: 0.0,
            stereo_gains,
            bus: AudioBus::Dialogue,
            priority: VoicePriority::Dialogue,
            occlusion_target: 0.0,
            occlusion_current: 0.0,
            occlusion_lpf_l: 0.0,
            occlusion_lpf_r: 0.0,
        });
        self.active_line_id = Some(line_id);
        self.external_active = false;
    }

    /// Updates live 3D stereo gains on the currently playing VO line matching `line_id`.
    pub fn update_stereo_gains(&mut self, line_id: u64, stereo_gains: Option<(f32, f32)>) {
        if self.active_line_id == Some(line_id)
            && let Some(voice) = self.active_voice.as_mut()
        {
            voice.stereo_gains = stereo_gains.map(|(gl, gr)| {
                (
                    sanitize_gain(gl, MAX_VOICE_GAIN),
                    sanitize_gain(gr, MAX_VOICE_GAIN),
                )
            });
        }
    }

    /// Stops any active voice clip immediately and clears the external-active ducking flag.
    pub fn stop(&mut self) {
        self.active_voice = None;
        self.active_line_id = None;
        self.external_active = false;
        self.current_rms_bits
            .store(0, std::sync::atomic::Ordering::Relaxed);
    }

    /// Marks whether a fallback-timed (subtitle-only) dialogue line is active so background music still ducks.
    pub fn set_external_active(&mut self, active: bool) {
        self.external_active = active;
        if !active && self.active_voice.is_none() {
            self.active_line_id = None;
        }
    }

    /// Sets the voice-over bus output gain (`0.0..=4.0`).
    pub fn set_bus_gain(&mut self, gain: f32) {
        self.bus_gain = sanitize_gain(gain, MAX_VOICE_GAIN);
    }

    pub fn bus_gain(&self) -> f32 {
        self.bus_gain
    }

    /// Returns `true` if a decoded voice-over clip is currently streaming on the bus.
    pub fn is_playing(&self) -> bool {
        self.active_voice
            .as_ref()
            .is_some_and(|v| v.frame_cursor < v.clip.frame_count())
    }

    /// Returns `true` if either a decoded voice clip or a fallback-timed dialogue line is active.
    pub fn is_ducking_active(&self) -> bool {
        self.is_playing() || self.external_active
    }

    /// Returns the active dialogue line ID currently assigned to this bus, if any.
    pub fn active_line_id(&self) -> Option<u64> {
        if self.is_ducking_active() { self.active_line_id } else { None }
    }

    /// Current smooth music/ambient ducking multiplier (`DIALOG_DUCK_GAIN..=1.0`; **UNVERIFIED** host tuning).
    pub fn dialog_duck_factor(&self) -> f32 {
        self.duck_gain
    }

    /// Real-time normalized RMS level (`0.0..=1.0`) measured over the most recently mixed
    /// [`VoiceOverBus`] block (used to drive Angel/Lilith VoG flipbook cadence; **UNVERIFIED**).
    pub fn current_rms(&self) -> f32 {
        let val = f32::from_bits(
            self.current_rms_bits
                .load(std::sync::atomic::Ordering::Relaxed),
        );
        if val.is_finite() {
            val.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    fn record_block_rms(&mut self, block_rms: f32) {
        let clamped = if block_rms.is_finite() && block_rms > 0.0 {
            block_rms.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.current_rms_bits
            .store(clamped.to_bits(), std::sync::atomic::Ordering::Relaxed);
    }

    /// Steps the bus by one stereo sample frame at `sample_rate`, returning `(left, right, duck_gain)`.
    fn next_frame(&mut self, sample_rate: u32) -> (f32, f32, f32) {
        let mut out = (0.0f32, 0.0f32);
        let mut voice_active = false;
        if let Some(voice) = self.active_voice.as_mut() {
            let total = voice.clip.frame_count();
            if voice.frame_cursor < total {
                let (l, r) = read_stereo_frame(&voice.clip, voice.frame_cursor);
                out = match voice.stereo_gains {
                    Some((sl, sr)) => {
                        let mono = 0.5 * (l + r);
                        (mono * sl * self.bus_gain, mono * sr * self.bus_gain)
                    }
                    None => {
                        let g = voice.gain * self.bus_gain;
                        (l * g, r * g)
                    }
                };
                voice.frame_cursor += 1;
                voice_active = true;
            }
        }
        let duck_active = voice_active || self.external_active;
        let dt = 1.0 / (sample_rate.max(1) as f32);
        self.duck_gain = step_duck_factor(self.duck_gain, duck_active, dt);
        (out.0, out.1, self.duck_gain)
    }

    /// Retires the voice clip once its cursor reaches the end.
    fn retire_finished(&mut self) {
        if self
            .active_voice
            .as_ref()
            .is_some_and(|v| v.frame_cursor >= v.clip.frame_count())
        {
            self.active_voice = None;
            if !self.external_active {
                self.active_line_id = None;
            }
        }
    }
}

/// Stereo `f32` software mixer supporting up to 32 concurrent one-shot voices, named looping ambience/music voices,
/// independent Master / SFX / Music / Dialogue volume buses (**UNVERIFIED** linear bus mix), and a dedicated
/// [`VoiceOverBus`] with smooth music/ambient ducking.
#[derive(Debug)]
pub struct AudioMixer {
    output_sample_rate: u32,
    master_gain: f32,
    sfx_gain: f32,
    music_gain: f32,
    oneshots: Vec<ActiveVoice>,
    loops: BTreeMap<String, ActiveVoice>,
    voice_over: VoiceOverBus,
    dialogue_priority_duck: DialogueDuckEnvelope,
    dialogue_oneshot_duck: DialogueDuckEnvelope,
    indoor_reverb: IndoorReverbProcessor,
    occlusion_ramp_alpha: f32,
    dropped_low_priority_voices: u64,
    evicted_voices: u64,
}

impl AudioMixer {
    /// Creates an empty stereo mixer running at `output_sample_rate` Hz with unity (`1.0`) bus gains.
    pub fn new(output_sample_rate: u32) -> Self {
        let sr = output_sample_rate.max(1);
        let dt = 1.0 / f64::from(sr);
        let occlusion_ramp_alpha =
            (dt / (f64::from(OCCLUSION_RAMP_TAU_SEC) + dt)).clamp(1e-5, 1.0) as f32;
        Self {
            output_sample_rate: sr,
            master_gain: 1.0,
            sfx_gain: 1.0,
            music_gain: 1.0,
            oneshots: Vec::with_capacity(MAX_ONESHOT_VOICES),
            loops: BTreeMap::new(),
            voice_over: VoiceOverBus::new(),
            dialogue_priority_duck: DialogueDuckEnvelope::new(),
            dialogue_oneshot_duck: DialogueDuckEnvelope::new(),
            indoor_reverb: IndoorReverbProcessor::new(sr),
            occlusion_ramp_alpha,
            dropped_low_priority_voices: 0,
            evicted_voices: 0,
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

    /// Independent SFX bus linear gain (`0.0..=4.0`, default `1.0`; **UNVERIFIED**).
    pub fn sfx_gain(&self) -> f32 {
        self.sfx_gain
    }

    pub fn set_sfx_gain(&mut self, gain: f32) {
        self.sfx_gain = sanitize_gain(gain, MAX_VOICE_GAIN);
    }

    /// Independent Music bus linear gain (`0.0..=4.0`, default `1.0`; **UNVERIFIED**).
    pub fn music_gain(&self) -> f32 {
        self.music_gain
    }

    pub fn set_music_gain(&mut self, gain: f32) {
        self.music_gain = sanitize_gain(gain, MAX_VOICE_GAIN);
    }

    /// Independent Dialogue / Voice-Over bus linear gain (`0.0..=4.0`, default `1.0`; **UNVERIFIED**).
    pub fn dialogue_gain(&self) -> f32 {
        self.voice_over.bus_gain()
    }

    pub fn set_dialogue_gain(&mut self, gain: f32) {
        self.voice_over.set_bus_gain(gain);
    }

    /// Returns a snapshot of the 4 independent bus gains (`Master`, `SFX`, `Music`, `Dialogue`).
    pub fn bus_volumes(&self) -> AudioBusVolumes {
        AudioBusVolumes {
            master: self.master_gain,
            sfx: self.sfx_gain,
            music: self.music_gain,
            dialogue: self.voice_over.bus_gain(),
        }
    }

    /// Applies sanitized `0.0..=1.0` volumes to all 4 independent mixer buses (`Master`, `SFX`, `Music`, `Dialogue`).
    pub fn set_bus_volumes(&mut self, volumes: AudioBusVolumes) {
        let clean = volumes.sanitized();
        self.master_gain = clean.master;
        self.sfx_gain = clean.sfx;
        self.music_gain = clean.music;
        self.voice_over.set_bus_gain(clean.dialogue);
    }

    /// Triggers a one-shot stereo clip on [`AudioBus::Sfx`] (expects `clip.channels == 2` and
    /// `clip.sample_rate == self.output_sample_rate`).
    ///
    /// Uses [`VoicePriority::PlayerCombat`] and enforces priority-aware polyphony capping at [`MAX_ONESHOT_VOICES`].
    pub fn push_oneshot(&mut self, clip: Arc<PcmClip>, gain: f32, pan: f32) {
        self.push_oneshot_on_bus(clip, gain, pan, AudioBus::Sfx);
    }

    /// Triggers a one-shot stereo clip routed to an explicit [`AudioBus`] at [`VoicePriority::PlayerCombat`].
    pub fn push_oneshot_on_bus(&mut self, clip: Arc<PcmClip>, gain: f32, pan: f32, bus: AudioBus) {
        let _ = self.push_oneshot_internal(
            clip,
            gain,
            pan,
            None,
            bus,
            VoicePriority::PlayerCombat,
            0.0,
        );
    }

    /// Triggers a one-shot stereo clip on an explicit [`AudioBus`] and [`VoicePriority`].
    ///
    /// Returns `true` if queued, or `false` if dropped because [`MAX_ONESHOT_VOICES`] is full of
    /// strictly higher-priority voices (or `clip` is empty).
    pub fn push_oneshot_with_priority(
        &mut self,
        clip: Arc<PcmClip>,
        gain: f32,
        pan: f32,
        bus: AudioBus,
        priority: VoicePriority,
    ) -> bool {
        self.push_oneshot_internal(clip, gain, pan, None, bus, priority, 0.0)
    }

    /// Triggers a one-shot stereo clip on [`AudioBus::Sfx`] with explicit per-channel `(gain_left, gain_right)`
    /// multipliers (such as equal-power 3D spatial gains computed by [`compute_spatial_3d`]).
    pub fn push_oneshot_stereo_gains(&mut self, clip: Arc<PcmClip>, gain_left: f32, gain_right: f32) {
        self.push_oneshot_stereo_gains_on_bus(clip, gain_left, gain_right, AudioBus::Sfx);
    }

    /// Triggers a one-shot stereo clip routed to an explicit [`AudioBus`] with explicit stereo channel gains.
    pub fn push_oneshot_stereo_gains_on_bus(
        &mut self,
        clip: Arc<PcmClip>,
        gain_left: f32,
        gain_right: f32,
        bus: AudioBus,
    ) {
        let _ = self.push_oneshot_spatial_occluded(
            clip,
            gain_left,
            gain_right,
            bus,
            VoicePriority::PlayerCombat,
            0.0,
        );
    }

    /// Triggers a one-shot stereo clip with explicit stereo channel gains, [`AudioBus`], [`VoicePriority`],
    /// and initial per-emitter wall/doorway `occlusion` (`0.0..=1.0`, **UNVERIFIED** host DSP curve).
    ///
    /// Returns `true` if queued, or `false` if dropped due to priority budget exhaustion or an empty clip.
    pub fn push_oneshot_spatial_occluded(
        &mut self,
        clip: Arc<PcmClip>,
        gain_left: f32,
        gain_right: f32,
        bus: AudioBus,
        priority: VoicePriority,
        occlusion: f32,
    ) -> bool {
        let gl = sanitize_gain(gain_left, MAX_VOICE_GAIN);
        let gr = sanitize_gain(gain_right, MAX_VOICE_GAIN);
        self.push_oneshot_internal(
            clip,
            gl.max(gr),
            0.0,
            Some((gl, gr)),
            bus,
            priority,
            occlusion,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn push_oneshot_internal(
        &mut self,
        clip: Arc<PcmClip>,
        gain: f32,
        pan: f32,
        stereo_gains: Option<(f32, f32)>,
        bus: AudioBus,
        priority: VoicePriority,
        occlusion: f32,
    ) -> bool {
        if clip.frame_count() == 0 {
            return false;
        }
        if self.oneshots.len() >= MAX_ONESHOT_VOICES {
            // Find the lowest-priority active voice (earliest index wins ties = oldest FIFO).
            let mut victim_idx: Option<usize> = None;
            let mut lowest_prio = VoicePriority::CriticalUi;
            for (idx, v) in self.oneshots.iter().enumerate() {
                if victim_idx.is_none() || v.priority < lowest_prio {
                    lowest_prio = v.priority;
                    victim_idx = Some(idx);
                }
            }
            if let Some(idx) = victim_idx {
                if lowest_prio > priority {
                    self.dropped_low_priority_voices =
                        self.dropped_low_priority_voices.saturating_add(1);
                    return false;
                }
                self.oneshots.remove(idx);
                self.evicted_voices = self.evicted_voices.saturating_add(1);
            }
        }
        let clean_occ = sanitize_occlusion(occlusion);
        self.oneshots.push(ActiveVoice {
            clip,
            frame_cursor: 0,
            gain: sanitize_gain(gain, MAX_VOICE_GAIN),
            pan: sanitize_pan(pan),
            stereo_gains,
            bus,
            priority,
            occlusion_target: clean_occ,
            occlusion_current: clean_occ,
            occlusion_lpf_l: 0.0,
            occlusion_lpf_r: 0.0,
        });
        true
    }

    /// Number of incoming lower-priority one-shot voices dropped because [`MAX_ONESHOT_VOICES`]
    /// was full of higher-priority voices.
    pub fn dropped_low_priority_count(&self) -> u64 {
        self.dropped_low_priority_voices
    }

    /// Number of active one-shot voices evicted to admit equal-or-higher priority voices.
    pub fn evicted_voice_count(&self) -> u64 {
        self.evicted_voices
    }

    /// Number of currently active one-shot voices matching `priority`.
    pub fn oneshot_count_with_priority(&self, priority: VoicePriority) -> usize {
        self.oneshots.iter().filter(|v| v.priority == priority).count()
    }

    /// Starts or replaces a named looping voice (capped at [`MAX_LOOP_VOICES`]), automatically routing music loop
    /// tags (`zone_music`, `music_ambient_slot`, `music_combat_slot`, `"music*"`) to [`AudioBus::Music`] and all
    /// other ambience/foley loops to [`AudioBus::Sfx`].
    pub fn set_loop(&mut self, tag: &str, clip: Arc<PcmClip>, gain: f32, pan: f32) {
        self.set_loop_on_bus(tag, clip, gain, pan, default_bus_for_loop_tag(tag));
    }

    /// Starts or replaces a named looping voice on an explicit [`AudioBus`] (capped at [`MAX_LOOP_VOICES`]).
    pub fn set_loop_on_bus(&mut self, tag: &str, clip: Arc<PcmClip>, gain: f32, pan: f32, bus: AudioBus) {
        if clip.frame_count() == 0 {
            return;
        }
        if !self.loops.contains_key(tag) && self.loops.len() >= MAX_LOOP_VOICES
            && let Some(evict_key) = self.loops.keys().next().cloned()
        {
            self.loops.remove(&evict_key);
        }
        let prev_occ = self.loops.get(tag).map(|v| (v.occlusion_current, v.occlusion_target));
        let (occ_cur, occ_tgt) = prev_occ.unwrap_or((0.0, 0.0));
        self.loops.insert(
            tag.to_string(),
            ActiveVoice {
                clip,
                frame_cursor: 0,
                gain: sanitize_gain(gain, MAX_VOICE_GAIN),
                pan: sanitize_pan(pan),
                stereo_gains: None,
                bus,
                priority: VoicePriority::WorldAmbient,
                occlusion_target: occ_tgt,
                occlusion_current: occ_cur,
                occlusion_lpf_l: 0.0,
                occlusion_lpf_r: 0.0,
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

    /// Updates gain and stereo pan (`-1.0..=1.0`) on an active named looping voice; returns `true`
    /// if the tag existed.
    pub fn set_loop_gain_pan(&mut self, tag: &str, gain: f32, pan: f32) -> bool {
        if let Some(v) = self.loops.get_mut(tag) {
            v.gain = sanitize_gain(gain, MAX_VOICE_GAIN);
            v.pan = sanitize_pan(pan);
            true
        } else {
            false
        }
    }

    /// Updates the target wall/doorway occlusion (`0.0..=1.0`) on an active named looping voice
    /// (smoothly ramped per sample in [`Self::mix_into_channels`] to avoid clicks; **UNVERIFIED**).
    pub fn set_loop_occlusion(&mut self, tag: &str, occlusion: f32) -> bool {
        if let Some(v) = self.loops.get_mut(tag) {
            v.occlusion_target = sanitize_occlusion(occlusion);
            true
        } else {
            false
        }
    }

    /// Atomically updates gain, stereo pan (`-1.0..=1.0`), and wall/doorway occlusion (`0.0..=1.0`)
    /// on an active named looping voice; returns `true` if the tag existed.
    pub fn set_loop_gain_pan_occlusion(
        &mut self,
        tag: &str,
        gain: f32,
        pan: f32,
        occlusion: f32,
    ) -> bool {
        if let Some(v) = self.loops.get_mut(tag) {
            v.gain = sanitize_gain(gain, MAX_VOICE_GAIN);
            v.pan = sanitize_pan(pan);
            v.occlusion_target = sanitize_occlusion(occlusion);
            true
        } else {
            false
        }
    }

    /// Returns the current target occlusion (`0.0..=1.0`) on an active named looping voice.
    pub fn loop_occlusion(&self, tag: &str) -> Option<f32> {
        self.loops.get(tag).map(|v| v.occlusion_target)
    }

    /// Returns `true` if a named looping voice with `tag` is currently active in the mixer.
    pub fn has_loop(&self, tag: &str) -> bool {
        self.loops.contains_key(tag)
    }

    /// Stops and removes a named looping voice; returns `true` if one was active.
    pub fn stop_loop(&mut self, tag: &str) -> bool {
        self.loops.remove(tag).is_some()
    }

    /// Starts or replaces the active voice-over / ECHO dialogue clip on [`VoiceOverBus`].
    pub fn set_voice_over(&mut self, line_id: u64, clip: Arc<PcmClip>, gain: f32) {
        self.voice_over.play(line_id, clip, gain);
    }

    /// Starts or replaces the active in-person (`!is_echo`) dialogue clip on [`VoiceOverBus`] with
    /// explicit 3D equal-power stereo gains `(gain_left, gain_right)` (**UNVERIFIED**).
    pub fn set_voice_over_stereo(
        &mut self,
        line_id: u64,
        clip: Arc<PcmClip>,
        gain_left: f32,
        gain_right: f32,
    ) {
        self.voice_over.play_stereo(line_id, clip, gain_left, gain_right);
    }

    /// Updates live 3D stereo gains on the active [`VoiceOverBus`] voice matching `line_id`.
    pub fn update_voice_over_stereo_gains(
        &mut self,
        line_id: u64,
        stereo_gains: Option<(f32, f32)>,
    ) {
        self.voice_over.update_stereo_gains(line_id, stereo_gains);
    }

    /// Stops any active voice-over / ECHO dialogue clip on [`VoiceOverBus`].
    pub fn stop_voice_over(&mut self) {
        self.voice_over.stop();
    }

    /// Marks whether a fallback-timed (subtitle-only) dialogue line is active for music/ambient ducking.
    pub fn set_voice_over_external_active(&mut self, active: bool) {
        self.voice_over.set_external_active(active);
    }

    /// Returns `true` if a decoded voice-over clip is currently playing on [`VoiceOverBus`].
    pub fn is_voice_over_playing(&self) -> bool {
        self.voice_over.is_playing()
    }

    /// Returns the current smooth music/ambient ducking gain (`DIALOG_DUCK_GAIN..=1.0`; **UNVERIFIED** host tuning).
    pub fn dialog_duck_factor(&self) -> f32 {
        self.voice_over.dialog_duck_factor()
    }

    /// Returns the current zero-alloc [`VoicePriority::Dialogue`] ducking gain
    /// (`DIALOGUE_PRIORITY_DUCK_GAIN` `0.60` while active, `1.0` when idle; **UNVERIFIED**).
    pub fn dialogue_priority_duck_gain(&self) -> f32 {
        self.dialogue_priority_duck.gain()
    }

    /// Returns `true` if any [`VoicePriority::Dialogue`] one-shot, loop, or [`VoiceOverBus`] voice
    /// is currently active.
    pub fn has_active_dialogue_voice(&self) -> bool {
        self.voice_over.is_ducking_active()
            || self
                .oneshots
                .iter()
                .any(|v| v.priority == VoicePriority::Dialogue && v.frame_cursor < v.clip.frame_count())
            || self
                .loops
                .values()
                .any(|v| v.priority == VoicePriority::Dialogue && v.clip.frame_count() > 0)
    }

    /// Returns a shared reference to the dedicated [`VoiceOverBus`].
    pub fn voice_over_bus(&self) -> &VoiceOverBus {
        &self.voice_over
    }

    /// Returns a mutable reference to the dedicated [`VoiceOverBus`].
    pub fn voice_over_bus_mut(&mut self) -> &mut VoiceOverBus {
        &mut self.voice_over
    }

    /// Real-time normalized RMS level (`0.0..=1.0`) of the [`VoiceOverBus`] over the most recently
    /// mixed block (**UNVERIFIED** host metering).
    pub fn voice_over_rms(&self) -> f32 {
        self.voice_over.current_rms()
    }

    /// Lock-free `f32::to_bits` atomic handle mirroring [`VoiceOverBus::current_rms`].
    pub fn voice_over_rms_atomic(&self) -> Arc<std::sync::atomic::AtomicU32> {
        self.voice_over.rms_atomic()
    }

    /// Stops all one-shot, looping, and voice-over voices immediately.
    pub fn stop_all(&mut self) {
        self.oneshots.clear();
        self.loops.clear();
        self.voice_over.stop();
        self.dialogue_priority_duck.reset();
        self.dialogue_oneshot_duck.reset();
        self.indoor_reverb.reset();
    }

    /// Sets the target indoor reverb preset (`AudioReverbPreset::OutdoorDry` bypasses all reverb/LPF).
    pub fn set_reverb_preset(&mut self, preset: AudioReverbPreset) {
        self.indoor_reverb.set_preset(preset);
    }

    /// Sets the target indoor acoustic parameters directly (zero heap allocation).
    pub fn set_indoor_acoustic_params(&mut self, params: IndoorAcousticParams) {
        self.indoor_reverb.set_params(params);
    }

    /// Resolves and sets the target indoor reverb preset from a cooked `WwiseSoundVolume::reverb_effect` name.
    pub fn set_indoor_reverb_effect(&mut self, effect_name: Option<&str>) {
        self.indoor_reverb.set_effect_name(effect_name);
    }

    /// Sets the target indoor acoustic parameters from a [`FirstHourAcousticZone`] preset (**UNVERIFIED**).
    pub fn set_first_hour_acoustic_zone(&mut self, zone: FirstHourAcousticZone) {
        self.indoor_reverb.set_params(zone.acoustic_params());
    }

    /// Smoothly transitions the mixer's indoor acoustic parameters toward `target_zone` using
    /// [`apply_acoustic_zone_transition`] (`dt`-clamped, NaN-safe, zero-panic; **UNVERIFIED**).
    pub fn apply_acoustic_zone_transition(
        &mut self,
        target_zone: FirstHourAcousticZone,
        dt_sec: f32,
        tau_sec: f32,
    ) -> IndoorAcousticParams {
        let next = apply_acoustic_zone_transition(
            self.indoor_reverb.target_params(),
            target_zone,
            dt_sec,
            tau_sec,
        );
        self.indoor_reverb.set_params(next);
        next
    }

    /// Returns the currently targeted [`AudioReverbPreset`].
    pub fn reverb_preset(&self) -> AudioReverbPreset {
        self.indoor_reverb.preset()
    }

    /// Returns the currently targeted [`IndoorAcousticParams`].
    pub fn indoor_acoustic_params(&self) -> IndoorAcousticParams {
        self.indoor_reverb.target_params()
    }

    /// Returns the current smoothed wet mix level (`0.0..=0.85`).
    pub fn reverb_wet_level(&self) -> f32 {
        self.indoor_reverb.current_wet()
    }

    /// Returns `true` when indoor reverb / muffling is fully settled in dry bypass mode.
    pub fn is_reverb_bypassed(&self) -> bool {
        self.indoor_reverb.is_bypassed()
    }

    /// Total number of currently active voices (one-shots + loops + active voice-over).
    pub fn active_voice_count(&self) -> usize {
        self.oneshots.len() + self.loops.len() + usize::from(self.voice_over.is_playing())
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
        let sfx_bus = self.sfx_gain;
        let music_bus = self.music_gain;
        let dialogue_bus = self.voice_over.bus_gain();
        let sample_rate = self.output_sample_rate;
        let dt_frame = 1.0 / (sample_rate.max(1) as f32);
        let occ_ramp_alpha = self.occlusion_ramp_alpha;

        let mut vo_energy_sq: f64 = 0.0;
        for frame in 0..frames {
            let (vo_l, vo_r, duck_gain) = self.voice_over.next_frame(sample_rate);
            let has_dialogue_oneshot_or_loop = self
                .oneshots
                .iter()
                .any(|v| v.priority == VoicePriority::Dialogue && v.frame_cursor < v.clip.frame_count())
                || self
                    .loops
                    .values()
                    .any(|v| v.priority == VoicePriority::Dialogue && v.clip.frame_count() > 0);
            let any_dialogue_active =
                has_dialogue_oneshot_or_loop || self.voice_over.is_ducking_active();
            let prio_duck = self
                .dialogue_priority_duck
                .step(any_dialogue_active, dt_frame);
            let oneshot_dlg_duck = self
                .dialogue_oneshot_duck
                .step(has_dialogue_oneshot_or_loop, dt_frame);
            let vo_l_s = sanitize_sample(vo_l);
            let vo_r_s = sanitize_sample(vo_r);
            vo_energy_sq += f64::from(vo_l_s) * f64::from(vo_l_s)
                + f64::from(vo_r_s) * f64::from(vo_r_s);
            let mut left = vo_l;
            let mut right = vo_r;
            let mut ext_amb_l = 0.0_f32;
            let mut ext_amb_r = 0.0_f32;

            for voice in &mut self.oneshots {
                let total = voice.clip.frame_count();
                if voice.frame_cursor < total {
                    let (raw_l, raw_r) = read_stereo_frame(&voice.clip, voice.frame_cursor);
                    let (l, r) =
                        voice.apply_occlusion_sample(raw_l, raw_r, sample_rate, occ_ramp_alpha);
                    let bus_mult = match voice.bus {
                        AudioBus::Sfx => sfx_bus,
                        AudioBus::Music => music_bus,
                        AudioBus::Dialogue => dialogue_bus,
                    };
                    let oneshot_duck = if voice.bus == AudioBus::Music
                        || matches!(
                            voice.priority,
                            VoicePriority::WorldAmbient | VoicePriority::FootstepFoley
                        ) {
                        prio_duck
                    } else {
                        1.0
                    };
                    let (gl, gr) = match voice.stereo_gains {
                        Some((gl, gr)) => (gl * bus_mult * oneshot_duck, gr * bus_mult * oneshot_duck),
                        None => pan_gains(voice.gain * bus_mult * oneshot_duck, voice.pan),
                    };
                    left += l * gl;
                    right += r * gr;
                    voice.frame_cursor += 1;
                }
            }

            for (tag, voice) in &mut self.loops {
                let total = voice.clip.frame_count();
                if total > 0 {
                    let idx = voice.frame_cursor % total;
                    let (raw_l, raw_r) = read_stereo_frame(&voice.clip, idx);
                    let (l, r) =
                        voice.apply_occlusion_sample(raw_l, raw_r, sample_rate, occ_ramp_alpha);
                    let bus_mult = match voice.bus {
                        AudioBus::Sfx => sfx_bus,
                        AudioBus::Music => music_bus,
                        AudioBus::Dialogue => dialogue_bus,
                    };
                    let duck = if voice.bus == AudioBus::Dialogue
                        || voice.priority == VoicePriority::Dialogue
                    {
                        1.0
                    } else if voice.bus == AudioBus::Music {
                        duck_gain.min(prio_duck)
                    } else if is_ambience_loop_tag(tag) {
                        let span = (1.0 - DIALOG_DUCK_GAIN).max(1e-4);
                        let progress = ((1.0 - duck_gain) / span).clamp(0.0, 1.0);
                        let vo_amb_duck = 1.0 - progress * (1.0 - AMBIENCE_DIALOG_DUCK_GAIN);
                        vo_amb_duck.min(oneshot_dlg_duck)
                    } else {
                        duck_gain.min(prio_duck)
                    };
                    let (gl, gr) = pan_gains(voice.gain * bus_mult * duck, voice.pan);
                    if is_outdoor_ambient_loop_tag(tag) {
                        ext_amb_l += l * gl;
                        ext_amb_r += r * gr;
                    } else {
                        left += l * gl;
                        right += r * gr;
                    }
                    voice.frame_cursor = (idx + 1) % total;
                }
            }

            let (proc_l, proc_r) = self.indoor_reverb.process_frame(left, right, ext_amb_l, ext_amb_r);
            let out_l = sanitize_sample(proc_l * master).clamp(-1.0, 1.0);
            let out_r = sanitize_sample(proc_r * master).clamp(-1.0, 1.0);
            let base = frame * channels;
            if channels == 1 {
                out[base] = sanitize_sample((out_l + out_r) * 0.5).clamp(-1.0, 1.0);
            } else {
                out[base] = out_l;
                out[base + 1] = out_r;
            }
        }

        let block_rms = if frames > 0 && vo_energy_sq.is_finite() && vo_energy_sq > 0.0 {
            sqrt_f64(vo_energy_sq / ((frames as f64) * 2.0)) as f32
        } else {
            0.0
        };
        self.voice_over.record_block_rms(block_rms);
        self.oneshots.retain(|v| v.frame_cursor < v.clip.frame_count());
        self.voice_over.retire_finished();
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

/// Default inner full-gain radius (Unreal Units) for [`compute_spatial_3d`] and [`AudioEngine::play_cue_3d`]
/// (**UNVERIFIED** host spatialization stand-in).
pub const DEFAULT_SPATIAL_INNER_RADIUS_UU: f32 = DEFAULT_SPATIAL_REF_DISTANCE_UU;

/// Maximum stereo pan magnitude applied by [`compute_spatial_gain_pan`] so hard-side sources remain audible in both
/// ears (**UNVERIFIED** host stand-in).
pub const SPATIAL_MAX_PAN: f32 = 0.85;

/// Minimum attenuated gain threshold below which 3D spatial playback skips queueing a voice
/// (**UNVERIFIED** host stand-in).
const SPATIAL_SILENCE_GAIN_EPS: f32 = 1e-4;

/// Named looping voice tag for [`AudioEngine`]'s dual-slot ambient / exploration music bed
/// (**UNVERIFIED** host stand-in).
pub const MUSIC_AMBIENT_LOOP_TAG: &str = "music_ambient_slot";

/// Named looping voice tag for [`AudioEngine`]'s dual-slot combat music bed
/// (**UNVERIFIED** host stand-in).
pub const MUSIC_COMBAT_LOOP_TAG: &str = "music_combat_slot";

/// Default equal-power crossfade duration (seconds) between ambient and combat music layers
/// (**UNVERIFIED** host transition curve).
pub const DEFAULT_MUSIC_CROSSFADE_SEC: f32 = 2.0;

/// 3D listener pose in Unreal Units (`Z`-up) for stereo panning and distance attenuation (**UNVERIFIED** host
/// stand-in; BL2's Wwise 3D positioning curves and obstruction/occlusion are not modelled here).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialAudioListener {
    pub eye: [f64; 3],
    pub forward: [f64; 3],
    pub right: [f64; 3],
}

impl Default for SpatialAudioListener {
    fn default() -> Self {
        Self {
            eye: [0.0, 0.0, 0.0],
            forward: [1.0, 0.0, 0.0],
            right: [0.0, 1.0, 0.0],
        }
    }
}

/// Computes equal-power stereo channel gains `(left, right)` for `pan` in `-1.0..=1.0` using
/// `angle = (pan + 1.0) * PI / 4` via `ow_core::num::{cos_f64, sin_f64}` (**UNVERIFIED** host pan law).
///
/// Satisfies `left^2 + right^2 == 1.0` across `[-1.0, 1.0]`:
/// - `pan = -1.0` (hard left)  -> `(1.0, 0.0)`
/// - `pan =  0.0` (center)     -> `(sqrt(0.5), sqrt(0.5))`
/// - `pan = +1.0` (hard right) -> `(0.0, 1.0)`
/// Non-finite inputs degrade safely to center pan (`0.0`).
pub fn equal_power_pan_gains(pan: f32) -> (f32, f32) {
    let p = sanitize_pan(pan);
    if p <= -1.0 {
        return (1.0, 0.0);
    }
    if p >= 1.0 {
        return (0.0, 1.0);
    }
    let angle = (f64::from(p) + 1.0) * std::f64::consts::FRAC_PI_4;
    let left = cos_f64(angle).clamp(0.0, 1.0) as f32;
    let right = sin_f64(angle).clamp(0.0, 1.0) as f32;
    (left, right)
}

/// Result of 3D equal-power spatialization returned by [`compute_spatial_3d`] (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialMixGains {
    /// Distance rolloff multiplier in `[0.0, 1.0]` (`1.0` inside inner radius, `0.0` at/beyond `max_dist_uu`).
    pub attenuation: f32,
    /// Stereo pan in `[-1.0, 1.0]` (`dot(to_source_dir, normalize(listener.right))`).
    pub pan: f32,
    /// Final left-channel linear gain (`base_gain * attenuation * cos((pan + 1) * PI / 4)`).
    pub left_gain: f32,
    /// Final right-channel linear gain (`base_gain * attenuation * sin((pan + 1) * PI / 4)`).
    pub right_gain: f32,
}

impl SpatialMixGains {
    pub const SILENT: Self = Self {
        attenuation: 0.0,
        pan: 0.0,
        left_gain: 0.0,
        right_gain: 0.0,
    };

    /// Returns `true` when either stereo channel exceeds the spatial silence floor.
    pub fn is_audible(&self) -> bool {
        self.left_gain.max(self.right_gain) > SPATIAL_SILENCE_GAIN_EPS
    }
}

/// Computes equal-power stereo gains and smooth inverse-quadratic distance rolloff for a 3D world source relative to
/// `listener` (**UNVERIFIED** host spatialization curve).
///
/// - Strict NaN/Inf guards: any non-finite coordinate, gain, or distance bound returns [`SpatialMixGains::SILENT`].
/// - Distance rolloff: exact `1.0` for `dist <= inner_radius_uu`, smooth strictly-decreasing inverse-quadratic fade
///   `(1 - t)^2 / (1 + t^2)` (`t = (dist - inner_radius) / (max_dist - inner_radius)`) between `inner_radius_uu` and
///   `max_dist_uu`, and exact `0.0` for `dist >= max_dist_uu`.
/// - Stereo pan: `dot(to_src_dir, normalize(listener.right))` clamped to `[-1.0, 1.0]`, applied via
///   [`equal_power_pan_gains`] (`cos`/`sin` through `ow_core::num::*`).
pub fn compute_spatial_3d(
    listener: &SpatialAudioListener,
    world_pos: [f64; 3],
    inner_radius_uu: f32,
    max_dist_uu: f32,
    base_gain: f32,
) -> SpatialMixGains {
    if !base_gain.is_finite()
        || base_gain <= 0.0
        || !inner_radius_uu.is_finite()
        || inner_radius_uu < 0.0
        || !max_dist_uu.is_finite()
        || max_dist_uu <= 0.0
        || !listener.eye.iter().all(|c| c.is_finite())
        || !listener.forward.iter().all(|c| c.is_finite())
        || !listener.right.iter().all(|c| c.is_finite())
        || !world_pos.iter().all(|c| c.is_finite())
    {
        return SpatialMixGains::SILENT;
    }

    let base = sanitize_gain(base_gain, MAX_VOICE_GAIN);
    if base <= 0.0 {
        return SpatialMixGains::SILENT;
    }

    let dx = world_pos[0] - listener.eye[0];
    let dy = world_pos[1] - listener.eye[1];
    let dz = world_pos[2] - listener.eye[2];
    let dist_sq = dx * dx + dy * dy + dz * dz;
    if !dist_sq.is_finite() {
        return SpatialMixGains::SILENT;
    }
    let dist = sqrt_f64(dist_sq);
    let max_d = f64::from(max_dist_uu);
    if !dist.is_finite() || dist >= max_d {
        return SpatialMixGains::SILENT;
    }

    let r_in = f64::from(inner_radius_uu).min(max_d);
    let attenuation_f64 = if dist <= r_in || r_in >= max_d {
        1.0
    } else {
        let span = max_d - r_in;
        if span <= 0.0 {
            1.0
        } else {
            let t = ((dist - r_in) / span).clamp(0.0, 1.0);
            let rem = 1.0 - t;
            ((rem * rem) / (1.0 + t * t)).clamp(0.0, 1.0)
        }
    };
    let attenuation = (attenuation_f64 as f32).clamp(0.0, 1.0);
    let scaled_gain = sanitize_gain(base * attenuation, MAX_VOICE_GAIN);
    if scaled_gain <= 0.0 {
        return SpatialMixGains::SILENT;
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
                (dot as f32).clamp(-1.0, 1.0)
            } else {
                0.0
            }
        }
    };

    let (pan_l, pan_r) = equal_power_pan_gains(pan);
    SpatialMixGains {
        attenuation,
        pan,
        left_gain: sanitize_gain(scaled_gain * pan_l, MAX_VOICE_GAIN),
        right_gain: sanitize_gain(scaled_gain * pan_r, MAX_VOICE_GAIN),
    }
}

/// Near distance (Unreal Units) below which outdoor air absorption leaves high frequencies unmuffled
/// (`20,000 Hz`; **UNVERIFIED** host DSP tuning).
pub const AIR_ABSORPTION_NEAR_DISTANCE_UU: f32 = 1_500.0;

/// Characteristic far distance (Unreal Units) across Pandora snow valleys over which outdoor air
/// absorption rolls off high frequencies steeply (**UNVERIFIED** host DSP tuning).
pub const AIR_ABSORPTION_FAR_DISTANCE_UU: f32 = 18_000.0;

/// Full-bandwidth bypass cutoff (Hz) returned for near-field sources (**UNVERIFIED** host DSP tuning).
pub const AIR_ABSORPTION_MAX_LPF_HZ: f32 = 20_000.0;

/// Minimum distant low-pass cutoff floor (Hz) so far-field shots/explosions keep an audible muffled
/// rumble (**UNVERIFIED** host DSP tuning).
pub const AIR_ABSORPTION_MIN_LPF_HZ: f32 = 1_200.0;

/// Exponential rolloff steepness across `[AIR_ABSORPTION_NEAR_DISTANCE_UU, AIR_ABSORPTION_FAR_DISTANCE_UU]`
/// (**UNVERIFIED** host DSP tuning).
pub const AIR_ABSORPTION_DECAY_RATE: f64 = 3.2;

/// Zero-allocation distance air-absorption low-pass filter cutoff (Hz) for distant gunshots,
/// explosions, and world impacts across open valleys (`> 1,500 uu`; **UNVERIFIED** host DSP curve).
///
/// - Smoothly and monotonically rolls off from [`AIR_ABSORPTION_MAX_LPF_HZ`] (`20,000 Hz` at
///   `<= 1,500 uu`) toward [`AIR_ABSORPTION_MIN_LPF_HZ`] (`1,200 Hz` in the far field).
/// - Strict NaN/Inf/negative guards:
///   - `NaN` returns [`AIR_ABSORPTION_MAX_LPF_HZ`] (safe finite bypass).
///   - Negative or `-Inf` returns [`AIR_ABSORPTION_MAX_LPF_HZ`].
///   - `+Inf` returns [`AIR_ABSORPTION_MIN_LPF_HZ`] (maximum atmospheric absorption).
/// - Flushes subnormal intermediates/output via [`flush_denormal`] for mixer hot-path safety.
#[inline]
pub fn compute_distance_air_absorption_lpf_hz(distance_uu: f32) -> f32 {
    if distance_uu.is_nan() {
        return AIR_ABSORPTION_MAX_LPF_HZ;
    }
    if distance_uu == f32::INFINITY {
        return AIR_ABSORPTION_MIN_LPF_HZ;
    }
    if !distance_uu.is_finite() || distance_uu <= AIR_ABSORPTION_NEAR_DISTANCE_UU {
        return AIR_ABSORPTION_MAX_LPF_HZ;
    }
    let span = f64::from(AIR_ABSORPTION_FAR_DISTANCE_UU - AIR_ABSORPTION_NEAR_DISTANCE_UU);
    let t = (f64::from(distance_uu) - f64::from(AIR_ABSORPTION_NEAR_DISTANCE_UU)) / span;
    let decay = flush_denormal(exp_f64(-AIR_ABSORPTION_DECAY_RATE * t.max(0.0)) as f32);
    let hz = AIR_ABSORPTION_MIN_LPF_HZ
        + (AIR_ABSORPTION_MAX_LPF_HZ - AIR_ABSORPTION_MIN_LPF_HZ) * decay;
    flush_denormal(hz).clamp(AIR_ABSORPTION_MIN_LPF_HZ, AIR_ABSORPTION_MAX_LPF_HZ)
}

/// Idle engine fundamental pitch (Hz) for an `Outrunner` (`LightRunner`) (**UNVERIFIED** host synth).
pub const OUTRUNNER_IDLE_RPM_HZ: f32 = 58.0;
/// Redline engine fundamental pitch (Hz) for an `Outrunner` (`LightRunner`) (**UNVERIFIED** host synth).
pub const OUTRUNNER_MAX_RPM_HZ: f32 = 215.0;
/// Extra engine fundamental pitch (Hz) added under `Outrunner` turbo boost (**UNVERIFIED** host synth).
pub const OUTRUNNER_BOOST_RPM_BONUS_HZ: f32 = 62.0;

/// Idle engine fundamental pitch (Hz) for a `BanditTechnical` (**UNVERIFIED** host synth).
pub const BANDIT_TECH_IDLE_RPM_HZ: f32 = 42.0;
/// Redline engine fundamental pitch (Hz) for a `BanditTechnical` (**UNVERIFIED** host synth).
pub const BANDIT_TECH_MAX_RPM_HZ: f32 = 152.0;
/// Extra engine fundamental pitch (Hz) added under `BanditTechnical` turbo boost (**UNVERIFIED** host synth).
pub const BANDIT_TECH_BOOST_RPM_BONUS_HZ: f32 = 44.0;

/// Vehicle chassis profile for procedural engine / turbo-boost / skid synthesis (**UNVERIFIED**
/// host DSP mapping matching `Outrunner` / `BanditTechnical` state).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum VehicleEngineChassis {
    /// Nimble Outrunner (`LightRunner`): higher revving engine tone and brighter turbo spool.
    #[default]
    Outrunner,
    /// Heavy Bandit Technical: deeper low-end growl and heavier turbo pitch.
    BanditTechnical,
}

#[inline]
fn sanitize_unit_f32(v: f32) -> f32 {
    if v.is_finite() {
        flush_denormal(v.clamp(0.0, 1.0))
    } else {
        0.0
    }
}

/// Zero-allocation, finite-guarded, `Send + Sync` synthesis parameters for procedural vehicle
/// engine rumble, turbo-boost whine, and tire-skid screech (**UNVERIFIED** host DSP tuning against
/// running `Borderlands2.exe`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleEngineAudioParams {
    /// Normalized vehicle speed ratio in `0.0..=1.0`.
    pub speed_ratio_01: f32,
    /// Normalized throttle engagement in `0.0..=1.0`.
    pub throttle_01: f32,
    /// Whether turbo/afterburner boost is currently engaged.
    pub boost_active: bool,
    /// Synthesized engine fundamental pitch (Hz), finite and bounded (**UNVERIFIED** host synth).
    pub rpm_pitch_hz: f32,
    /// Synthesized turbocharger/afterburner whine linear gain in `0.0..=1.0` (**UNVERIFIED** host synth).
    pub turbo_whine_gain: f32,
    /// Synthesized tire-skid / powerslide screech linear gain in `0.0..=1.0` (**UNVERIFIED** host synth).
    pub skid_screech_gain: f32,
}

impl Default for VehicleEngineAudioParams {
    fn default() -> Self {
        Self::from_vehicle_state(VehicleEngineChassis::Outrunner, 0.0, 0.0, false, 0.0)
    }
}

impl VehicleEngineAudioParams {
    /// Computes finite-guarded, denormal-flushed engine, turbo-whine, and tire-skid audio synth
    /// parameters for `chassis` from normalized driving inputs (**UNVERIFIED** host DSP curve).
    #[inline]
    pub fn from_vehicle_state(
        chassis: VehicleEngineChassis,
        speed_ratio_01: f32,
        throttle_01: f32,
        boost_active: bool,
        lateral_slip_01: f32,
    ) -> Self {
        let speed = sanitize_unit_f32(speed_ratio_01);
        let throttle = sanitize_unit_f32(throttle_01);
        let slip = sanitize_unit_f32(lateral_slip_01);

        let (idle_hz, max_hz, boost_bonus_hz) = match chassis {
            VehicleEngineChassis::Outrunner => (
                OUTRUNNER_IDLE_RPM_HZ,
                OUTRUNNER_MAX_RPM_HZ,
                OUTRUNNER_BOOST_RPM_BONUS_HZ,
            ),
            VehicleEngineChassis::BanditTechnical => (
                BANDIT_TECH_IDLE_RPM_HZ,
                BANDIT_TECH_MAX_RPM_HZ,
                BANDIT_TECH_BOOST_RPM_BONUS_HZ,
            ),
        };

        let load = (0.68 * speed + 0.32 * throttle).clamp(0.0, 1.0);
        let boost_hz = if boost_active { boost_bonus_hz } else { 0.0 };
        let rpm_pitch_hz =
            flush_denormal(idle_hz + (max_hz - idle_hz) * load + boost_hz)
                .clamp(idle_hz, max_hz + boost_bonus_hz);

        let turbo_whine_gain = if boost_active {
            sanitize_unit_f32(0.55 + 0.45 * speed)
        } else {
            sanitize_unit_f32(0.18 * speed * throttle)
        };

        let skid_speed_gate = (speed * 1.15).clamp(0.0, 1.0);
        let skid_screech_gain = sanitize_unit_f32(slip * skid_speed_gate);

        Self {
            speed_ratio_01: speed,
            throttle_01: throttle,
            boost_active,
            rpm_pitch_hz,
            turbo_whine_gain,
            skid_screech_gain,
        }
    }

    /// Convenience builder for an `Outrunner` (`LightRunner`) chassis state.
    #[inline]
    pub fn from_outrunner(
        speed_ratio_01: f32,
        throttle_01: f32,
        boost_active: bool,
        lateral_slip_01: f32,
    ) -> Self {
        Self::from_vehicle_state(
            VehicleEngineChassis::Outrunner,
            speed_ratio_01,
            throttle_01,
            boost_active,
            lateral_slip_01,
        )
    }

    /// Convenience builder for a `BanditTechnical` chassis state.
    #[inline]
    pub fn from_bandit_technical(
        speed_ratio_01: f32,
        throttle_01: f32,
        boost_active: bool,
        lateral_slip_01: f32,
    ) -> Self {
        Self::from_vehicle_state(
            VehicleEngineChassis::BanditTechnical,
            speed_ratio_01,
            throttle_01,
            boost_active,
            lateral_slip_01,
        )
    }

    /// Returns a sanitized copy with every numeric field guaranteed finite, clamped, and
    /// denormal-flushed.
    #[inline]
    pub fn sanitized(self) -> Self {
        let rpm = if self.rpm_pitch_hz.is_finite() {
            flush_denormal(self.rpm_pitch_hz.clamp(
                BANDIT_TECH_IDLE_RPM_HZ,
                OUTRUNNER_MAX_RPM_HZ + OUTRUNNER_BOOST_RPM_BONUS_HZ,
            ))
        } else {
            OUTRUNNER_IDLE_RPM_HZ
        };
        Self {
            speed_ratio_01: sanitize_unit_f32(self.speed_ratio_01),
            throttle_01: sanitize_unit_f32(self.throttle_01),
            boost_active: self.boost_active,
            rpm_pitch_hz: rpm,
            turbo_whine_gain: sanitize_unit_f32(self.turbo_whine_gain),
            skid_screech_gain: sanitize_unit_f32(self.skid_screech_gain),
        }
    }
}

/// Computes equal-power crossfade gains `(ambient_gain, combat_gain)` for combat blend weight `blend_0_to_1`
/// in `0.0..=1.0` using `cos`/`sin` via `ow_core::num::*` (**UNVERIFIED** transition curve).
///
/// Guarantees constant acoustic energy `ambient_gain^2 + combat_gain^2 == 1.0` with zero mid-fade loudness dip:
/// - `blend = 0.0` -> `(1.0, 0.0)` (full ambient / exploration)
/// - `blend = 0.5` -> `(sqrt(0.5), sqrt(0.5))`
/// - `blend = 1.0` -> `(0.0, 1.0)` (full combat)
/// Non-finite inputs degrade safely to `(1.0, 0.0)`.
pub fn equal_power_crossfade_gains(blend_0_to_1: f32) -> (f32, f32) {
    let w = if blend_0_to_1.is_finite() {
        blend_0_to_1.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if w <= 0.0 {
        return (1.0, 0.0);
    }
    if w >= 1.0 {
        return (0.0, 1.0);
    }
    let angle = f64::from(w) * std::f64::consts::FRAC_PI_2;
    let ambient = cos_f64(angle).clamp(0.0, 1.0) as f32;
    let combat = sin_f64(angle).clamp(0.0, 1.0) as f32;
    (ambient, combat)
}

/// Dual-slot ambient/exploration <-> combat music crossfade state (**UNVERIFIED** transition curve).
///
/// Tracks an ambient track slot, a combat track slot, a smooth `0.0..=1.0` combat blend weight interpolated over
/// [`DEFAULT_MUSIC_CROSSFADE_SEC`] (`2.0 s`), and a user `music_volume` multiplier (`0.0..=1.0`).
#[derive(Debug, Clone, PartialEq)]
pub struct DualSlotMusicState {
    ambient_event: Option<String>,
    ambient_base_gain: f32,
    combat_event: Option<String>,
    combat_base_gain: f32,
    combat_blend: f32,
    combat_target: f32,
    crossfade_sec: f32,
    music_volume: f32,
}

impl Default for DualSlotMusicState {
    fn default() -> Self {
        Self::new()
    }
}

impl DualSlotMusicState {
    pub fn new() -> Self {
        Self {
            ambient_event: None,
            ambient_base_gain: 1.0,
            combat_event: None,
            combat_base_gain: 1.0,
            combat_blend: 0.0,
            combat_target: 0.0,
            crossfade_sec: DEFAULT_MUSIC_CROSSFADE_SEC,
            music_volume: 1.0,
        }
    }

    pub fn with_crossfade_seconds(seconds: f32) -> Self {
        let mut s = Self::new();
        s.set_crossfade_sec(seconds);
        s
    }

    pub fn ambient_event(&self) -> Option<&str> {
        self.ambient_event.as_deref()
    }

    pub fn combat_event(&self) -> Option<&str> {
        self.combat_event.as_deref()
    }

    pub fn ambient_base_gain(&self) -> f32 {
        self.ambient_base_gain
    }

    pub fn combat_base_gain(&self) -> f32 {
        self.combat_base_gain
    }

    /// Current combat blend weight in `[0.0, 1.0]` (`0.0` = ambient, `1.0` = combat).
    pub fn combat_blend(&self) -> f32 {
        self.combat_blend
    }

    /// Target combat blend weight in `[0.0, 1.0]`.
    pub fn combat_target(&self) -> f32 {
        self.combat_target
    }

    pub fn is_combat_active(&self) -> bool {
        self.combat_target >= 0.5
    }

    pub fn crossfade_sec(&self) -> f32 {
        self.crossfade_sec
    }

    pub fn music_volume(&self) -> f32 {
        self.music_volume
    }

    pub fn set_crossfade_sec(&mut self, seconds: f32) {
        self.crossfade_sec = if seconds.is_finite() {
            seconds.max(0.0)
        } else {
            DEFAULT_MUSIC_CROSSFADE_SEC
        };
    }

    pub fn set_music_volume(&mut self, volume: f32) {
        self.music_volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    pub fn set_combat_active(&mut self, active: bool) {
        self.combat_target = if active { 1.0 } else { 0.0 };
    }

    pub fn set_combat_target(&mut self, target_0_to_1: f32) {
        if target_0_to_1.is_finite() {
            self.combat_target = target_0_to_1.clamp(0.0, 1.0);
        }
    }

    /// Equal-power crossfade weights `(ambient_w, combat_w)` before volume scaling (`amb_w^2 + combat_w^2 == 1.0`).
    pub fn normalized_gains(&self) -> (f32, f32) {
        equal_power_crossfade_gains(self.combat_blend)
    }

    /// Equal-power crossfade weights scaled by `music_volume` (`0.0..=1.0`).
    pub fn effective_gains(&self) -> (f32, f32) {
        let (amb_w, com_w) = self.normalized_gains();
        (amb_w * self.music_volume, com_w * self.music_volume)
    }

    /// Final per-slot linear mixer gains (`effective_gains * slot_base_gain`).
    pub fn slot_mixer_gains(&self) -> (f32, f32) {
        let (amb_eff, com_eff) = self.effective_gains();
        (
            sanitize_gain(amb_eff * self.ambient_base_gain, MAX_VOICE_GAIN),
            sanitize_gain(com_eff * self.combat_base_gain, MAX_VOICE_GAIN),
        )
    }

    /// Equal-power per-slot mixer gains before [`AudioMixer::music_gain`] bus scaling (`normalized_gains * base_gain`).
    ///
    /// Used internally when driving `AudioBus::Music` loops so `music_volume` is applied linearly once by
    /// [`AudioMixer`] rather than squared.
    fn unscaled_slot_mixer_gains(&self) -> (f32, f32) {
        let (amb_w, com_w) = self.normalized_gains();
        (
            sanitize_gain(amb_w * self.ambient_base_gain, MAX_VOICE_GAIN),
            sanitize_gain(com_w * self.combat_base_gain, MAX_VOICE_GAIN),
        )
    }

    /// Advances the combat blend weight smoothly toward `combat_target` by `dt_sec`, returning updated
    /// [`Self::effective_gains`] (`(ambient_gain, combat_gain)` scaled by `music_volume`).
    ///
    /// Non-finite or non-positive `dt_sec` values leave the blend weight unchanged.
    pub fn tick(&mut self, dt_sec: f32) -> (f32, f32) {
        if !self.combat_blend.is_finite() {
            self.combat_blend = 0.0;
        } else {
            self.combat_blend = self.combat_blend.clamp(0.0, 1.0);
        }
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return self.effective_gains();
        }
        if self.crossfade_sec <= 1e-6 {
            self.combat_blend = self.combat_target;
        } else {
            let step = (dt_sec / self.crossfade_sec).max(0.0);
            if step.is_finite() {
                if self.combat_blend < self.combat_target {
                    self.combat_blend = (self.combat_blend + step).min(self.combat_target).clamp(0.0, 1.0);
                } else if self.combat_blend > self.combat_target {
                    self.combat_blend = (self.combat_blend - step).max(self.combat_target).clamp(0.0, 1.0);
                }
            }
        }
        self.effective_gains()
    }
}

fn normalize_axis_or_keep(v: [f64; 3]) -> [f64; 3] {
    let sq = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    let len = if sq.is_finite() { sqrt_f64(sq) } else { 0.0 };
    if len.is_finite() && len > 1e-9 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        v
    }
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

/// Returns `true` if `event_name` is a 2D non-spatial cinematic Wwise event (`Ak_Play_Cin_*` / `Play_Cin_*`,
/// case-insensitive), such as `Ak_Play_Cin_Claptrap_Eye_Stolen` or boss intro titlecard stings.
///
/// Cinematic events play at full 2D volume without 3D distance attenuation even when a matinee camera moves
/// far from the emitter actor (**UNVERIFIED** host routing heuristic).
pub fn is_cinematic_2d_event_name(event_name: &str) -> bool {
    let lower = event_name.trim().to_ascii_lowercase();
    lower.starts_with("ak_play_cin_") || lower.starts_with("play_cin_")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct SwitchKey {
    len: u8,
    ids: [u32; INLINE_SWITCH_CAP],
}

impl SwitchKey {
    #[inline]
    fn from_slice(switches: &[u32]) -> Option<Self> {
        if switches.len() > INLINE_SWITCH_CAP {
            return None;
        }
        let mut ids = [0u32; INLINE_SWITCH_CAP];
        ids[..switches.len()].copy_from_slice(switches);
        Some(Self {
            len: switches.len() as u8,
            ids,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum DecodeKey {
    Clip(WwiseSourceRef),
    DialogLine(u64),
    VoPrewarm(u32, bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DialogCacheTarget {
    VoSource(u32, bool),
    Clip(WwiseSourceRef),
}

enum DecodeJob {
    Clip(WwiseSourceRef),
    DialogLine {
        line_id: u64,
        wem_source_id: Option<u32>,
        ak_event_id: Option<u32>,
        event_name: Option<String>,
        speaker: String,
        is_echo: bool,
        pick_counter: u64,
    },
}

pub(crate) struct AsyncDecodeResult {
    key: DecodeKey,
    clip: Option<Arc<PcmClip>>,
    dialog_cache: Option<DialogCacheTarget>,
    from_prewarm: bool,
}

impl AsyncDecodeResult {
    pub(crate) fn prewarm_clip(src: WwiseSourceRef, clip: Option<Arc<PcmClip>>) -> Self {
        Self {
            key: DecodeKey::Clip(src),
            clip,
            dialog_cache: None,
            from_prewarm: true,
        }
    }

    pub(crate) fn prewarm_vo_clip(source_id: u32, is_echo: bool, clip: Option<Arc<PcmClip>>) -> Self {
        Self {
            key: DecodeKey::VoPrewarm(source_id, is_echo),
            clip,
            dialog_cache: Some(DialogCacheTarget::VoSource(source_id, is_echo)),
            from_prewarm: true,
        }
    }
}

struct PendingOneshotPlayback {
    sources: Vec<WwiseSourceRef>,
    gain: f32,
    pan: f32,
    stereo_gains: Option<(f32, f32)>,
    bus: AudioBus,
    priority: VoicePriority,
    occlusion: f32,
    max_staleness_sec: f64,
    enqueued_at: Instant,
}

struct PendingLoopPlayback {
    src: WwiseSourceRef,
    gain: f32,
    pan: f32,
    bus: AudioBus,
    occlusion: f32,
}

struct AsyncDecodeWorker {
    req_tx: Option<mpsc::SyncSender<DecodeJob>>,
    shutdown: Arc<AtomicBool>,
    join_handle: Option<thread::JoinHandle<()>>,
}

impl AsyncDecodeWorker {
    fn spawn(
        store: Option<Arc<WwiseAudioStore>>,
        vo_catalog: Arc<WwiseVoCatalog>,
        output_sample_rate: u32,
        res_tx: mpsc::Sender<AsyncDecodeResult>,
    ) -> Option<Self> {
        let (req_tx, req_rx) = mpsc::sync_channel::<DecodeJob>(ASYNC_DECODE_QUEUE_CAPACITY);
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_worker = Arc::clone(&shutdown);
        let handle = thread::Builder::new()
            .name("ow-audio-decode".to_string())
            .spawn(move || {
                while let Ok(job) = req_rx.recv() {
                    if shutdown_worker.load(Ordering::Acquire) {
                        break;
                    }
                    let result = match job {
                        DecodeJob::Clip(src) => {
                            let clip = decode_clip_from_sources(
                                store.as_deref(),
                                &vo_catalog,
                                src,
                                output_sample_rate,
                                false,
                            );
                            AsyncDecodeResult {
                                key: DecodeKey::Clip(src),
                                clip,
                                dialog_cache: None,
                                from_prewarm: false,
                            }
                        }
                        DecodeJob::DialogLine {
                            line_id,
                            wem_source_id,
                            ak_event_id,
                            event_name,
                            speaker,
                            is_echo,
                            pick_counter,
                        } => {
                            let (clip, dialog_cache) = decode_dialog_from_sources(
                                store.as_deref(),
                                &vo_catalog,
                                wem_source_id,
                                ak_event_id,
                                event_name.as_deref(),
                                &speaker,
                                is_echo,
                                pick_counter,
                                output_sample_rate,
                            );
                            AsyncDecodeResult {
                                key: DecodeKey::DialogLine(line_id),
                                clip,
                                dialog_cache,
                                from_prewarm: false,
                            }
                        }
                    };
                    if res_tx.send(result).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            req_tx: Some(req_tx),
            shutdown,
            join_handle: Some(handle),
        })
    }
}

impl Drop for AsyncDecodeWorker {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        self.req_tx.take();
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

pub(crate) fn decode_clip_from_sources(
    store: Option<&WwiseAudioStore>,
    vo_catalog: &WwiseVoCatalog,
    src: WwiseSourceRef,
    output_sample_rate: u32,
    apply_echo: bool,
) -> Option<Arc<PcmClip>> {
    let wem = store
        .and_then(|s| s.read_wem(&src).ok())
        .or_else(|| vo_catalog.read_wem_source(&src).ok())?;
    let decoded = decode_wem_to_pcm(&wem).ok()?;
    let stereo = decoded.to_stereo_at_rate(output_sample_rate);
    let ready = if apply_echo {
        apply_echo_radio_filter(&stereo)
    } else {
        stereo
    };
    Some(Arc::new(ready))
}

fn decode_vo_from_sources(
    store: Option<&WwiseAudioStore>,
    vo_catalog: &WwiseVoCatalog,
    source_id: u32,
    output_sample_rate: u32,
    is_echo: bool,
) -> Option<Arc<PcmClip>> {
    let wem = vo_catalog
        .read_vo_wem_by_source_id(source_id)
        .ok()
        .or_else(|| {
            store.and_then(|s| {
                s.read_wem(&WwiseSourceRef { bank_id: 0, source_id, in_bank: false })
                    .ok()
            })
        })?;
    let decoded = decode_wem_to_pcm(&wem).ok()?;
    let stereo = decoded.to_stereo_at_rate(output_sample_rate);
    let ready = if is_echo {
        apply_echo_radio_filter(&stereo)
    } else {
        stereo
    };
    Some(Arc::new(ready))
}

#[allow(clippy::too_many_arguments)]
fn decode_dialog_from_sources(
    store: Option<&WwiseAudioStore>,
    vo_catalog: &WwiseVoCatalog,
    wem_source_id: Option<u32>,
    ak_event_id: Option<u32>,
    event_name: Option<&str>,
    speaker: &str,
    is_echo: bool,
    pick_counter: u64,
    output_sample_rate: u32,
) -> (Option<Arc<PcmClip>>, Option<DialogCacheTarget>) {
    let trimmed_event = event_name.map(str::trim).filter(|ev| !ev.is_empty());
    let has_explicit_target =
        wem_source_id.is_some() || ak_event_id.is_some() || event_name.is_some();

    if let Some(source_id) = wem_source_id
        && let Some(clip) =
            decode_vo_from_sources(store, vo_catalog, source_id, output_sample_rate, is_echo)
    {
        return (Some(clip), Some(DialogCacheTarget::VoSource(source_id, is_echo)));
    }
    if let Some(event_id) = ak_event_id
        && let Some(res) = decode_first_event_id_source(
            store,
            vo_catalog,
            event_id,
            is_echo,
            pick_counter,
            output_sample_rate,
        )
    {
        return res;
    }
    if let Some(ev) = trimmed_event
        && let Some(res) = decode_first_event_source(
            store,
            vo_catalog,
            ev,
            is_echo,
            pick_counter,
            output_sample_rate,
        )
    {
        return res;
    }
    if has_explicit_target {
        eprintln!(
            "ow-host audio: explicit dialog VO failed to resolve (speaker={speaker:?}, wem_source_id={wem_source_id:?}, ak_event_id={ak_event_id:?}, event_name={trimmed_event:?}); refusing random-banter fallback"
        );
        return (None, None);
    }
    // Generic NPC chatter only (when NO wem_source_id, ak_event_id, or event_name was specified).
    let candidates = speaker_vo_event_candidates(speaker);
    if !candidates.is_empty() {
        let start = (pick_counter as usize) % candidates.len();
        for offset in 0..candidates.len() {
            let candidate = candidates[(start + offset) % candidates.len()];
            if let Some(res) =
                decode_first_event_source(store, vo_catalog, candidate, is_echo, pick_counter, output_sample_rate)
            {
                return res;
            }
        }
    }
    (None, None)
}

fn decode_first_event_id_source(
    store: Option<&WwiseAudioStore>,
    vo_catalog: &WwiseVoCatalog,
    event_id: u32,
    is_echo: bool,
    pick_counter: u64,
    output_sample_rate: u32,
) -> Option<(Option<Arc<PcmClip>>, Option<DialogCacheTarget>)> {
    let mut sources: Vec<WwiseSourceRef> = Vec::new();
    if let Some(s) = store {
        for layer in s.resolve_event_action_layers_by_id(event_id, &[SWITCH_FIRST_PERSON]) {
            if !layer.is_empty() {
                let start = (pick_counter as usize) % layer.len();
                for offset in 0..layer.len() {
                    sources.push(layer[(start + offset) % layer.len()]);
                }
                break;
            }
        }
        if sources.is_empty() {
            let by_id = s.resolve_event_by_id_with_switches(event_id, &[SWITCH_FIRST_PERSON]);
            if !by_id.is_empty() {
                let start = (pick_counter as usize) % by_id.len();
                for offset in 0..by_id.len() {
                    sources.push(by_id[(start + offset) % by_id.len()]);
                }
            }
        }
    }
    if sources.is_empty() && !vo_catalog.is_empty() {
        let vo_sources = vo_catalog.resolve_event_by_id(event_id);
        if !vo_sources.is_empty() {
            let start = (pick_counter as usize) % vo_sources.len();
            for offset in 0..vo_sources.len() {
                sources.push(vo_sources[(start + offset) % vo_sources.len()]);
            }
        }
    }
    for src in sources {
        if let Some(clip) = decode_clip_from_sources(store, vo_catalog, src, output_sample_rate, is_echo) {
            let target = if is_echo {
                DialogCacheTarget::VoSource(src.source_id, true)
            } else {
                DialogCacheTarget::Clip(src)
            };
            return Some((Some(clip), Some(target)));
        }
    }
    None
}

fn decode_first_event_source(
    store: Option<&WwiseAudioStore>,
    vo_catalog: &WwiseVoCatalog,
    event_name: &str,
    is_echo: bool,
    pick_counter: u64,
    output_sample_rate: u32,
) -> Option<(Option<Arc<PcmClip>>, Option<DialogCacheTarget>)> {
    let mut sources: Vec<WwiseSourceRef> = Vec::new();
    if let Some(s) = store {
        for layer in s.resolve_event_action_layers_with_switches(event_name, &[SWITCH_FIRST_PERSON]) {
            if !layer.is_empty() {
                let start = (pick_counter as usize) % layer.len();
                for offset in 0..layer.len() {
                    sources.push(layer[(start + offset) % layer.len()]);
                }
                break;
            }
        }
    }
    if sources.is_empty() && !vo_catalog.is_empty() {
        let vo_sources = vo_catalog.resolve_event_sources(event_name);
        if !vo_sources.is_empty() {
            let start = (pick_counter as usize) % vo_sources.len();
            for offset in 0..vo_sources.len() {
                sources.push(vo_sources[(start + offset) % vo_sources.len()]);
            }
        }
    }
    for src in sources {
        if let Some(clip) = decode_clip_from_sources(store, vo_catalog, src, output_sample_rate, is_echo) {
            let target = if is_echo {
                DialogCacheTarget::VoSource(src.source_id, true)
            } else {
                DialogCacheTarget::Clip(src)
            };
            return Some((Some(clip), Some(target)));
        }
    }
    None
}

/// Real-time host audio engine combining [`WwiseAudioStore`], decoded [`PcmClip`] cache, [`AudioMixer`], and an
/// optional `cpal` output stream.
///
/// Degrades gracefully to a silent/headless mixer whenever no OS audio output device is available (CI, headless
/// `--slice-gate`, RDP) or when the cooked folder contains no `.pck` archives.
pub struct AudioEngine {
    _stream: Option<cpal::Stream>,
    mixer: Arc<Mutex<AudioMixer>>,
    voice_over_rms_bits: Arc<std::sync::atomic::AtomicU32>,
    store: Option<Arc<WwiseAudioStore>>,
    store_open_error: Option<String>,
    vo_catalog: Arc<WwiseVoCatalog>,
    clip_cache: BTreeMap<WwiseSourceRef, Arc<PcmClip>>,
    loop_clip_cache: BTreeMap<WwiseSourceRef, Arc<PcmClip>>,
    clip_cache_order: VecDeque<WwiseSourceRef>,
    clip_cache_bytes: usize,
    vo_clip_cache: BTreeMap<(u32, bool), Arc<PcmClip>>,
    vo_clip_cache_order: VecDeque<(u32, bool)>,
    vo_clip_cache_bytes: usize,
    event_layers_cache: BTreeMap<String, BTreeMap<SwitchKey, Arc<[Vec<WwiseSourceRef>]>>>,
    event_layers_entry_count: usize,
    event_cache_order: VecDeque<(String, SwitchKey)>,
    dialog_queue: DialogQueueState,
    master_volume: f32,
    sfx_volume: f32,
    voice_over_gain: f32,
    pick_counter: u64,
    output_sample_rate: u32,
    has_output_device: bool,
    async_decode_enabled: bool,
    async_res_tx: mpsc::Sender<AsyncDecodeResult>,
    async_res_rx: mpsc::Receiver<AsyncDecodeResult>,
    decode_worker: Option<AsyncDecodeWorker>,
    in_flight_decodes: BTreeSet<DecodeKey>,
    deferred_decode_jobs: VecDeque<(DecodeKey, DecodeJob)>,
    deferred_decode_keys: BTreeSet<DecodeKey>,
    max_decode_submissions_per_frame: usize,
    frame_decode_submissions: usize,
    failed_decode_clips: BTreeSet<WwiseSourceRef>,
    pending_oneshots: VecDeque<PendingOneshotPlayback>,
    pending_loops: BTreeMap<String, PendingLoopPlayback>,
    pending_dialog_lines: BTreeSet<u64>,
    async_prewarmed_clips: usize,
    listener: SpatialAudioListener,
    music_state: DualSlotMusicState,
    indoor_acoustic_params: IndoorAcousticParams,
}

impl AudioEngine {
    /// Creates an audio engine for `cooked_dir`, opening the default OS audio device if available and indexing BL2's
    /// Wwise `.pck` archives. Never panics or returns a fatal error if audio hardware or archives are absent.
    pub fn new_optional(cooked_dir: impl AsRef<Path>) -> Self {
        let (stream, mixer, output_sample_rate) = open_optional_output_stream();
        let voice_over_rms_bits = mixer
            .lock()
            .map(|m| m.voice_over_rms_atomic())
            .unwrap_or_else(|_| Arc::new(std::sync::atomic::AtomicU32::new(0)));
        let has_output_device = stream.is_some();
        let (store, store_open_error) = match WwiseAudioStore::open(cooked_dir.as_ref()) {
            Ok(s) => (Some(Arc::new(s)), None),
            Err(err) => {
                let msg = format!(
                    "ow-host audio WARNING: failed to open Wwise .pck archives under {}: {err} (expected Audio_Banks.pck / Audio_Streaming.pck directly or under Audio/ or Audio/Windows/; on Linux check steamassets/willowgame/cookedpcconsole casing)",
                    cooked_dir.as_ref().display()
                );
                eprintln!("{msg}");
                (None, Some(msg))
            }
        };
        let vo_catalog = Arc::new(WwiseVoCatalog::discover(cooked_dir.as_ref(), None));
        let (async_res_tx, async_res_rx) = mpsc::channel();
        Self {
            _stream: stream,
            mixer,
            voice_over_rms_bits,
            store,
            store_open_error,
            vo_catalog,
            clip_cache: BTreeMap::new(),
            loop_clip_cache: BTreeMap::new(),
            clip_cache_order: VecDeque::new(),
            clip_cache_bytes: 0,
            vo_clip_cache: BTreeMap::new(),
            vo_clip_cache_order: VecDeque::new(),
            vo_clip_cache_bytes: 0,
            event_layers_cache: BTreeMap::new(),
            event_layers_entry_count: 0,
            event_cache_order: VecDeque::new(),
            dialog_queue: DialogQueueState::new(),
            master_volume: 1.0,
            sfx_volume: 1.0,
            voice_over_gain: 1.0,
            pick_counter: 0,
            output_sample_rate,
            has_output_device,
            async_decode_enabled: false,
            async_res_tx,
            async_res_rx,
            decode_worker: None,
            in_flight_decodes: BTreeSet::new(),
            deferred_decode_jobs: VecDeque::new(),
            deferred_decode_keys: BTreeSet::new(),
            max_decode_submissions_per_frame: MAX_DECODE_SUBMISSIONS_PER_FRAME,
            frame_decode_submissions: 0,
            failed_decode_clips: BTreeSet::new(),
            pending_oneshots: VecDeque::new(),
            pending_loops: BTreeMap::new(),
            pending_dialog_lines: BTreeSet::new(),
            async_prewarmed_clips: 0,
            listener: SpatialAudioListener::default(),
            music_state: DualSlotMusicState::new(),
            indoor_acoustic_params: IndoorAcousticParams::default(),
        }
    }

    /// Creates a headless audio engine (never touches hardware audio devices) at `sample_rate` Hz.
    pub fn new_headless(cooked_dir: Option<&Path>, sample_rate: u32) -> Self {
        let rate = sample_rate.max(1);
        let (store, store_open_error) = match cooked_dir {
            Some(dir) => match WwiseAudioStore::open(dir) {
                Ok(s) => (Some(Arc::new(s)), None),
                Err(err) => (
                    None,
                    Some(format!(
                        "WwiseAudioStore::open({}) failed: {err}",
                        dir.display()
                    )),
                ),
            },
            None => (None, None),
        };
        let vo_catalog = Arc::new(
            cooked_dir
                .map(|dir| WwiseVoCatalog::discover(dir, None))
                .unwrap_or_else(|| WwiseVoCatalog::empty(None)),
        );
        let (async_res_tx, async_res_rx) = mpsc::channel();
        let mixer_inner = AudioMixer::new(rate);
        let voice_over_rms_bits = mixer_inner.voice_over_rms_atomic();
        Self {
            _stream: None,
            mixer: Arc::new(Mutex::new(mixer_inner)),
            voice_over_rms_bits,
            store,
            store_open_error,
            vo_catalog,
            clip_cache: BTreeMap::new(),
            loop_clip_cache: BTreeMap::new(),
            clip_cache_order: VecDeque::new(),
            clip_cache_bytes: 0,
            vo_clip_cache: BTreeMap::new(),
            vo_clip_cache_order: VecDeque::new(),
            vo_clip_cache_bytes: 0,
            event_layers_cache: BTreeMap::new(),
            event_layers_entry_count: 0,
            event_cache_order: VecDeque::new(),
            dialog_queue: DialogQueueState::new(),
            master_volume: 1.0,
            sfx_volume: 1.0,
            voice_over_gain: 1.0,
            pick_counter: 0,
            output_sample_rate: rate,
            has_output_device: false,
            async_decode_enabled: false,
            async_res_tx,
            async_res_rx,
            decode_worker: None,
            in_flight_decodes: BTreeSet::new(),
            deferred_decode_jobs: VecDeque::new(),
            deferred_decode_keys: BTreeSet::new(),
            max_decode_submissions_per_frame: MAX_DECODE_SUBMISSIONS_PER_FRAME,
            frame_decode_submissions: 0,
            failed_decode_clips: BTreeSet::new(),
            pending_oneshots: VecDeque::new(),
            pending_loops: BTreeMap::new(),
            pending_dialog_lines: BTreeSet::new(),
            async_prewarmed_clips: 0,
            listener: SpatialAudioListener::default(),
            music_state: DualSlotMusicState::new(),
            indoor_acoustic_params: IndoorAcousticParams::default(),
        }
    }

    /// Builder toggle enabling or disabling non-blocking background `.wem` decoding on cache misses.
    ///
    /// Default is `false` so headless unit tests remain 100% deterministic; live [`cues::PlayAudioBridge::new`]
    /// enables async decode (`true`) so `.pck` I/O and Vorbis decoding never stall the main render thread.
    pub fn with_async_decode(mut self, enabled: bool) -> Self {
        self.set_async_decode(enabled);
        self
    }

    /// Enables or disables non-blocking background `.wem` decoding on cache misses.
    pub fn set_async_decode(&mut self, enabled: bool) {
        self.async_decode_enabled = enabled;
        if enabled {
            self.ensure_decode_worker();
        } else {
            self.decode_worker = None;
            self.in_flight_decodes.clear();
            self.deferred_decode_jobs.clear();
            self.deferred_decode_keys.clear();
            self.frame_decode_submissions = 0;
            self.pending_oneshots.clear();
            self.pending_loops.clear();
            self.pending_dialog_lines.clear();
        }
    }

    /// Diagnostic error captured when [`WwiseAudioStore::open`] failed during engine creation, if any.
    pub fn store_open_error(&self) -> Option<&str> {
        self.store_open_error.as_deref()
    }

    /// Returns `true` when non-blocking background decoding is enabled for cache misses.
    pub fn is_async_decode_enabled(&self) -> bool {
        self.async_decode_enabled
    }

    /// Number of currently in-flight background decode requests.
    pub fn pending_async_decode_count(&self) -> usize {
        self.in_flight_decodes.len()
    }

    /// Number of decode requests queued locally after hitting the per-frame submission cap.
    pub fn deferred_decode_count(&self) -> usize {
        self.deferred_decode_jobs.len()
    }

    /// Maximum number of background decode jobs submitted to the worker in a single frame (**UNVERIFIED**).
    pub fn max_decode_submissions_per_frame(&self) -> usize {
        self.max_decode_submissions_per_frame
    }

    /// Sets the per-frame background decode submission cap (`>= 1`; **UNVERIFIED** host tuning).
    pub fn set_max_decode_submissions_per_frame(&mut self, cap: usize) {
        self.max_decode_submissions_per_frame = cap.max(1);
    }

    /// Number of background decode jobs submitted during the current frame window.
    pub fn frame_decode_submissions(&self) -> usize {
        self.frame_decode_submissions
    }

    /// Resets the per-frame decode submission counter (called automatically at the start of [`Self::poll_async_decodes`]).
    pub fn reset_frame_decode_budget(&mut self) {
        self.frame_decode_submissions = 0;
    }

    /// Number of one-shot playback requests currently waiting for an in-flight async decode.
    pub fn pending_oneshot_count(&self) -> usize {
        self.pending_oneshots.len()
    }

    /// Returns `true` if any active or queued dialogue line is waiting for an in-flight async VO decode.
    pub fn has_pending_dialog_audio(&self) -> bool {
        !self.pending_dialog_lines.is_empty()
    }

    /// Number of decoded clips populated into the cache by background prewarm threads.
    pub fn async_prewarmed_clip_count(&self) -> usize {
        self.async_prewarmed_clips
    }

    pub(crate) fn store_arc(&self) -> Option<Arc<WwiseAudioStore>> {
        self.store.as_ref().map(Arc::clone)
    }

    pub(crate) fn vo_catalog_arc(&self) -> Arc<WwiseVoCatalog> {
        Arc::clone(&self.vo_catalog)
    }

    pub(crate) fn async_result_sender(&self) -> mpsc::Sender<AsyncDecodeResult> {
        self.async_res_tx.clone()
    }

    fn ensure_decode_worker(&mut self) {
        if !self.async_decode_enabled || self.decode_worker.is_some() {
            return;
        }
        if self.store.is_none() && self.vo_catalog.is_empty() {
            return;
        }
        self.decode_worker = AsyncDecodeWorker::spawn(
            self.store.as_ref().map(Arc::clone),
            Arc::clone(&self.vo_catalog),
            self.output_sample_rate,
            self.async_res_tx.clone(),
        );
    }

    fn submit_decode_job(&mut self, key: DecodeKey, job: DecodeJob) -> bool {
        self.submit_decode_job_with_priority(key, job, false)
    }

    fn submit_decode_job_with_priority(&mut self, key: DecodeKey, job: DecodeJob, high_priority: bool) -> bool {
        if self.in_flight_decodes.contains(&key) || self.deferred_decode_keys.contains(&key) {
            return true;
        }
        self.ensure_decode_worker();
        if self.decode_worker.as_ref().and_then(|w| w.req_tx.as_ref()).is_none() {
            return false;
        }
        if !high_priority && self.frame_decode_submissions >= self.max_decode_submissions_per_frame {
            return self.enqueue_deferred_decode_job(key, job, false);
        }
        let send_res = self
            .decode_worker
            .as_ref()
            .and_then(|w| w.req_tx.as_ref())
            .map(|tx| tx.try_send(job));
        match send_res {
            Some(Ok(())) => {
                self.in_flight_decodes.insert(key);
                self.frame_decode_submissions = self.frame_decode_submissions.saturating_add(1);
                true
            }
            Some(Err(mpsc::TrySendError::Full(returned_job))) => {
                self.enqueue_deferred_decode_job(key, returned_job, high_priority)
            }
            Some(Err(mpsc::TrySendError::Disconnected(_))) | None => false,
        }
    }

    fn enqueue_deferred_decode_job(&mut self, key: DecodeKey, job: DecodeJob, high_priority: bool) -> bool {
        if self.deferred_decode_keys.contains(&key) {
            return true;
        }
        if self.deferred_decode_jobs.len() >= MAX_DEFERRED_DECODE_JOBS {
            if high_priority {
                if let Some((evicted_key, _)) = self.deferred_decode_jobs.pop_back() {
                    self.deferred_decode_keys.remove(&evicted_key);
                    if let DecodeKey::DialogLine(evicted_id) = evicted_key {
                        self.pending_dialog_lines.remove(&evicted_id);
                    }
                }
            } else {
                return false;
            }
        }
        self.deferred_decode_keys.insert(key);
        if high_priority {
            self.deferred_decode_jobs.push_front((key, job));
        } else {
            self.deferred_decode_jobs.push_back((key, job));
        }
        true
    }

    fn flush_deferred_decode_jobs(&mut self, budget: usize) -> usize {
        if self.deferred_decode_jobs.is_empty() || budget == 0 {
            return 0;
        }
        self.ensure_decode_worker();
        let Some(tx) = self.decode_worker.as_ref().and_then(|w| w.req_tx.as_ref()) else {
            return 0;
        };
        let mut submitted = 0usize;
        while submitted < budget {
            let Some((key, job)) = self.deferred_decode_jobs.pop_front() else {
                break;
            };
            self.deferred_decode_keys.remove(&key);
            if self.in_flight_decodes.contains(&key) {
                continue;
            }
            match tx.try_send(job) {
                Ok(()) => {
                    self.in_flight_decodes.insert(key);
                    self.frame_decode_submissions = self.frame_decode_submissions.saturating_add(1);
                    submitted += 1;
                }
                Err(mpsc::TrySendError::Full(returned_job)) => {
                    self.deferred_decode_keys.insert(key);
                    self.deferred_decode_jobs.push_front((key, returned_job));
                    break;
                }
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    break;
                }
            }
        }
        submitted
    }

    /// Non-blocking drain of completed background decodes into the clip caches, resetting the per-frame decode
    /// submission budget, flushing up to [`Self::max_decode_submissions_per_frame`] deferred jobs, and immediately
    /// triggering any pending one-shot, looping, or dialogue playback requests whose clips just arrived.
    ///
    /// Returns the number of newly decoded clips received during this poll.
    pub fn poll_async_decodes(&mut self) -> usize {
        self.frame_decode_submissions = 0;
        let mut received = 0usize;
        while let Ok(res) = self.async_res_rx.try_recv() {
            if self.apply_async_decode_result(res) {
                received += 1;
            }
        }
        // If the background decode worker exited/panicked unexpectedly while jobs were in flight,
        // release latched in-flight & pending-dialog keys so playback/NPC barks never wedge.
        if self.decode_worker.as_ref().is_some_and(|w| {
            w.join_handle
                .as_ref()
                .is_some_and(thread::JoinHandle::is_finished)
        }) {
            self.decode_worker = None;
            self.in_flight_decodes.clear();
            self.pending_dialog_lines.clear();
            if self.async_decode_enabled {
                self.ensure_decode_worker();
            }
        }
        let budget = self.max_decode_submissions_per_frame;
        let _ = self.flush_deferred_decode_jobs(budget);
        self.dispatch_ready_pending_playbacks();
        received
    }

    /// Waits boundedly until all currently in-flight and deferred live async decode jobs complete and drains them
    /// into caches and playback queues. Intended for deterministic unit tests and clean synchronization.
    pub fn drain_async_decodes(&mut self) -> usize {
        let mut total = self.poll_async_decodes();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !self.in_flight_decodes.is_empty() || !self.deferred_decode_jobs.is_empty() {
            let _ = self.flush_deferred_decode_jobs(MAX_DEFERRED_DECODE_JOBS);
            if self.in_flight_decodes.is_empty() {
                break;
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let rem = deadline.saturating_duration_since(now);
            match self.async_res_rx.recv_timeout(rem) {
                Ok(res) => {
                    if self.apply_async_decode_result(res) {
                        total += 1;
                    }
                    total += self.poll_async_decodes();
                }
                Err(_) => break,
            }
        }
        self.dispatch_ready_pending_playbacks();
        total
    }

    fn apply_async_decode_result(&mut self, res: AsyncDecodeResult) -> bool {
        self.in_flight_decodes.remove(&res.key);
        match res.key {
            DecodeKey::Clip(src) => match res.clip {
                Some(clip) => {
                    let newly_inserted = if res.from_prewarm {
                        self.insert_prewarm_clip_cache(src, clip)
                    } else {
                        self.insert_clip_cache(src, clip)
                    };
                    if res.from_prewarm && newly_inserted {
                        self.async_prewarmed_clips = self.async_prewarmed_clips.saturating_add(1);
                    }
                    newly_inserted || !res.from_prewarm
                }
                None => {
                    if !res.from_prewarm && self.failed_decode_clips.len() < MAX_FAILED_DECODE_KEYS {
                        self.failed_decode_clips.insert(src);
                    }
                    false
                }
            },
            DecodeKey::VoPrewarm(source_id, is_echo) => match res.clip {
                Some(clip) => {
                    let newly_inserted = self.insert_vo_clip_cache((source_id, is_echo), clip);
                    if res.from_prewarm && newly_inserted {
                        self.async_prewarmed_clips = self.async_prewarmed_clips.saturating_add(1);
                    }
                    true
                }
                None => false,
            },
            DecodeKey::DialogLine(line_id) => {
                self.pending_dialog_lines.remove(&line_id);
                let Some(clip) = res.clip else {
                    return false;
                };
                if let Some(target) = res.dialog_cache {
                    match target {
                        DialogCacheTarget::VoSource(source_id, is_echo) => {
                            let _ = self.insert_vo_clip_cache((source_id, is_echo), Arc::clone(&clip));
                        }
                        DialogCacheTarget::Clip(src) => {
                            let _ = self.insert_clip_cache(src, Arc::clone(&clip));
                        }
                    }
                }
                if self.dialog_queue.attach_decoded_clip(line_id, clip) {
                    self.sync_active_dialog_to_mixer();
                }
                true
            }
        }
    }

    fn dispatch_ready_pending_playbacks(&mut self) {
        if !self.pending_oneshots.is_empty() {
            let now = Instant::now();
            let mut still_pending = VecDeque::with_capacity(self.pending_oneshots.len());
            while let Some(req) = self.pending_oneshots.pop_front() {
                let age_sec = now.saturating_duration_since(req.enqueued_at).as_secs_f64();
                if age_sec > req.max_staleness_sec {
                    continue;
                }
                let waiting = req.sources.iter().any(|src| {
                    !self.clip_cache.contains_key(src)
                        && (self.in_flight_decodes.contains(&DecodeKey::Clip(*src))
                            || self.deferred_decode_keys.contains(&DecodeKey::Clip(*src)))
                });
                if waiting {
                    still_pending.push_back(req);
                    continue;
                }
                let clips: Vec<Arc<PcmClip>> = req
                    .sources
                    .iter()
                    .filter_map(|src| self.clip_cache.get(src).map(Arc::clone))
                    .collect();
                if !clips.is_empty() {
                    let layer_scale = if clips.len() > 1 {
                        1.0 / (sqrt_f64(clips.len() as f64) as f32)
                    } else {
                        1.0
                    };
                    if let Ok(mut mixer) = self.mixer.lock() {
                        match req.stereo_gains {
                            Some((gl, gr)) => {
                                let layer_gl = gl * layer_scale;
                                let layer_gr = gr * layer_scale;
                                for clip in clips {
                                    let _ = mixer.push_oneshot_spatial_occluded(
                                        clip,
                                        layer_gl,
                                        layer_gr,
                                        req.bus,
                                        req.priority,
                                        req.occlusion,
                                    );
                                }
                            }
                            None => {
                                let layer_gain = req.gain * layer_scale;
                                for clip in clips {
                                    let _ = mixer.push_oneshot_with_priority(
                                        clip,
                                        layer_gain,
                                        req.pan,
                                        req.bus,
                                        req.priority,
                                    );
                                }
                            }
                        }
                    }
                }
            }
            self.pending_oneshots = still_pending;
        }

        if !self.pending_loops.is_empty() {
            let mut ready_loops: Vec<(String, WwiseSourceRef, Arc<PcmClip>, f32, f32, AudioBus, f32)> = Vec::new();
            let mut resolved_tags = Vec::new();
            for (tag, req) in &self.pending_loops {
                if let Some(clip) = self.clip_cache.get(&req.src) {
                    ready_loops.push((
                        tag.clone(),
                        req.src,
                        Arc::clone(clip),
                        req.gain,
                        req.pan,
                        req.bus,
                        req.occlusion,
                    ));
                    resolved_tags.push(tag.clone());
                } else if !self.in_flight_decodes.contains(&DecodeKey::Clip(req.src))
                    && !self.deferred_decode_keys.contains(&DecodeKey::Clip(req.src))
                {
                    resolved_tags.push(tag.clone());
                }
            }
            for (tag, src, raw_clip, gain, pan, bus, occlusion) in ready_loops {
                let loop_clip = self.prepare_loop_clip(src, &raw_clip, bus);
                if let Ok(mut mixer) = self.mixer.lock() {
                    mixer.set_loop_on_bus(&tag, loop_clip, gain, pan, bus);
                    if occlusion > 0.0 {
                        let _ = mixer.set_loop_occlusion(&tag, occlusion);
                    }
                }
            }
            for tag in resolved_tags {
                self.pending_loops.remove(&tag);
            }
        }
    }

    /// Returns the discovered [`WwiseVoCatalog`] for localized voice-over and ECHO streams.
    pub fn vo_catalog(&self) -> &WwiseVoCatalog {
        &self.vo_catalog
    }

    /// Replaces the engine's [`WwiseVoCatalog`] (e.g. discovered for an alternate install root or language) and
    /// clears cached VO clips so subsequent lines resolve against the new catalog.
    pub fn set_vo_catalog(&mut self, catalog: WwiseVoCatalog) {
        self.decode_worker = None;
        // Drain any stale completions emitted by the retiring worker right before exit so they
        // never re-populate the newly cleared `vo_clip_cache` on the next `poll_async_decodes`.
        while self.async_res_rx.try_recv().is_ok() {}
        self.in_flight_decodes.clear();
        self.deferred_decode_jobs.clear();
        self.deferred_decode_keys.clear();
        self.frame_decode_submissions = 0;
        self.pending_dialog_lines.clear();
        self.vo_catalog = Arc::new(catalog);
        self.vo_clip_cache.clear();
        self.vo_clip_cache_order.clear();
        self.vo_clip_cache_bytes = 0;
        if self.async_decode_enabled {
            self.ensure_decode_worker();
        }
    }

    /// Sets the playback gain applied to voice-over / ECHO lines on [`VoiceOverBus`] (`0.0..=4.0`).
    pub fn set_voice_over_gain(&mut self, gain: f32) {
        self.voice_over_gain = sanitize_gain(gain, MAX_VOICE_GAIN);
        if let Ok(mut mixer) = self.mixer.lock() {
            mixer.voice_over_bus_mut().set_bus_gain(self.voice_over_gain);
        }
    }

    /// Sets the independent **Dialogue / Voice** bus volume (`0.0..=1.0`, matching `HostUserOptions::voice_volume`;
    /// **UNVERIFIED** linear volume curve).
    pub fn set_dialogue_volume(&mut self, volume: f32) {
        self.set_voice_over_gain(sanitize_gain(volume, 1.0));
    }

    /// Returns the independent **Dialogue / Voice** bus volume (`0.0..=4.0`, default `1.0`).
    pub fn dialogue_volume(&self) -> f32 {
        self.voice_over_gain
    }

    /// Sets the independent **SFX** bus volume (`0.0..=1.0`, matching `HostUserOptions::sfx_volume`;
    /// **UNVERIFIED** linear volume curve).
    pub fn set_sfx_volume(&mut self, volume: f32) {
        self.sfx_volume = sanitize_gain(volume, 1.0);
        if let Ok(mut mixer) = self.mixer.lock() {
            mixer.set_sfx_gain(self.sfx_volume);
        }
    }

    /// Returns the independent **SFX** bus volume (`0.0..=1.0`, default `1.0`).
    pub fn sfx_volume(&self) -> f32 {
        self.sfx_volume
    }

    /// Sets the normalized **Master** bus volume (`0.0..=1.0`, matching `HostUserOptions::master_volume`;
    /// **UNVERIFIED** linear volume curve).
    pub fn set_master_volume(&mut self, volume: f32) {
        let clamped = sanitize_gain(volume, 1.0);
        self.master_volume = clamped;
        self.set_master_gain(clamped);
    }

    /// Returns the current **Master** bus volume (`0.0..=4.0`, default `1.0`).
    pub fn master_volume(&self) -> f32 {
        self.master_volume
    }

    /// Returns all 4 independent bus volumes (`Master`, `SFX`, `Music`, `Dialogue`).
    pub fn bus_volumes(&self) -> AudioBusVolumes {
        AudioBusVolumes {
            master: self.master_volume,
            sfx: self.sfx_volume,
            music: self.music_state.music_volume(),
            dialogue: self.voice_over_gain,
        }
    }

    /// Atomically applies sanitized `0.0..=1.0` volumes to all 4 independent mixer buses
    /// (`Master`, `SFX`, `Music`, `Dialogue`; **UNVERIFIED** linear volume curve).
    pub fn set_bus_volumes(&mut self, volumes: AudioBusVolumes) {
        let clean = volumes.sanitized();
        self.master_volume = clean.master;
        self.sfx_volume = clean.sfx;
        self.music_state.set_music_volume(clean.music);
        self.voice_over_gain = clean.dialogue;
        if let Ok(mut mixer) = self.mixer.lock() {
            mixer.set_bus_volumes(clean);
        }
        self.sync_dual_slot_music_gains();
    }

    /// Applies [`crate::pause_movie::HostUserOptions`] (`master_volume`, `sfx_volume`, `music_volume`,
    /// `voice_volume`, `0..=100%`) directly to all 4 independent [`AudioMixer`] volume buses (**UNVERIFIED**).
    pub fn apply_user_options(&mut self, options: &crate::pause_movie::HostUserOptions) {
        self.set_bus_volumes(AudioBusVolumes::from_host_options(options));
    }

    /// Updates the mixer's indoor reverb / muffling preset from a cooked `WwiseSoundVolume::reverb_effect`
    /// string (`None` or outdoor-only -> [`AudioReverbPreset::OutdoorDry`] dry bypass; **UNVERIFIED**).
    pub fn set_indoor_reverb_effect(&mut self, effect_name: Option<&str>) {
        let params = IndoorAcousticParams::from_effect_name(effect_name);
        self.set_indoor_acoustic_params(params);
    }

    /// Updates the mixer's indoor reverb preset directly (**UNVERIFIED**).
    pub fn set_reverb_preset(&mut self, preset: AudioReverbPreset) {
        self.set_indoor_acoustic_params(preset.acoustic_params());
    }

    /// Updates the mixer's indoor acoustic parameters from a [`FirstHourAcousticZone`] preset (**UNVERIFIED**).
    pub fn set_first_hour_acoustic_zone(&mut self, zone: FirstHourAcousticZone) {
        self.set_indoor_acoustic_params(zone.acoustic_params());
    }

    /// Smoothly transitions the engine's indoor acoustic parameters toward `target_zone` using
    /// [`apply_acoustic_zone_transition`] (`dt`-clamped, NaN-safe, zero-panic; **UNVERIFIED**).
    pub fn apply_acoustic_zone_transition(
        &mut self,
        target_zone: FirstHourAcousticZone,
        dt_sec: f32,
        tau_sec: f32,
    ) -> IndoorAcousticParams {
        let next = apply_acoustic_zone_transition(
            self.indoor_acoustic_params,
            target_zone,
            dt_sec,
            tau_sec,
        );
        self.set_indoor_acoustic_params(next);
        next
    }

    /// Updates the mixer's indoor acoustic parameters, locking the mixer mutex only when the target
    /// parameters actually change (**UNVERIFIED**).
    pub fn set_indoor_acoustic_params(&mut self, params: IndoorAcousticParams) {
        let clean = params.sanitized();
        if self.indoor_acoustic_params == clean {
            return;
        }
        self.indoor_acoustic_params = clean;
        if let Ok(mut mixer) = self.mixer.lock() {
            mixer.set_indoor_acoustic_params(clean);
        }
    }

    /// Returns the currently targeted [`AudioReverbPreset`].
    pub fn active_reverb_preset(&self) -> AudioReverbPreset {
        self.indoor_acoustic_params.preset
    }

    /// Returns the currently targeted [`IndoorAcousticParams`].
    pub fn indoor_acoustic_params(&self) -> IndoorAcousticParams {
        self.indoor_acoustic_params
    }

    /// Returns the currently active dialogue / ECHO line (if any) so the HUD (`EchoCallerHudState`) can stay
    /// synchronized with exact voice duration.
    pub fn active_dialog(&self) -> Option<&ActiveDialogLine> {
        self.dialog_queue.active_dialog()
    }

    /// Returns the underlying [`DialogQueueState`] for inspection and queue diagnostics.
    pub fn dialog_queue(&self) -> &DialogQueueState {
        &self.dialog_queue
    }

    /// Returns the current smooth music/ambient ducking multiplier (`DIALOG_DUCK_GAIN..=1.0`; **UNVERIFIED** tuning).
    pub fn dialog_duck_factor(&self) -> f32 {
        self.dialog_queue.dialog_duck_factor()
    }

    /// Enqueues a voice-over or ECHO dialogue request, decoding real `.wem` audio (when available) off the audio
    /// callback thread, applying [`apply_echo_radio_filter`] when `request.is_echo` is `true`, and routing active
    /// playback onto [`AudioMixer`]'s [`VoiceOverBus`].
    ///
    /// When async decode is enabled and the clip is not yet cached, the line is still activated or queued
    /// immediately using its sanitized `fallback_duration_sec` (never dropped or zero-durationed) while the
    /// background decode worker resolves and decodes the `.wem` stream; once decoded, [`Self::tick_dialog`] /
    /// [`Self::poll_async_decodes`] refines its duration to the real clip length and starts playback on
    /// [`VoiceOverBus`].
    fn compute_dialog_spatial_gains(
        &self,
        is_echo: bool,
        source_position_uu: Option<[f32; 3]>,
        max_audible_distance_uu: Option<f32>,
    ) -> Option<SpatialMixGains> {
        if is_echo {
            return None;
        }
        let pos = source_position_uu?;
        if !pos.iter().all(|c| c.is_finite()) {
            return Some(SpatialMixGains::SILENT);
        }
        let max_dist = max_audible_distance_uu
            .filter(|d| d.is_finite() && *d > 0.0)
            .unwrap_or(DEFAULT_IN_PERSON_VO_MAX_DISTANCE_UU);
        Some(compute_spatial_3d(
            &self.listener,
            [f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2])],
            DEFAULT_IN_PERSON_VO_INNER_RADIUS_UU,
            max_dist,
            1.0,
        ))
    }

    pub fn enqueue_dialog(&mut self, request: DialogLineRequest) -> DialogEnqueueOutcome {
        if let Some(mix) = self.compute_dialog_spatial_gains(
            request.is_echo,
            request.source_position_uu,
            request.max_audible_distance_uu,
        ) && mix.attenuation <= 0.0
        {
            return DialogEnqueueOutcome::SuppressedOutOfRange;
        }
        if self.async_decode_enabled {
            if let Some(clip) = self.try_cached_dialog_clip(&request) {
                let outcome = self.dialog_queue.enqueue(request, Some(clip));
                if matches!(
                    outcome,
                    DialogEnqueueOutcome::StartedImmediately | DialogEnqueueOutcome::Preempted { .. }
                ) {
                    self.sync_active_dialog_to_mixer();
                }
                return outcome;
            }
            let has_sources = self.store.is_some() || !self.vo_catalog.is_empty();
            let line_id = request.line_id;
            let wem_source_id = request.wem_source_id;
            let ak_event_id = request.ak_event_id;
            let event_name = request.event_name.clone();
            let speaker = request.speaker.clone();
            let is_echo = request.is_echo;
            let pick = self.pick_counter;
            self.pick_counter = self.pick_counter.wrapping_add(1);

            let outcome = self.dialog_queue.enqueue(request, None);
            if !matches!(
                outcome,
                DialogEnqueueOutcome::DroppedQueueFull
                    | DialogEnqueueOutcome::Deduplicated
                    | DialogEnqueueOutcome::SuppressedOutOfRange
            ) && has_sources
            {
                let submitted = self.submit_decode_job_with_priority(
                    DecodeKey::DialogLine(line_id),
                    DecodeJob::DialogLine {
                        line_id,
                        wem_source_id,
                        ak_event_id,
                        event_name,
                        speaker,
                        is_echo,
                        pick_counter: pick,
                    },
                    true,
                );
                if submitted {
                    self.pending_dialog_lines.insert(line_id);
                }
            }
            if matches!(
                outcome,
                DialogEnqueueOutcome::StartedImmediately | DialogEnqueueOutcome::Preempted { .. }
            ) {
                self.sync_active_dialog_to_mixer();
            }
            return outcome;
        }

        let clip = self.resolve_dialog_clip(&request);
        let outcome = self.dialog_queue.enqueue(request, clip);
        if matches!(outcome, DialogEnqueueOutcome::StartedImmediately | DialogEnqueueOutcome::Preempted { .. }) {
            self.sync_active_dialog_to_mixer();
        }
        outcome
    }

    /// Advances dialogue queue playback timers and smooth ducking by `dt_sec`, draining any completed async decodes
    /// first so pending VO/ECHO lines refine to their real duration and begin playing before timers advance,
    /// promoting queued lines onto [`VoiceOverBus`] as each line finishes, and returning the active line (if any).
    pub fn tick_dialog(&mut self, dt_sec: f32) -> Option<&ActiveDialogLine> {
        let _ = self.poll_async_decodes();
        let promoted = self.dialog_queue.advance(dt_sec);
        if let Some(next) = promoted {
            let spatial_mix = self.compute_dialog_spatial_gains(
                next.is_echo,
                next.source_position_uu,
                next.max_audible_distance_uu,
            );
            if let Ok(mut mixer) = self.mixer.lock() {
                if let Some(clip) = next.clip {
                    // `VoiceOverBus::bus_gain` already carries `self.voice_over_gain`; keep per-voice
                    // gain at `1.0` so gain is applied linearly rather than squared.
                    if let Some(mix) = spatial_mix {
                        mixer.set_voice_over_stereo(next.line_id, clip, mix.left_gain, mix.right_gain);
                    } else {
                        mixer.set_voice_over(next.line_id, clip, 1.0);
                    }
                } else {
                    mixer.stop_voice_over();
                    mixer.set_voice_over_external_active(true);
                }
            }
        } else if let Some(active) = self.dialog_queue.active_dialog() {
            if !active.is_echo && active.source_position_uu.is_some() {
                let line_id = active.line_id;
                let spatial_mix = self.compute_dialog_spatial_gains(
                    active.is_echo,
                    active.source_position_uu,
                    active.max_audible_distance_uu,
                );
                if let Some(mix) = spatial_mix
                    && let Ok(mut mixer) = self.mixer.lock()
                {
                    mixer.update_voice_over_stereo_gains(
                        line_id,
                        Some((mix.left_gain, mix.right_gain)),
                    );
                }
            }
        } else if let Ok(mut mixer) = self.mixer.lock() {
            mixer.set_voice_over_external_active(false);
        }
        self.dialog_queue.active_dialog()
    }

    /// Stops any active voice-over / ECHO dialogue and clears all queued dialogue lines.
    pub fn clear_dialog(&mut self) {
        self.dialog_queue.clear();
        self.pending_dialog_lines.clear();
        if let Ok(mut mixer) = self.mixer.lock() {
            mixer.stop_voice_over();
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
        self.store.as_deref()
    }

    /// Returns a handle to the underlying mutex-guarded [`AudioMixer`].
    pub fn mixer(&self) -> &Arc<Mutex<AudioMixer>> {
        &self.mixer
    }

    /// Real-time normalized RMS level (`0.0..=1.0`) of the [`VoiceOverBus`] over the most recently
    /// mixed audio block (`0.0` when idle or silent; lock-free read without contending on `mixer`;
    /// **UNVERIFIED** host metering).
    pub fn voice_over_rms(&self) -> f32 {
        let val = f32::from_bits(
            self.voice_over_rms_bits
                .load(std::sync::atomic::Ordering::Relaxed),
        );
        if val.is_finite() {
            val.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Number of decoded clips currently cached in memory.
    pub fn cached_clip_count(&self) -> usize {
        self.clip_cache.len()
    }

    /// Total decoded PCM sample memory (bytes) currently retained in memory.
    pub fn cached_clip_bytes(&self) -> usize {
        self.clip_cache_bytes
    }

    /// Returns `true` if `event_name` (under `switches`) resolves to at least one source in the open
    /// Wwise store and its primary variation clip is already resident in `clip_cache`.
    pub fn is_event_prewarmed(&self, event_name: &str, switches: &[u32]) -> bool {
        let Some(store) = self.store.as_deref() else {
            return false;
        };
        let layers = store.resolve_event_action_layers_with_switches(event_name, switches);
        !layers.is_empty()
            && layers
                .iter()
                .all(|layer| layer.first().is_none_or(|src| self.clip_cache.contains_key(src)))
            && layers.iter().any(|layer| !layer.is_empty())
    }

    /// Sets the mixer master gain (`0.0..=4.0`).
    pub fn set_master_gain(&mut self, gain: f32) {
        self.master_volume = sanitize_gain(gain, MAX_VOICE_GAIN);
        if let Ok(mut mixer) = self.mixer.lock() {
            mixer.set_master_gain(self.master_volume);
        }
    }

    #[inline]
    fn default_bus_for_event(event_name: &str) -> AudioBus {
        if is_vo_event_name(event_name) {
            AudioBus::Dialogue
        } else {
            AudioBus::Sfx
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
    ///
    /// Voice-over events (`is_vo_event_name`) automatically route to [`AudioBus::Dialogue`]; all other one-shots
    /// route to [`AudioBus::Sfx`].
    ///
    /// When async decode is enabled, cache hits execute on a zero-heap-allocation stack path (`< 50 us`), while
    /// cache misses enqueue deduplicated decode work (capped per frame by [`MAX_DECODE_SUBMISSIONS_PER_FRAME`], with
    /// high priority and extended [`ASYNC_CINEMATIC_PLAYBACK_STALENESS_SEC`] for 2D cinematics) and return immediately
    /// with zero main-thread blocking.
    pub fn play_event_panned_with_switches(
        &mut self,
        event_name: &str,
        switches: &[u32],
        gain: f32,
        pan: f32,
    ) -> bool {
        let bus = Self::default_bus_for_event(event_name);
        self.play_event_panned_on_bus_with_switches(event_name, switches, gain, pan, bus)
    }

    /// Resolves and plays a one-shot Wwise event routed to an explicit [`AudioBus`] with zero-heap-allocation cache
    /// hits and capped non-blocking async decode on cache misses.
    pub fn play_event_panned_on_bus_with_switches(
        &mut self,
        event_name: &str,
        switches: &[u32],
        gain: f32,
        pan: f32,
        bus: AudioBus,
    ) -> bool {
        self.play_event_panned_on_bus_with_priority(
            event_name,
            switches,
            gain,
            pan,
            bus,
            VoicePriority::PlayerCombat,
        )
    }

    /// Resolves and plays a one-shot Wwise event routed to an explicit [`AudioBus`] and [`VoicePriority`]
    /// with zero-heap-allocation cache hits and capped non-blocking async decode on cache misses.
    pub fn play_event_panned_on_bus_with_priority(
        &mut self,
        event_name: &str,
        switches: &[u32],
        gain: f32,
        pan: f32,
        bus: AudioBus,
        priority: VoicePriority,
    ) -> bool {
        if self.async_decode_enabled {
            let (inline_sources, inline_len, overflow) = self.select_next_layer_sources_inline(event_name, switches);
            let selected_slice: &[WwiseSourceRef] = match overflow.as_deref() {
                Some(v) => v,
                None => &inline_sources[..inline_len],
            };
            if selected_slice.is_empty() {
                return false;
            }
            if selected_slice.iter().all(|src| self.clip_cache.contains_key(src)) {
                if selected_slice.len() <= INLINE_LAYER_CAP {
                    let mut stack_clips: [Option<Arc<PcmClip>>; INLINE_LAYER_CAP] = [None, None, None, None];
                    let mut count = 0usize;
                    for src in selected_slice {
                        if let Some(clip) = self.clip_cache.get(src) {
                            stack_clips[count] = Some(Arc::clone(clip));
                            count += 1;
                        }
                    }
                    if count == 0 {
                        return false;
                    }
                    let layer_gain = if count > 1 {
                        gain / (sqrt_f64(count as f64) as f32)
                    } else {
                        gain
                    };
                    return if let Ok(mut mixer) = self.mixer.lock() {
                        let mut any_pushed = false;
                        for slot in stack_clips.iter_mut().take(count) {
                            if let Some(clip) = slot.take()
                                && mixer.push_oneshot_with_priority(clip, layer_gain, pan, bus, priority)
                            {
                                any_pushed = true;
                            }
                        }
                        any_pushed
                    } else {
                        false
                    };
                }
                let clips: Vec<Arc<PcmClip>> = selected_slice
                    .iter()
                    .filter_map(|src| self.clip_cache.get(src).map(Arc::clone))
                    .collect();
                if clips.is_empty() {
                    return false;
                }
                let layer_gain = if clips.len() > 1 {
                    gain / (sqrt_f64(clips.len() as f64) as f32)
                } else {
                    gain
                };
                return if let Ok(mut mixer) = self.mixer.lock() {
                    let mut any_pushed = false;
                    for clip in clips {
                        if mixer.push_oneshot_with_priority(clip, layer_gain, pan, bus, priority) {
                            any_pushed = true;
                        }
                    }
                    any_pushed
                } else {
                    false
                };
            }
            let is_cinematic = is_cinematic_2d_event_name(event_name);
            let mut any_queued = false;
            for &src in selected_slice {
                if !self.clip_cache.contains_key(&src) {
                    if self.submit_decode_job_with_priority(DecodeKey::Clip(src), DecodeJob::Clip(src), is_cinematic) {
                        any_queued = true;
                    }
                } else {
                    any_queued = true;
                }
            }
            if !any_queued {
                return false;
            }
            while self.pending_oneshots.len() >= MAX_PENDING_ONESHOTS {
                self.pending_oneshots.pop_front();
            }
            self.pending_oneshots.push_back(PendingOneshotPlayback {
                sources: selected_slice.to_vec(),
                gain,
                pan,
                stereo_gains: None,
                bus,
                priority,
                occlusion: 0.0,
                max_staleness_sec: if is_cinematic {
                    ASYNC_CINEMATIC_PLAYBACK_STALENESS_SEC
                } else {
                    ASYNC_PLAYBACK_STALENESS_SEC
                },
                enqueued_at: Instant::now(),
            });
            return true;
        }

        let (inline_sources, inline_len, overflow) = self.select_next_layer_sources_inline(event_name, switches);
        let selected_slice: &[WwiseSourceRef] = match overflow.as_deref() {
            Some(v) => v,
            None => &inline_sources[..inline_len],
        };
        if !selected_slice.is_empty()
            && selected_slice.len() <= INLINE_LAYER_CAP
            && selected_slice.iter().all(|src| self.clip_cache.contains_key(src))
        {
            let mut stack_clips: [Option<Arc<PcmClip>>; INLINE_LAYER_CAP] = [None, None, None, None];
            let mut count = 0usize;
            for src in selected_slice {
                if let Some(clip) = self.clip_cache.get(src) {
                    stack_clips[count] = Some(Arc::clone(clip));
                    count += 1;
                }
            }
            if count > 0 {
                let layer_gain = if count > 1 {
                    gain / (sqrt_f64(count as f64) as f32)
                } else {
                    gain
                };
                return if let Ok(mut mixer) = self.mixer.lock() {
                    let mut any_pushed = false;
                    for slot in stack_clips.iter_mut().take(count) {
                        if let Some(clip) = slot.take()
                            && mixer.push_oneshot_with_priority(clip, layer_gain, pan, bus, priority)
                        {
                            any_pushed = true;
                        }
                    }
                    any_pushed
                } else {
                    false
                };
            }
        }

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
            let mut any_pushed = false;
            for clip in clips {
                if mixer.push_oneshot_with_priority(clip, layer_gain, pan, bus, priority) {
                    any_pushed = true;
                }
            }
            any_pushed
        } else {
            false
        }
    }

    /// Plays a pre-built stereo [`PcmClip`] directly (such as a cached procedural synth fallback clip)
    /// on `bus` with `priority` (zero audio-thread allocation).
    pub fn play_pcm_clip_on_bus_with_priority(
        &mut self,
        clip: Arc<PcmClip>,
        gain: f32,
        pan: f32,
        bus: AudioBus,
        priority: VoicePriority,
    ) -> bool {
        let ready = if clip.channels == 2 && clip.sample_rate == self.output_sample_rate {
            clip
        } else {
            Arc::new(clip.to_stereo_at_rate(self.output_sample_rate))
        };
        if let Ok(mut mixer) = self.mixer.lock() {
            mixer.push_oneshot_with_priority(ready, gain, pan, bus, priority)
        } else {
            false
        }
    }

    /// Plays a pre-built stereo [`PcmClip`] directly with explicit stereo channel gains, [`AudioBus`],
    /// [`VoicePriority`], and wall/doorway `occlusion` (`0.0..=1.0`; zero audio-thread allocation).
    pub fn play_pcm_clip_spatial_occluded(
        &mut self,
        clip: Arc<PcmClip>,
        gain_left: f32,
        gain_right: f32,
        bus: AudioBus,
        priority: VoicePriority,
        occlusion: f32,
    ) -> bool {
        let ready = if clip.channels == 2 && clip.sample_rate == self.output_sample_rate {
            clip
        } else {
            Arc::new(clip.to_stereo_at_rate(self.output_sample_rate))
        };
        if let Ok(mut mixer) = self.mixer.lock() {
            mixer.push_oneshot_spatial_occluded(ready, gain_left, gain_right, bus, priority, occlusion)
        } else {
            false
        }
    }

    /// Resolves and plays a one-shot Wwise event with explicit per-channel `(gain_left, gain_right)` multipliers
    /// (such as equal-power 3D spatial gains), preserving full non-blocking async decode compatibility.
    pub fn play_event_stereo_gains_with_switches(
        &mut self,
        event_name: &str,
        switches: &[u32],
        gain_left: f32,
        gain_right: f32,
    ) -> bool {
        let bus = Self::default_bus_for_event(event_name);
        self.play_event_stereo_gains_on_bus_with_switches(event_name, switches, gain_left, gain_right, bus)
    }

    /// Resolves and plays a one-shot Wwise event with explicit stereo channel gains on an explicit [`AudioBus`].
    pub fn play_event_stereo_gains_on_bus_with_switches(
        &mut self,
        event_name: &str,
        switches: &[u32],
        gain_left: f32,
        gain_right: f32,
        bus: AudioBus,
    ) -> bool {
        self.play_event_stereo_gains_occluded(
            event_name,
            switches,
            gain_left,
            gain_right,
            bus,
            VoicePriority::PlayerCombat,
            0.0,
        )
    }

    /// Resolves and plays a one-shot Wwise event with explicit stereo channel gains, [`AudioBus`],
    /// [`VoicePriority`], and wall/doorway `occlusion` (`0.0..=1.0`, **UNVERIFIED** host DSP curve).
    #[allow(clippy::too_many_arguments)]
    pub fn play_event_stereo_gains_occluded(
        &mut self,
        event_name: &str,
        switches: &[u32],
        gain_left: f32,
        gain_right: f32,
        bus: AudioBus,
        priority: VoicePriority,
        occlusion: f32,
    ) -> bool {
        let gl = sanitize_gain(gain_left, MAX_VOICE_GAIN);
        let gr = sanitize_gain(gain_right, MAX_VOICE_GAIN);
        if gl.max(gr) <= SPATIAL_SILENCE_GAIN_EPS {
            return false;
        }
        let clean_occ = sanitize_occlusion(occlusion);
        if self.async_decode_enabled {
            let (inline_sources, inline_len, overflow) = self.select_next_layer_sources_inline(event_name, switches);
            let selected_slice: &[WwiseSourceRef] = match overflow.as_deref() {
                Some(v) => v,
                None => &inline_sources[..inline_len],
            };
            if selected_slice.is_empty() {
                return false;
            }
            if selected_slice.iter().all(|src| self.clip_cache.contains_key(src)) {
                if selected_slice.len() <= INLINE_LAYER_CAP {
                    let mut stack_clips: [Option<Arc<PcmClip>>; INLINE_LAYER_CAP] = [None, None, None, None];
                    let mut count = 0usize;
                    for src in selected_slice {
                        if let Some(clip) = self.clip_cache.get(src) {
                            stack_clips[count] = Some(Arc::clone(clip));
                            count += 1;
                        }
                    }
                    if count == 0 {
                        return false;
                    }
                    let layer_scale = if count > 1 {
                        1.0 / (sqrt_f64(count as f64) as f32)
                    } else {
                        1.0
                    };
                    return if let Ok(mut mixer) = self.mixer.lock() {
                        let mut any_pushed = false;
                        for slot in stack_clips.iter_mut().take(count) {
                            if let Some(clip) = slot.take()
                                && mixer.push_oneshot_spatial_occluded(
                                    clip,
                                    gl * layer_scale,
                                    gr * layer_scale,
                                    bus,
                                    priority,
                                    clean_occ,
                                )
                            {
                                any_pushed = true;
                            }
                        }
                        any_pushed
                    } else {
                        false
                    };
                }
                let clips: Vec<Arc<PcmClip>> = selected_slice
                    .iter()
                    .filter_map(|src| self.clip_cache.get(src).map(Arc::clone))
                    .collect();
                if clips.is_empty() {
                    return false;
                }
                let layer_scale = if clips.len() > 1 {
                    1.0 / (sqrt_f64(clips.len() as f64) as f32)
                } else {
                    1.0
                };
                return if let Ok(mut mixer) = self.mixer.lock() {
                    let mut any_pushed = false;
                    for clip in clips {
                        if mixer.push_oneshot_spatial_occluded(
                            clip,
                            gl * layer_scale,
                            gr * layer_scale,
                            bus,
                            priority,
                            clean_occ,
                        ) {
                            any_pushed = true;
                        }
                    }
                    any_pushed
                } else {
                    false
                };
            }
            let is_cinematic = is_cinematic_2d_event_name(event_name);
            let mut any_queued = false;
            for &src in selected_slice {
                if !self.clip_cache.contains_key(&src) {
                    if self.submit_decode_job_with_priority(DecodeKey::Clip(src), DecodeJob::Clip(src), is_cinematic) {
                        any_queued = true;
                    }
                } else {
                    any_queued = true;
                }
            }
            if !any_queued {
                return false;
            }
            while self.pending_oneshots.len() >= MAX_PENDING_ONESHOTS {
                self.pending_oneshots.pop_front();
            }
            self.pending_oneshots.push_back(PendingOneshotPlayback {
                sources: selected_slice.to_vec(),
                gain: gl.max(gr),
                pan: 0.0,
                stereo_gains: Some((gl, gr)),
                bus,
                priority,
                occlusion: clean_occ,
                max_staleness_sec: if is_cinematic {
                    ASYNC_CINEMATIC_PLAYBACK_STALENESS_SEC
                } else {
                    ASYNC_PLAYBACK_STALENESS_SEC
                },
                enqueued_at: Instant::now(),
            });
            return true;
        }

        let (inline_sources, inline_len, overflow) = self.select_next_layer_sources_inline(event_name, switches);
        let selected_slice: &[WwiseSourceRef] = match overflow.as_deref() {
            Some(v) => v,
            None => &inline_sources[..inline_len],
        };
        if !selected_slice.is_empty()
            && selected_slice.len() <= INLINE_LAYER_CAP
            && selected_slice.iter().all(|src| self.clip_cache.contains_key(src))
        {
            let mut stack_clips: [Option<Arc<PcmClip>>; INLINE_LAYER_CAP] = [None, None, None, None];
            let mut count = 0usize;
            for src in selected_slice {
                if let Some(clip) = self.clip_cache.get(src) {
                    stack_clips[count] = Some(Arc::clone(clip));
                    count += 1;
                }
            }
            if count > 0 {
                let layer_scale = if count > 1 {
                    1.0 / (sqrt_f64(count as f64) as f32)
                } else {
                    1.0
                };
                return if let Ok(mut mixer) = self.mixer.lock() {
                    let mut any_pushed = false;
                    for slot in stack_clips.iter_mut().take(count) {
                        if let Some(clip) = slot.take()
                            && mixer.push_oneshot_spatial_occluded(
                                clip,
                                gl * layer_scale,
                                gr * layer_scale,
                                bus,
                                priority,
                                clean_occ,
                            )
                        {
                            any_pushed = true;
                        }
                    }
                    any_pushed
                } else {
                    false
                };
            }
        }

        let clips = self.resolve_and_decode_next_layers(event_name, switches);
        if clips.is_empty() {
            return false;
        }
        let layer_scale = if clips.len() > 1 {
            1.0 / (sqrt_f64(clips.len() as f64) as f32)
        } else {
            1.0
        };
        if let Ok(mut mixer) = self.mixer.lock() {
            let mut any_pushed = false;
            for clip in clips {
                if mixer.push_oneshot_spatial_occluded(
                    clip,
                    gl * layer_scale,
                    gr * layer_scale,
                    bus,
                    priority,
                    clean_occ,
                ) {
                    any_pushed = true;
                }
            }
            any_pushed
        } else {
            false
        }
    }

    /// Updates the stored 3D spatial audio listener pose (`pos`, `forward`, `right` in Unreal Units, `Z`-up).
    ///
    /// Non-finite inputs are ignored safely so the previous valid listener pose is preserved.
    pub fn set_listener_pose(&mut self, pos: [f32; 3], forward: [f32; 3], right: [f32; 3]) {
        if !pos.iter().all(|c| c.is_finite())
            || !forward.iter().all(|c| c.is_finite())
            || !right.iter().all(|c| c.is_finite())
        {
            return;
        }
        self.listener = SpatialAudioListener {
            eye: [f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2])],
            forward: normalize_axis_or_keep([f64::from(forward[0]), f64::from(forward[1]), f64::from(forward[2])]),
            right: normalize_axis_or_keep([f64::from(right[0]), f64::from(right[1]), f64::from(right[2])]),
        };
    }

    /// Updates the stored 3D spatial audio listener pose from an `f64` [`SpatialAudioListener`].
    ///
    /// Non-finite inputs are ignored safely.
    pub fn set_listener(&mut self, listener: SpatialAudioListener) {
        if !listener.eye.iter().all(|c| c.is_finite())
            || !listener.forward.iter().all(|c| c.is_finite())
            || !listener.right.iter().all(|c| c.is_finite())
        {
            return;
        }
        self.listener = SpatialAudioListener {
            eye: listener.eye,
            forward: normalize_axis_or_keep(listener.forward),
            right: normalize_axis_or_keep(listener.right),
        };
    }

    /// Returns the stored 3D spatial audio listener pose used by [`Self::play_event_3d`] and [`Self::play_cue_3d`].
    pub fn listener_pose(&self) -> SpatialAudioListener {
        self.listener
    }

    /// Plays a 3D spatialized Wwise event at `world_pos` with explicit [`VoicePriority`] and
    /// wall/doorway `occlusion` (`0.0..=1.0`, **UNVERIFIED** host DSP curve).
    #[allow(clippy::too_many_arguments)]
    pub fn play_event_3d_occluded(
        &mut self,
        event_name: &str,
        switches: &[u32],
        world_pos: [f32; 3],
        max_dist_uu: f32,
        gain: f32,
        priority: VoicePriority,
        occlusion: f32,
    ) -> bool {
        if is_cinematic_2d_event_name(event_name) {
            let clean_gain = sanitize_gain(gain, MAX_VOICE_GAIN);
            if clean_gain <= SPATIAL_SILENCE_GAIN_EPS {
                return false;
            }
            let bus = Self::default_bus_for_event(event_name);
            return self.play_event_panned_on_bus_with_priority(
                event_name, switches, clean_gain, 0.0, bus, priority,
            );
        }
        if !max_dist_uu.is_finite() || max_dist_uu <= 0.0 || !world_pos.iter().all(|c| c.is_finite()) {
            return false;
        }
        let inner_radius_uu = DEFAULT_SPATIAL_INNER_RADIUS_UU.min(max_dist_uu * 0.25);
        let mix = compute_spatial_3d(
            &self.listener,
            [f64::from(world_pos[0]), f64::from(world_pos[1]), f64::from(world_pos[2])],
            inner_radius_uu,
            max_dist_uu,
            gain,
        );
        if !mix.is_audible() {
            return false;
        }
        let bus = Self::default_bus_for_event(event_name);
        self.play_event_stereo_gains_occluded(
            event_name,
            switches,
            mix.left_gain,
            mix.right_gain,
            bus,
            priority,
            occlusion,
        )
    }

    /// Plays a 3D spatialized Wwise event at `world_pos` relative to the engine's stored listener pose
    /// ([`Self::set_listener_pose`]) using equal-power stereo panning and smooth inverse-quadratic distance rolloff
    /// ([`compute_spatial_3d`], **UNVERIFIED**), preserving zero-stutter async decode compatibility.
    ///
    /// Events matching [`is_cinematic_2d_event_name`] bypass 3D attenuation and play at full-volume 2D center `gain`.
    pub fn play_event_3d(
        &mut self,
        event_name: &str,
        switches: &[u32],
        world_pos: [f32; 3],
        max_dist_uu: f32,
        gain: f32,
    ) -> bool {
        self.play_event_3d_occluded(
            event_name,
            switches,
            world_pos,
            max_dist_uu,
            gain,
            VoicePriority::PlayerCombat,
            0.0,
        )
    }

    /// Plays a high-level [`cues::PlayAudioCue`] spatialized at `world_pos` relative to the stored listener pose
    /// ([`Self::set_listener_pose`]) using equal-power stereo panning and smooth inverse-quadratic rolloff
    /// (**UNVERIFIED**), preserving zero-stutter async decode compatibility.
    ///
    /// Returns `false` without scanning or decoding if the source is at/beyond `max_dist_uu`, non-finite, or silent.
    pub fn play_cue_3d(
        &mut self,
        cue: cues::PlayAudioCue,
        world_pos: [f32; 3],
        max_dist_uu: f32,
        gain: f32,
    ) -> bool {
        if !max_dist_uu.is_finite() || max_dist_uu <= 0.0 || !world_pos.iter().all(|c| c.is_finite()) {
            return false;
        }
        let inner_radius_uu = DEFAULT_SPATIAL_INNER_RADIUS_UU.min(max_dist_uu * 0.25);
        let mix = compute_spatial_3d(
            &self.listener,
            [f64::from(world_pos[0]), f64::from(world_pos[1]), f64::from(world_pos[2])],
            inner_radius_uu,
            max_dist_uu,
            gain,
        );
        if !mix.is_audible() {
            return false;
        }
        let switches = cues::cue_switches(cue);
        for &candidate in cues::cue_candidates(cue) {
            if self.play_event_stereo_gains_with_switches(candidate, switches, mix.left_gain, mix.right_gain) {
                return true;
            }
        }
        false
    }

    /// Resolves and plays a one-shot 3D spatialized Wwise event at world `source` relative to `listener` using
    /// [`compute_spatial_gain_pan`] (**UNVERIFIED** host stand-in).
    ///
    /// Events matching [`is_cinematic_2d_event_name`] (`Ak_Play_Cin_*` / `Play_Cin_*`) automatically bypass 3D
    /// distance attenuation and play at full-volume center-panned 2D `base_gain`.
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
        if is_cinematic_2d_event_name(event_name) {
            let gain = sanitize_gain(base_gain, MAX_VOICE_GAIN);
            if gain <= SPATIAL_SILENCE_GAIN_EPS {
                return false;
            }
            return self.play_event_panned_with_switches(event_name, switches, gain, 0.0);
        }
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
        let bus = default_bus_for_loop_tag(tag);
        self.play_looping_event_on_bus_with_switches(tag, event_name, switches, gain, bus)
    }

    /// Returns a seamless loop-ready copy of `raw` for `AudioBus::Sfx` ambient loops (cached separately
    /// from `clip_cache` so raw one-shots are never mutated and loops are never double-crossfaded).
    fn prepare_loop_clip(
        &mut self,
        src: WwiseSourceRef,
        raw: &Arc<PcmClip>,
        bus: AudioBus,
    ) -> Arc<PcmClip> {
        if bus != AudioBus::Sfx {
            return Arc::clone(raw);
        }
        if let Some(cached) = self.loop_clip_cache.get(&src) {
            return Arc::clone(cached);
        }
        let seamless = Arc::new(make_seamless_loop_clip(raw));
        self.loop_clip_cache.insert(src, Arc::clone(&seamless));
        seamless
    }

    /// Resolves per-Play-action [`WwiseLayerMeta`] descriptors for `event_name` using `switches`.
    pub fn resolve_event_layer_metas_with_switches(
        &self,
        event_name: &str,
        switches: &[u32],
    ) -> Vec<WwiseLayerMeta> {
        self.store
            .as_ref()
            .map(|s| s.resolve_event_layer_metas_with_switches(event_name, switches))
            .unwrap_or_default()
    }

    /// Resolves per-Play-action `.wem` source lists for `event_name` using `switches` (cached).
    pub fn resolve_event_action_layers_with_switches(
        &mut self,
        event_name: &str,
        switches: &[u32],
    ) -> Arc<[Vec<WwiseSourceRef>]> {
        self.lookup_event_layers_arc(event_name, switches)
    }

    /// Returns the decoded clip duration (seconds) for a specific [`WwiseSourceRef`], decoding
    /// synchronously only when async decode is disabled.
    pub fn source_cached_duration_sec(&mut self, src: WwiseSourceRef) -> Option<f32> {
        if let Some(clip) = self.clip_cache.get(&src) {
            let d = clip.duration_seconds();
            return (d.is_finite() && d > 0.0).then_some(d as f32);
        }
        if !self.async_decode_enabled
            && let Some(clip) = self.load_or_decode_clip(src)
        {
            let d = clip.duration_seconds();
            return (d.is_finite() && d > 0.0).then_some(d as f32);
        }
        None
    }

    /// Plays a specific resolved [`WwiseSourceRef`] as a one-shot on `bus`, supporting both sync and
    /// non-blocking async decode without mutating the seamless loop cache.
    pub fn play_source_oneshot_on_bus(
        &mut self,
        src: WwiseSourceRef,
        gain: f32,
        pan: f32,
        bus: AudioBus,
    ) -> bool {
        let clean_pan = sanitize_pan(pan);
        if self.async_decode_enabled {
            if let Some(clip) = self.clip_cache.get(&src).map(Arc::clone) {
                return if let Ok(mut mixer) = self.mixer.lock() {
                    mixer.push_oneshot_on_bus(clip, gain, clean_pan, bus);
                    true
                } else {
                    false
                };
            }
            if !self.submit_decode_job(DecodeKey::Clip(src), DecodeJob::Clip(src)) {
                return false;
            }
            while self.pending_oneshots.len() >= MAX_PENDING_ONESHOTS {
                self.pending_oneshots.pop_front();
            }
            self.pending_oneshots.push_back(PendingOneshotPlayback {
                sources: vec![src],
                gain,
                pan: clean_pan,
                stereo_gains: None,
                bus,
                priority: VoicePriority::WorldAmbient,
                occlusion: 0.0,
                max_staleness_sec: ASYNC_PLAYBACK_STALENESS_SEC,
                enqueued_at: Instant::now(),
            });
            return true;
        }
        let Some(clip) = self.load_or_decode_clip(src) else {
            return false;
        };
        if let Ok(mut mixer) = self.mixer.lock() {
            mixer.push_oneshot_on_bus(clip, gain, clean_pan, bus);
            true
        } else {
            false
        }
    }

    /// Starts or replaces a named looping voice for a specific [`WwiseSourceRef`] on `bus`, applying
    /// seamless tail-to-head loop crossfading for `AudioBus::Sfx` ambient beds.
    pub fn play_source_loop_on_bus(
        &mut self,
        tag: &str,
        src: WwiseSourceRef,
        gain: f32,
        pan: f32,
        bus: AudioBus,
    ) -> bool {
        let clean_pan = sanitize_pan(pan);
        if self.async_decode_enabled {
            if let Some(raw_clip) = self.clip_cache.get(&src).map(Arc::clone) {
                self.pending_loops.remove(tag);
                let loop_clip = self.prepare_loop_clip(src, &raw_clip, bus);
                return if let Ok(mut mixer) = self.mixer.lock() {
                    mixer.set_loop_on_bus(tag, loop_clip, gain, clean_pan, bus);
                    true
                } else {
                    false
                };
            }
            if !self.submit_decode_job(DecodeKey::Clip(src), DecodeJob::Clip(src)) {
                return false;
            }
            let prev_occ = self
                .pending_loops
                .get(tag)
                .map_or(0.0, |req| req.occlusion);
            self.pending_loops.insert(
                tag.to_string(),
                PendingLoopPlayback { src, gain, pan: clean_pan, bus, occlusion: prev_occ },
            );
            return true;
        }
        let Some(raw_clip) = self.load_or_decode_clip(src) else {
            return false;
        };
        let loop_clip = self.prepare_loop_clip(src, &raw_clip, bus);
        if let Ok(mut mixer) = self.mixer.lock() {
            mixer.set_loop_on_bus(tag, loop_clip, gain, clean_pan, bus);
            true
        } else {
            false
        }
    }

    /// Resolves and starts (or replaces) a named looping voice under `tag` with explicit `gain`,
    /// stereo `pan` (`-1.0..=1.0`), and [`AudioBus`].
    pub fn play_looping_event_panned_on_bus_with_switches(
        &mut self,
        tag: &str,
        event_name: &str,
        switches: &[u32],
        gain: f32,
        pan: f32,
        bus: AudioBus,
    ) -> bool {
        let (inline_sources, inline_len, overflow) = self.select_next_layer_sources_inline(event_name, switches);
        let first = match overflow.as_deref() {
            Some(v) => v.first().copied(),
            None if inline_len > 0 => Some(inline_sources[0]),
            None => None,
        };
        let Some(src) = first else {
            return false;
        };
        self.play_source_loop_on_bus(tag, src, gain, pan, bus)
    }

    /// Resolves and starts (or replaces) ALL simultaneous `HIRC_ACTION_PLAY` (`0x0403`) layers of
    /// `event_name` as named looping voices (`tag` for layer 0, `"{tag}::layer:{i}"` for layer `i >= 1`),
    /// returning the number of started/pending layers (up to 4).
    ///
    /// Preserves simultaneous ambient beds such as `Ak_Play_Map_Glacial_Wind_Blizzard_Start`, which
    /// fires two parallel `RanSeqCntr` howling wind layers in `Audio_Banks.pck`.
    pub fn play_looping_event_all_layers_panned_on_bus_with_switches(
        &mut self,
        tag: &str,
        event_name: &str,
        switches: &[u32],
        gain: f32,
        pan: f32,
        bus: AudioBus,
    ) -> usize {
        const MAX_LOOP_ACTION_LAYERS: usize = 4;
        let (inline_sources, inline_len, overflow) =
            self.select_next_layer_sources_inline(event_name, switches);
        let sources: Vec<WwiseSourceRef> = match overflow {
            Some(v) => v.into_iter().take(MAX_LOOP_ACTION_LAYERS).collect(),
            None => inline_sources[..inline_len.min(MAX_LOOP_ACTION_LAYERS)].to_vec(),
        };
        let take_n = sources.len();
        if take_n == 0 {
            return 0;
        }
        let layer_gain = gain / (sqrt_f64(take_n as f64) as f32);
        let mut started = 0usize;
        for (layer_idx, src) in sources.into_iter().enumerate() {
            let layer_tag = loop_layer_tag(tag, layer_idx);
            if self.play_source_loop_on_bus(&layer_tag, src, layer_gain, pan, bus) {
                started += 1;
            }
        }
        started
    }

    /// Updates gain and pan across all active/pending layers started by
    /// [`Self::play_looping_event_all_layers_panned_on_bus_with_switches`].
    pub fn set_loop_layers_gain_pan(
        &mut self,
        tag: &str,
        layer_count: usize,
        gain: f32,
        pan: f32,
    ) -> bool {
        let count = layer_count.max(1);
        let layer_gain = gain / (sqrt_f64(count as f64) as f32);
        let mut any = false;
        for i in 0..count {
            let layer_tag = loop_layer_tag(tag, i);
            if self.set_loop_gain_pan(&layer_tag, layer_gain, pan) {
                any = true;
            }
        }
        any
    }

    /// Stops all active/pending layers started under `tag`.
    pub fn stop_loop_layers(&mut self, tag: &str, layer_count: usize) -> usize {
        let count = layer_count.max(1);
        let mut stopped = 0usize;
        for i in 0..count {
            let layer_tag = loop_layer_tag(tag, i);
            if self.stop_loop(&layer_tag) {
                stopped += 1;
            }
        }
        stopped
    }

    /// Returns `true` if `event_name` resolves to at least one playable source in the open
    /// [`WwiseAudioStore`] (without submitting decode jobs), allowing callers to distinguish
    /// genuinely missing events from transient async decode queue backpressure.
    pub fn store_has_playable_event(&self, event_name: &str, switches: &[u32]) -> bool {
        self.store.as_ref().is_some_and(|s| {
            !s.resolve_event_action_layers_with_switches(event_name, switches)
                .is_empty()
        })
    }

    /// Returns the decoded clip duration (seconds) of the first cached/resolved source for `event_name`,
    /// or `None` if unavailable without blocking async decode.
    pub fn event_cached_clip_duration_sec(&mut self, event_name: &str, switches: &[u32]) -> Option<f32> {
        let layers = self.lookup_event_layers_arc(event_name, switches);
        let src = layers.iter().find_map(|l| l.first().copied())?;
        if let Some(clip) = self.clip_cache.get(&src) {
            let d = clip.duration_seconds();
            return (d.is_finite() && d > 0.0).then_some(d as f32);
        }
        if !self.async_decode_enabled
            && let Some(clip) = self.load_or_decode_clip(src)
        {
            let d = clip.duration_seconds();
            return (d.is_finite() && d > 0.0).then_some(d as f32);
        }
        None
    }

    /// Resolves and starts (or replaces) a named looping voice under `tag` routed to an explicit [`AudioBus`].
    pub fn play_looping_event_on_bus_with_switches(
        &mut self,
        tag: &str,
        event_name: &str,
        switches: &[u32],
        gain: f32,
        bus: AudioBus,
    ) -> bool {
        self.play_looping_event_panned_on_bus_with_switches(tag, event_name, switches, gain, 0.0, bus)
    }

    /// Updates gain and stereo pan (`-1.0..=1.0`) on an active (or pending async-decoded) named
    /// looping voice; returns `true` if `tag` existed.
    pub fn set_loop_gain_pan(&mut self, tag: &str, gain: f32, pan: f32) -> bool {
        let mut updated = false;
        let clean_gain = sanitize_gain(gain, MAX_VOICE_GAIN);
        let clean_pan = sanitize_pan(pan);
        if let Some(pending) = self.pending_loops.get_mut(tag) {
            pending.gain = clean_gain;
            pending.pan = clean_pan;
            updated = true;
        }
        if let Ok(mut mixer) = self.mixer.lock()
            && mixer.set_loop_gain_pan(tag, clean_gain, clean_pan)
        {
            updated = true;
        }
        updated
    }

    /// Updates gain on an active (or pending async-decoded) named looping voice; returns `true` if `tag` existed.
    pub fn set_loop_gain(&mut self, tag: &str, gain: f32) -> bool {
        let mut updated = false;
        if let Some(pending) = self.pending_loops.get_mut(tag) {
            pending.gain = sanitize_gain(gain, MAX_VOICE_GAIN);
            updated = true;
        }
        if let Ok(mut mixer) = self.mixer.lock()
            && mixer.set_loop_gain(tag, gain)
        {
            updated = true;
        }
        updated
    }

    /// Updates target wall/doorway occlusion (`0.0..=1.0`, smoothly ramped) on an active (or pending
    /// async-decoded) named looping voice.
    pub fn set_loop_occlusion(&mut self, tag: &str, occlusion: f32) -> bool {
        let clean_occ = sanitize_occlusion(occlusion);
        let mut updated = false;
        if let Some(pending) = self.pending_loops.get_mut(tag) {
            pending.occlusion = clean_occ;
            updated = true;
        }
        if let Ok(mut mixer) = self.mixer.lock()
            && mixer.set_loop_occlusion(tag, clean_occ)
        {
            updated = true;
        }
        updated
    }

    /// Stops a named looping ambience voice started via [`Self::play_looping_event`].
    pub fn stop_loop(&mut self, tag: &str) -> bool {
        let removed_pending = self.pending_loops.remove(tag).is_some();
        let stopped_active = if let Ok(mut mixer) = self.mixer.lock() {
            mixer.stop_loop(tag)
        } else {
            false
        };
        removed_pending || stopped_active
    }

    fn is_loop_active_or_pending(&self, tag: &str) -> bool {
        self.pending_loops.contains_key(tag)
            || self.mixer.lock().is_ok_and(|m| m.has_loop(tag))
    }

    fn sync_dual_slot_music_gains(&mut self) {
        let (amb_gain, com_gain) = self.music_state.unscaled_slot_mixer_gains();
        let _ = self.set_loop_gain(MUSIC_AMBIENT_LOOP_TAG, amb_gain);
        let _ = self.set_loop_gain(MUSIC_COMBAT_LOOP_TAG, com_gain);
    }

    /// Assigns (or updates without restarting) the dual-slot **ambient / exploration** music track (`MUSIC_AMBIENT_LOOP_TAG`)
    /// at `base_gain` (**UNVERIFIED** transition curve).
    ///
    /// Headless / archive-less environments record slot metadata cleanly and return `false` without panicking.
    pub fn set_ambient_music_event(&mut self, event_name: &str, base_gain: f32) -> bool {
        let clean_base = sanitize_gain(base_gain, MAX_VOICE_GAIN);
        let same_track = self.music_state.ambient_event.as_deref() == Some(event_name);
        let prev_event = self.music_state.ambient_event.clone();
        let prev_base = self.music_state.ambient_base_gain;
        self.music_state.ambient_event = Some(event_name.to_string());
        self.music_state.ambient_base_gain = clean_base;
        let (amb_gain, _) = self.music_state.unscaled_slot_mixer_gains();
        if same_track && self.is_loop_active_or_pending(MUSIC_AMBIENT_LOOP_TAG) {
            return self.set_loop_gain(MUSIC_AMBIENT_LOOP_TAG, amb_gain);
        }
        if !same_track {
            let _ = self.stop_loop(MUSIC_AMBIENT_LOOP_TAG);
        }
        let started = self.play_looping_event_on_bus_with_switches(
            MUSIC_AMBIENT_LOOP_TAG,
            event_name,
            &[],
            amb_gain,
            AudioBus::Music,
        );
        if !started && self.store.is_some() {
            self.music_state.ambient_event = prev_event;
            self.music_state.ambient_base_gain = prev_base;
        }
        started
    }

    /// Assigns (or updates without restarting) the dual-slot **combat** music track (`MUSIC_COMBAT_LOOP_TAG`)
    /// at `base_gain` (**UNVERIFIED** transition curve).
    ///
    /// Starts silently (`gain = 0.0`) while `combat_blend == 0.0` so crossfading into combat produces zero decode hitch
    /// or restart click. Headless / archive-less environments record slot metadata cleanly and return `false`.
    pub fn set_combat_music_event(&mut self, event_name: &str, base_gain: f32) -> bool {
        let clean_base = sanitize_gain(base_gain, MAX_VOICE_GAIN);
        let same_track = self.music_state.combat_event.as_deref() == Some(event_name);
        let prev_event = self.music_state.combat_event.clone();
        let prev_base = self.music_state.combat_base_gain;
        self.music_state.combat_event = Some(event_name.to_string());
        self.music_state.combat_base_gain = clean_base;
        let (_, com_gain) = self.music_state.unscaled_slot_mixer_gains();
        if same_track && self.is_loop_active_or_pending(MUSIC_COMBAT_LOOP_TAG) {
            return self.set_loop_gain(MUSIC_COMBAT_LOOP_TAG, com_gain);
        }
        if !same_track {
            let _ = self.stop_loop(MUSIC_COMBAT_LOOP_TAG);
        }
        let started = self.play_looping_event_on_bus_with_switches(
            MUSIC_COMBAT_LOOP_TAG,
            event_name,
            &[],
            com_gain,
            AudioBus::Music,
        );
        if !started && self.store.is_some() {
            self.music_state.combat_event = prev_event;
            self.music_state.combat_base_gain = prev_base;
        }
        started
    }

    /// Assigns the dual-slot **ambient / exploration** music track from a [`cues::PlayAudioCue`]'s candidate list.
    pub fn set_ambient_music_cue(&mut self, cue: cues::PlayAudioCue) -> bool {
        let base_gain = cues::cue_default_gain(cue);
        let candidates = cues::cue_candidates(cue);
        for &candidate in candidates {
            if self.set_ambient_music_event(candidate, base_gain) {
                return true;
            }
        }
        false
    }

    /// Assigns the dual-slot **combat** music track from a [`cues::PlayAudioCue`]'s candidate list.
    pub fn set_combat_music_cue(&mut self, cue: cues::PlayAudioCue) -> bool {
        let base_gain = cues::cue_default_gain(cue);
        let candidates = cues::cue_candidates(cue);
        for &candidate in candidates {
            if self.set_combat_music_event(candidate, base_gain) {
                return true;
            }
        }
        false
    }

    /// Stops the dual-slot ambient / exploration music track.
    pub fn stop_ambient_music(&mut self) -> bool {
        self.music_state.ambient_event = None;
        self.stop_loop(MUSIC_AMBIENT_LOOP_TAG)
    }

    /// Stops the dual-slot combat music track.
    pub fn stop_combat_music(&mut self) -> bool {
        self.music_state.combat_event = None;
        self.stop_loop(MUSIC_COMBAT_LOOP_TAG)
    }

    /// Stops both dual-slot music tracks and resets the crossfade blend back to `0.0` (ambient).
    pub fn stop_dual_slot_music(&mut self) {
        let _ = self.stop_ambient_music();
        let _ = self.stop_combat_music();
        self.music_state.combat_blend = 0.0;
        self.music_state.combat_target = 0.0;
    }

    /// Stops all map-scoped music and ambient bed loops cleanly (`MUSIC_AMBIENT_LOOP_TAG`,
    /// `MUSIC_COMBAT_LOOP_TAG`, `ZONE_MUSIC_LOOP_TAG`, and `SANCTUARY_AMBIENCE_LOOP_TAG`) so
    /// transitioning between maps never leaves overlapping beds playing.
    pub fn stop_map_audio(&mut self) {
        self.stop_dual_slot_music();
        let _ = self.stop_loop(cues::ZONE_MUSIC_LOOP_TAG);
        let _ = self.stop_loop(cues::SANCTUARY_AMBIENCE_LOOP_TAG);
    }

    /// Cleanly switches dual-slot exploration + combat music for `map_name` across the first-hour
    /// maps (`Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`), stopping any prior map's
    /// music/ambience beds first and resetting combat blend to `0.0` (**UNVERIFIED** host tuning).
    ///
    /// Returns `(ambient_started, combat_started)`. In headless archive-less mode, records the
    /// primary candidate metadata cleanly and returns `(false, false)`.
    pub fn switch_map_music(
        &mut self,
        map_name: &str,
        ambient_gain: f32,
        combat_gain: f32,
    ) -> (bool, bool) {
        self.stop_map_audio();
        let (amb_cands, com_cands) = map_music_event_candidates(map_name);
        let mut amb_started = false;
        for &ev in amb_cands {
            if self.set_ambient_music_event(ev, ambient_gain) {
                amb_started = true;
                break;
            }
        }
        if !amb_started && let Some(&primary) = amb_cands.first() {
            self.music_state.ambient_event = Some(primary.to_string());
            self.music_state.ambient_base_gain = sanitize_gain(ambient_gain, MAX_VOICE_GAIN);
        }
        let mut com_started = false;
        for &ev in com_cands {
            if self.set_combat_music_event(ev, combat_gain) {
                com_started = true;
                break;
            }
        }
        if !com_started && let Some(&primary) = com_cands.first() {
            self.music_state.combat_event = Some(primary.to_string());
            self.music_state.combat_base_gain = sanitize_gain(combat_gain, MAX_VOICE_GAIN);
        }
        (amb_started, com_started)
    }

    /// Requests a smooth equal-power crossfade toward combat (`true` -> `1.0`) or ambient (`false` -> `0.0`) music
    /// (**UNVERIFIED** transition curve).
    pub fn set_combat_music_active(&mut self, active: bool) {
        self.music_state.set_combat_active(active);
    }

    /// Sets an arbitrary target combat blend weight in `[0.0, 1.0]` (`0.0` = full ambient, `1.0` = full combat;
    /// non-finite values ignored; **UNVERIFIED** transition curve).
    pub fn set_combat_music_target(&mut self, target_0_to_1: f32) {
        self.music_state.set_combat_target(target_0_to_1);
    }

    /// Sets the user music volume multiplier in `[0.0, 1.0]` and immediately updates [`AudioMixer`]'s
    /// [`AudioBus::Music`] bus gain and both dual-slot music tracks.
    pub fn set_music_volume(&mut self, volume: f32) {
        self.music_state.set_music_volume(volume);
        let vol = self.music_state.music_volume();
        if let Ok(mut mixer) = self.mixer.lock() {
            mixer.set_music_gain(vol);
        }
        self.sync_dual_slot_music_gains();
    }

    /// Returns the user music volume multiplier in `[0.0, 1.0]`.
    pub fn music_volume(&self) -> f32 {
        self.music_state.music_volume()
    }

    /// Configures the dual-slot music crossfade duration in seconds (default [`DEFAULT_MUSIC_CROSSFADE_SEC`] = `2.0 s`;
    /// **UNVERIFIED**).
    pub fn set_music_crossfade_duration(&mut self, sec: f32) {
        self.music_state.set_crossfade_sec(sec);
    }

    /// Read-only access to the dual-slot music crossfade state.
    pub fn music_state(&self) -> &DualSlotMusicState {
        &self.music_state
    }

    /// Current equal-power `(ambient_gain, combat_gain)` scaled by [`Self::music_volume`].
    pub fn music_slot_gains(&self) -> (f32, f32) {
        self.music_state.effective_gains()
    }

    /// Advances the dual-slot ambient <-> combat equal-power crossfade by `dt_sec`, applying updated gains to both
    /// active/pending mixer slots and returning the new `(ambient_gain, combat_gain)` scaled by `music_volume`
    /// (**UNVERIFIED** `~2.0 s` transition curve).
    pub fn tick_music_crossfade(&mut self, dt_sec: f32) -> (f32, f32) {
        let gains = self.music_state.tick(dt_sec);
        self.sync_dual_slot_music_gains();
        gains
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
        let layers = self.lookup_event_layers_arc(event_name, switches);
        let max_len = layers.iter().map(Vec::len).max().unwrap_or(0);
        let mut count = 0usize;
        let mut seen: Vec<WwiseSourceRef> = Vec::new();
        for idx in 0..max_len {
            for layer in layers.iter() {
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
        !self.lookup_event_layers_arc(event_name, switches).is_empty()
    }

    /// Zero-allocation-on-hit lookup into `event_layers_cache` (borrows `event_name: &str` and uses stack-allocated
    /// `SwitchKey` for up to 4 Wwise switches so hot gameplay triggers perform zero `String`/`Vec` allocations).
    fn lookup_event_layers_arc(&mut self, event_name: &str, switches: &[u32]) -> Arc<[Vec<WwiseSourceRef>]> {
        if let Some(sw_key) = SwitchKey::from_slice(switches) {
            if let Some(cached) = self
                .event_layers_cache
                .get(event_name)
                .and_then(|by_sw| by_sw.get(&sw_key))
            {
                return Arc::clone(cached);
            }
            let mut layers = self
                .store
                .as_ref()
                .map(|store| store.resolve_event_action_layers_with_switches(event_name, switches))
                .unwrap_or_default();
            // Fall back to localized VO archives (`English(US)/Audio_Banks.pck` + `Audio_Streaming.pck`)
            // for Wwise VO events (`Ak_Play_VO*` / `Play_VO*` / `VOCT` / `VOSQ`) so NPC barks and story
            // dialogue resolve real BL2 voice lines instead of failing in the SFX-only store.
            let is_vo = is_vo_event_name(event_name);
            if layers.is_empty() && is_vo && !self.vo_catalog.is_empty() {
                let vo_sources = self.vo_catalog.resolve_event_sources(event_name);
                if !vo_sources.is_empty() {
                    layers.push(vo_sources);
                }
            }
            let shared: Arc<[Vec<WwiseSourceRef>]> = Arc::from(layers.into_boxed_slice());
            if !shared.is_empty() || is_vo {
                while self.event_layers_entry_count >= MAX_CACHED_EVENTS {
                    let Some((old_name, old_sw)) = self.event_cache_order.pop_front() else {
                        break;
                    };
                    let mut remove_outer = false;
                    if let Some(inner) = self.event_layers_cache.get_mut(&old_name) {
                        if inner.remove(&old_sw).is_some() {
                            self.event_layers_entry_count = self.event_layers_entry_count.saturating_sub(1);
                        }
                        remove_outer = inner.is_empty();
                    }
                    if remove_outer {
                        self.event_layers_cache.remove(&old_name);
                    }
                }
                let owned_name = event_name.to_string();
                self.event_cache_order.push_back((owned_name.clone(), sw_key));
                let inner = self.event_layers_cache.entry(owned_name).or_default();
                if inner.insert(sw_key, Arc::clone(&shared)).is_none() {
                    self.event_layers_entry_count = self.event_layers_entry_count.saturating_add(1);
                }
            }
            return shared;
        }

        // Fallback for rare >4-switch queries (never observed in BL2).
        let mut layers = self
            .store
            .as_ref()
            .map(|store| store.resolve_event_action_layers_with_switches(event_name, switches))
            .unwrap_or_default();
        if layers.is_empty() && is_vo_event_name(event_name) && !self.vo_catalog.is_empty() {
            let vo_sources = self.vo_catalog.resolve_event_sources(event_name);
            if !vo_sources.is_empty() {
                layers.push(vo_sources);
            }
        }
        Arc::from(layers.into_boxed_slice())
    }

    fn select_next_layer_sources_inline(
        &mut self,
        event_name: &str,
        switches: &[u32],
    ) -> ([WwiseSourceRef; INLINE_LAYER_CAP], usize, Option<Vec<WwiseSourceRef>>) {
        const EMPTY_SRC: WwiseSourceRef = WwiseSourceRef { bank_id: 0, source_id: 0, in_bank: false };
        let layers = self.lookup_event_layers_arc(event_name, switches);
        if layers.is_empty() {
            return ([EMPTY_SRC; INLINE_LAYER_CAP], 0, None);
        }
        // Deterministic round-robin across container variations (random container rule is UNVERIFIED).
        let pick = self.pick_counter as usize;
        self.pick_counter = self.pick_counter.wrapping_add(1);

        if layers.len() <= INLINE_LAYER_CAP {
            let mut out = [EMPTY_SRC; INLINE_LAYER_CAP];
            let mut len = 0usize;
            for layer in layers.iter() {
                if layer.is_empty() {
                    continue;
                }
                let start = pick % layer.len();
                for offset in 0..layer.len() {
                    let candidate = layer[(start + offset) % layer.len()];
                    if out[..len].contains(&candidate) || self.failed_decode_clips.contains(&candidate) {
                        continue;
                    }
                    out[len] = candidate;
                    len += 1;
                    break;
                }
            }
            return (out, len, None);
        }

        let mut selected = Vec::with_capacity(layers.len());
        for layer in layers.iter() {
            if layer.is_empty() {
                continue;
            }
            let start = pick % layer.len();
            for offset in 0..layer.len() {
                let candidate = layer[(start + offset) % layer.len()];
                if selected.contains(&candidate) || self.failed_decode_clips.contains(&candidate) {
                    continue;
                }
                selected.push(candidate);
                break;
            }
        }
        ([EMPTY_SRC; INLINE_LAYER_CAP], 0, Some(selected))
    }

    fn resolve_and_decode_next_layers(&mut self, event_name: &str, switches: &[u32]) -> Vec<Arc<PcmClip>> {
        let layers = self.lookup_event_layers_arc(event_name, switches);
        if layers.is_empty() {
            return Vec::new();
        }
        // Deterministic round-robin across container variations (random container rule is UNVERIFIED).
        let pick = self.pick_counter as usize;
        self.pick_counter = self.pick_counter.wrapping_add(1);
        let mut chosen_clips = Vec::with_capacity(layers.len());
        let mut used_sources: Vec<WwiseSourceRef> = Vec::with_capacity(layers.len());
        for layer in layers.iter() {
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

    /// Inserts a background-prewarmed clip only while headroom remains inside [`MAX_CACHED_CLIPS`] and
    /// [`MAX_CACHED_CLIP_BYTES`] so lower-priority tail prewarm items never evict high-priority head items
    /// (such as Glacial Eye-Rip, Knuckle Dragger titlecard, and core combat/loot cues).
    fn insert_prewarm_clip_cache(&mut self, src: WwiseSourceRef, ready: Arc<PcmClip>) -> bool {
        if self.clip_cache.contains_key(&src) {
            return false;
        }
        let clip_bytes = ready.samples.len().saturating_mul(std::mem::size_of::<f32>());
        if self.clip_cache.len() >= MAX_CACHED_CLIPS
            || self.clip_cache_bytes.saturating_add(clip_bytes) > MAX_CACHED_CLIP_BYTES
        {
            return false;
        }
        self.clip_cache.insert(src, ready);
        self.clip_cache_order.push_back(src);
        self.clip_cache_bytes = self.clip_cache_bytes.saturating_add(clip_bytes);
        true
    }

    fn insert_clip_cache(&mut self, src: WwiseSourceRef, ready: Arc<PcmClip>) -> bool {
        if self.clip_cache.contains_key(&src) {
            return false;
        }
        let clip_bytes = ready.samples.len().saturating_mul(std::mem::size_of::<f32>());
        if clip_bytes <= MAX_CACHED_CLIP_BYTES {
            while self.clip_cache.len() >= MAX_CACHED_CLIPS
                || self.clip_cache_bytes.saturating_add(clip_bytes) > MAX_CACHED_CLIP_BYTES
            {
                let Some(evict) = self.clip_cache_order.pop_front() else {
                    break;
                };
                if let Some(removed) = self.clip_cache.remove(&evict) {
                    self.loop_clip_cache.remove(&evict);
                    let removed_bytes = removed.samples.len().saturating_mul(std::mem::size_of::<f32>());
                    self.clip_cache_bytes = self.clip_cache_bytes.saturating_sub(removed_bytes);
                }
            }
            self.clip_cache.insert(src, ready);
            self.clip_cache_order.push_back(src);
            self.clip_cache_bytes = self.clip_cache_bytes.saturating_add(clip_bytes);
            true
        } else {
            false
        }
    }

    fn insert_vo_clip_cache(&mut self, key: (u32, bool), ready: Arc<PcmClip>) -> bool {
        if self.vo_clip_cache.contains_key(&key) {
            return false;
        }
        let clip_bytes = ready.samples.len().saturating_mul(std::mem::size_of::<f32>());
        if clip_bytes <= MAX_CACHED_VO_BYTES {
            while self.vo_clip_cache.len() >= MAX_CACHED_VO_CLIPS
                || self.vo_clip_cache_bytes.saturating_add(clip_bytes) > MAX_CACHED_VO_BYTES
            {
                let Some(evict) = self.vo_clip_cache_order.pop_front() else {
                    break;
                };
                if let Some(removed) = self.vo_clip_cache.remove(&evict) {
                    let removed_bytes = removed.samples.len().saturating_mul(std::mem::size_of::<f32>());
                    self.vo_clip_cache_bytes = self.vo_clip_cache_bytes.saturating_sub(removed_bytes);
                }
            }
            self.vo_clip_cache.insert(key, ready);
            self.vo_clip_cache_order.push_back(key);
            self.vo_clip_cache_bytes = self.vo_clip_cache_bytes.saturating_add(clip_bytes);
            true
        } else {
            false
        }
    }

    fn load_or_decode_clip(&mut self, src: WwiseSourceRef) -> Option<Arc<PcmClip>> {
        if let Some(clip) = self.clip_cache.get(&src) {
            return Some(Arc::clone(clip));
        }
        let ready = decode_clip_from_sources(
            self.store.as_deref(),
            &self.vo_catalog,
            src,
            self.output_sample_rate,
            false,
        )?;
        let _ = self.insert_clip_cache(src, Arc::clone(&ready));
        Some(ready)
    }

    /// Fast, strictly in-memory cache check for a [`DialogLineRequest`] (zero disk I/O and zero heap alloc on hit).
    fn try_cached_dialog_clip(&self, request: &DialogLineRequest) -> Option<Arc<PcmClip>> {
        if let Some(source_id) = request.wem_source_id
            && let Some(clip) = self.vo_clip_cache.get(&(source_id, request.is_echo))
        {
            return Some(Arc::clone(clip));
        }
        if let Some(event_id) = request.ak_event_id
            && (!self.vo_clip_cache.is_empty() || !self.clip_cache.is_empty())
        {
            let check_src = |src: &WwiseSourceRef| -> Option<Arc<PcmClip>> {
                if let Some(clip) = self.vo_clip_cache.get(&(src.source_id, request.is_echo)) {
                    return Some(Arc::clone(clip));
                }
                if !request.is_echo
                    && let Some(clip) = self.clip_cache.get(src)
                {
                    return Some(Arc::clone(clip));
                }
                None
            };
            if let Some(store) = self.store.as_deref() {
                for layer in store.resolve_event_action_layers_by_id(event_id, &[SWITCH_FIRST_PERSON]) {
                    for src in &layer {
                        if let Some(clip) = check_src(src) {
                            return Some(clip);
                        }
                    }
                }
                for src in &store.resolve_event_by_id_with_switches(event_id, &[SWITCH_FIRST_PERSON]) {
                    if let Some(clip) = check_src(src) {
                        return Some(clip);
                    }
                }
            }
            if !self.vo_catalog.is_empty() {
                for src in &self.vo_catalog.resolve_event_by_id(event_id) {
                    if let Some(clip) = check_src(src) {
                        return Some(clip);
                    }
                }
            }
        }
        if let Some(event_name) = request.event_name.as_deref().map(str::trim)
            && !event_name.is_empty()
        {
            if let Some(sw_key) = SwitchKey::from_slice(&[SWITCH_FIRST_PERSON])
                && let Some(cached_layers) = self
                    .event_layers_cache
                    .get(event_name)
                    .and_then(|by_sw| by_sw.get(&sw_key))
            {
                for layer in cached_layers.iter() {
                    for src in layer {
                        if let Some(clip) = self.vo_clip_cache.get(&(src.source_id, request.is_echo)) {
                            return Some(Arc::clone(clip));
                        }
                        if !request.is_echo
                            && let Some(clip) = self.clip_cache.get(src)
                        {
                            return Some(Arc::clone(clip));
                        }
                    }
                }
            } else if let Some(store) = self.store.as_deref() {
                let layers = store.resolve_event_action_layers_with_switches(event_name, &[SWITCH_FIRST_PERSON]);
                for layer in layers {
                    for src in layer {
                        if let Some(clip) = self.vo_clip_cache.get(&(src.source_id, request.is_echo)) {
                            return Some(Arc::clone(clip));
                        }
                        if !request.is_echo
                            && let Some(clip) = self.clip_cache.get(&src)
                        {
                            return Some(Arc::clone(clip));
                        }
                    }
                }
            }
        }
        None
    }

    fn sync_active_dialog_to_mixer(&mut self) {
        let spatial_mix = self.dialog_queue.active_dialog().and_then(|active| {
            self.compute_dialog_spatial_gains(
                active.is_echo,
                active.source_position_uu,
                active.max_audible_distance_uu,
            )
        });
        let Ok(mut mixer) = self.mixer.lock() else {
            return;
        };
        if let Some(active) = self.dialog_queue.active_dialog() {
            if let Some(clip) = self.dialog_queue.active_clip() {
                // `VoiceOverBus::bus_gain` already carries `self.voice_over_gain`; keep per-voice
                // gain at `1.0` so gain is applied linearly rather than squared.
                if let Some(mix) = spatial_mix {
                    mixer.set_voice_over_stereo(
                        active.line_id,
                        Arc::clone(clip),
                        mix.left_gain,
                        mix.right_gain,
                    );
                } else {
                    mixer.set_voice_over(active.line_id, Arc::clone(clip), 1.0);
                }
            } else {
                mixer.stop_voice_over();
                mixer.set_voice_over_external_active(true);
            }
        } else {
            mixer.stop_voice_over();
        }
    }

    fn resolve_dialog_clip(&mut self, request: &DialogLineRequest) -> Option<Arc<PcmClip>> {
        let trimmed_event = request.event_name.as_deref().map(str::trim).filter(|ev| !ev.is_empty());
        let has_explicit_target =
            request.wem_source_id.is_some() || request.ak_event_id.is_some() || request.event_name.is_some();

        if let Some(source_id) = request.wem_source_id
            && let Some(clip) = self.load_or_decode_vo_by_source_id(source_id, request.is_echo)
        {
            return Some(clip);
        }
        if let Some(event_id) = request.ak_event_id {
            let pick = self.pick_counter;
            self.pick_counter = self.pick_counter.wrapping_add(1);
            if let Some((Some(clip), target)) = decode_first_event_id_source(
                self.store.as_deref(),
                &self.vo_catalog,
                event_id,
                request.is_echo,
                pick,
                self.output_sample_rate,
            ) {
                match target {
                    Some(DialogCacheTarget::VoSource(sid, echo)) => {
                        let _ = self.insert_vo_clip_cache((sid, echo), Arc::clone(&clip));
                    }
                    Some(DialogCacheTarget::Clip(src)) => {
                        let _ = self.insert_clip_cache(src, Arc::clone(&clip));
                    }
                    None => {}
                }
                return Some(clip);
            }
        }
        if let Some(event_name) = trimmed_event {
            if let Some(clip) = self.resolve_and_decode_next_layers(event_name, &[SWITCH_FIRST_PERSON]).into_iter().next() {
                if request.is_echo {
                    return Some(Arc::new(apply_echo_radio_filter(&clip)));
                }
                return Some(clip);
            }
            let sources = self.vo_catalog.resolve_event_sources(event_name);
            for src in sources {
                if let Ok(wem) = self.vo_catalog.read_wem_source(&src)
                    && let Ok(decoded) = decode_wem_to_pcm(&wem)
                {
                    let stereo = decoded.to_stereo_at_rate(self.output_sample_rate);
                    let processed = if request.is_echo {
                        apply_echo_radio_filter(&stereo)
                    } else {
                        stereo
                    };
                    return Some(Arc::new(processed));
                }
            }
        }
        if has_explicit_target {
            eprintln!(
                "ow-host audio: explicit dialog VO failed to resolve (speaker={:?}, wem_source_id={:?}, ak_event_id={:?}, event_name={:?}); refusing random-banter fallback",
                request.speaker, request.wem_source_id, request.ak_event_id, trimmed_event
            );
            return None;
        }
        // Generic NPC chatter only (when NO wem_source_id, ak_event_id, or event_name was specified).
        let candidates = speaker_vo_event_candidates(&request.speaker);
        if !candidates.is_empty() {
            let start = (self.pick_counter as usize) % candidates.len();
            for offset in 0..candidates.len() {
                let event_name = candidates[(start + offset) % candidates.len()];
                if let Some(clip) = self
                    .resolve_and_decode_next_layers(event_name, &[SWITCH_FIRST_PERSON])
                    .into_iter()
                    .next()
                {
                    if request.is_echo {
                        return Some(Arc::new(apply_echo_radio_filter(&clip)));
                    }
                    return Some(clip);
                }
            }
        }
        None
    }

    fn load_or_decode_vo_by_source_id(&mut self, source_id: u32, is_echo: bool) -> Option<Arc<PcmClip>> {
        let key = (source_id, is_echo);
        if let Some(clip) = self.vo_clip_cache.get(&key) {
            return Some(Arc::clone(clip));
        }
        let ready = decode_vo_from_sources(
            self.store.as_deref(),
            &self.vo_catalog,
            source_id,
            self.output_sample_rate,
            is_echo,
        )?;
        let _ = self.insert_vo_clip_cache(key, Arc::clone(&ready));
        Some(ready)
    }
}

pub(crate) fn is_vo_event_name(event_name: &str) -> bool {
    let lower = event_name.trim().to_ascii_lowercase();
    lower.contains("_vo_")
        || lower.contains("_voct_")
        || lower.contains("_vosq_")
        || lower.starts_with("vo_")
        || lower.starts_with("play_vo")
        || lower.starts_with("ak_play_vo")
}

/// Speaker-matched Wwise VO event pools observed in installed Borderlands 2 packages
/// (used as a fallback when a story [`DialogLineRequest`] omits an explicit `event_name` or
/// `wem_source_id`; line-to-beat pairing is **UNVERIFIED** host stand-in).
fn speaker_vo_event_candidates(speaker: &str) -> &'static [&'static str] {
    let lower = speaker.trim().to_ascii_lowercase();
    if lower.contains("claptrap") {
        &[
            "Ak_Play_VOCT_Claptrap_Quest_New",
            "Ak_Play_VOCT_Claptrap_Quest_During",
            "Ak_Play_VOCT_Claptrap_Quest_No_New",
            "Ak_Play_VOCT_Claptrap_Quest_UI_Idle",
        ]
    } else if lower.contains("angel") {
        &["Ak_Play_VO_Ep2_Pt1_01_echo_Angel"]
    } else if lower.contains("marcus") {
        &[
            "Ak_Play_VOCT_Marcus_Quest_New",
            "Ak_Play_VOCT_Marcus_Quest_During",
            "Ak_Play_VOCT_Marcus_Vending_Guns_Welcome",
        ]
    } else if lower.contains("scooter") {
        &[
            "Ak_Play_VOCT_Scooter_Quest_New",
            "Ak_Play_VOCT_Scooter_Quest_During",
            "Ak_Play_VOCT_Scooter_Quest_No_New",
        ]
    } else if lower.contains("hammerlock") {
        &[
            "Ak_Play_VOCT_Hammerlock_Quest_New",
            "Ak_Play_VOCT_Hammerlock_Quest_During",
            "Ak_Play_VOCT_SirHammerlock_Quest_New",
        ]
    } else if lower.contains("moxxi") {
        &[
            "Ak_Play_VOCT_Moxxi_Quest_New",
            "Ak_Play_VOCT_Moxxi_Quest_During",
        ]
    } else if lower.contains("roland") {
        &[
            "Ak_Play_VOCT_Roland_Quest_New",
            "Ak_Play_VOCT_Roland_Quest_During",
        ]
    } else if lower.contains("lilith") {
        &[
            "Ak_Play_VOCT_Lilith_Quest_New",
            "Ak_Play_VOCT_Lilith_Quest_During",
        ]
    } else if lower.contains("jack") {
        &[
            "Ak_Play_VOCT_Jack_Respawn_New_You",
            "Ak_Play_VOCT_Jack_Vend_Machine_Idle",
        ]
    } else {
        &[]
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

/// Ground material category used to route map-default and runtime-classified footstep audio cues (**UNVERIFIED**
/// host stand-in; BL2 uses per-triangle `PhysicalMaterial` traces to set Wwise's `Ground_Textures` switch dynamically).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FootstepSurface {
    Concrete,
    Metal,
    Snow,
    Ice,
    Dirt,
    Wood,
    Water,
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

/// Attempts to classify a floor material, physical material, or static mesh name into a [`FootstepSurface`]
/// (**UNVERIFIED** clean-room token heuristic matching UE3 `PhysMat_*`/`PM_*` and asset names).
///
/// Returns `None` when no surface keyword is recognized so callers can fall back to the map's default surface.
pub fn try_classify_footstep_surface(material_or_mesh_name: &str) -> Option<FootstepSurface> {
    let lower = material_or_mesh_name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }

    // 1. Explicit UE3 / BL2 PhysicalMaterial tags (`PM_*` / `PhysMat_*`) take highest priority.
    if lower.contains("pm_wood") || lower.contains("physmat_wood") {
        return Some(FootstepSurface::Wood);
    }
    if lower.contains("pm_water") || lower.contains("physmat_water") {
        return Some(FootstepSurface::Water);
    }
    if lower.contains("pm_ice") || lower.contains("physmat_ice") {
        return Some(FootstepSurface::Ice);
    }
    if lower.contains("pm_snow") || lower.contains("physmat_snow") {
        return Some(FootstepSurface::Snow);
    }
    if lower.contains("pm_metal") || lower.contains("physmat_metal") {
        return Some(FootstepSurface::Metal);
    }
    if lower.contains("pm_concrete")
        || lower.contains("physmat_concrete")
        || lower.contains("pm_rock")
        || lower.contains("physmat_rock")
        || lower.contains("pm_stone")
        || lower.contains("physmat_stone")
    {
        return Some(FootstepSurface::Concrete);
    }
    if lower.contains("pm_dirt")
        || lower.contains("physmat_dirt")
        || lower.contains("pm_mud")
        || lower.contains("physmat_mud")
        || lower.contains("pm_grass")
        || lower.contains("physmat_grass")
        || lower.contains("pm_sand")
        || lower.contains("physmat_sand")
        || lower.contains("pm_gravel")
        || lower.contains("physmat_gravel")
    {
        return Some(FootstepSurface::Dirt);
    }

    // 2. Tokenized material/mesh classification (avoids false hits like "ice" inside "office"/"service").
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let has_token = |word: &str| tokens.contains(&word);
    let has_token_prefix = |prefix: &str| tokens.iter().any(|t| t.starts_with(prefix));

    // Wood walkways, planks, bridges, docks, porches, and timber decks (e.g. Sanctuary & Liar's Berg).
    if lower.contains("wood")
        || lower.contains("plank")
        || lower.contains("timber")
        || lower.contains("lumber")
        || lower.contains("boardwalk")
        || has_token("deck")
        || has_token("decking")
        || has_token("dock")
        || has_token("pier")
        || has_token("porch")
        || has_token("shack")
        || has_token("scaffold")
        || has_token("rafter")
        || has_token("oak")
        || has_token("pine")
        || has_token("cedar")
    {
        return Some(FootstepSurface::Wood);
    }

    // Metal grates, catwalks, steel plates, corrugated walls/ramps, and Hyperion structures.
    if lower.contains("metal")
        || lower.contains("steel")
        || lower.contains("catwalk")
        || lower.contains("grate")
        || lower.contains("grating")
        || lower.contains("girder")
        || lower.contains("corrugated")
        || lower.contains("aluminum")
        || lower.contains("aluminium")
        || lower.contains("copper")
        || lower.contains("brass")
        || lower.contains("hyperion")
        || lower.contains("rebar")
        || lower.contains("chrome")
        || lower.contains("alloy")
        || has_token("iron")
        || has_token("tin")
        || has_token("rust")
        || has_token("rusty")
        || has_token("plate")
        || has_token("plates")
        || has_token("hull")
        || has_token("pipe")
        || has_token("duct")
        || has_token("vent")
        || has_token("scrap")
    {
        return Some(FootstepSurface::Metal);
    }

    // Solid ice sheets, frozen lakes, and glaciers (checked before Water so "Frozen_Lake" / "Ice_Lake" -> Ice,
    // while "Snow" or explicit "Water" still take precedence; token-prefix safe against "office"/"service").
    if !lower.contains("snow")
        && !lower.contains("water")
        && (has_token("ice")
            || has_token("icy")
            || has_token("frozen")
            || has_token("glacier")
            || has_token("frost")
            || has_token_prefix("ice")
            || lower.contains("icicle")
            || lower.contains("iceberg")
            || lower.contains("frozen"))
    {
        return Some(FootstepSurface::Ice);
    }

    // Water puddles, rivers, ocean flats, streams, and liquid pools.
    if lower.contains("water")
        || lower.contains("puddle")
        || lower.contains("river")
        || lower.contains("ocean")
        || lower.contains("sludge")
        || lower.contains("swamp")
        || lower.contains("marsh")
        || has_token("pond")
        || has_token("creek")
        || has_token("stream")
        || has_token("lake")
        || has_token("liquid")
    {
        return Some(FootstepSurface::Water);
    }

    // Snow banks, drifts, and snowy terrain.
    if lower.contains("snow")
        || lower.contains("blizzard")
        || lower.contains("slush")
        || lower.contains("tundra")
    {
        return Some(FootstepSurface::Snow);
    }

    // Concrete, asphalt, stone, pavement, brick, and rock.
    if lower.contains("concrete")
        || lower.contains("asphalt")
        || lower.contains("pavement")
        || lower.contains("sidewalk")
        || lower.contains("cement")
        || lower.contains("cobble")
        || lower.contains("masonry")
        || lower.contains("tarmac")
        || lower.contains("granite")
        || lower.contains("marble")
        || has_token("stone")
        || has_token("brick")
        || has_token("bricks")
        || has_token("tile")
        || has_token("tiles")
        || has_token("rock")
        || has_token("rocks")
        || has_token("cliff")
        || has_token("boulder")
        || has_token("plaza")
        || has_token("curb")
        || has_token("road")
        || has_token("slate")
    {
        return Some(FootstepSurface::Concrete);
    }

    // Dirt, mud, grass, sand, gravel, soil, and general earthen terrain.
    if lower.contains("dirt")
        || lower.contains("gravel")
        || lower.contains("grass")
        || lower.contains("terrain")
        || has_token("mud")
        || has_token("muddy")
        || has_token("soil")
        || has_token("earth")
        || has_token("turf")
        || has_token("sand")
        || has_token("sandy")
        || has_token("dust")
        || has_token("dusty")
        || has_token("clay")
        || has_token("ground")
        || has_token("trail")
        || has_token("ash")
        || has_token("rubble")
    {
        return Some(FootstepSurface::Dirt);
    }

    // Broad snowy map prefix fallback when no specific floor material token matched.
    if lower.contains("glacial") || lower.contains("frostburn") {
        return Some(FootstepSurface::Snow);
    }

    None
}

/// Classifies a floor material or static mesh name into a runtime [`FootstepSurface`] (**UNVERIFIED** heuristic),
/// defaulting to [`FootstepSurface::Concrete`] when no surface keyword is recognized.
pub fn classify_footstep_surface(material_or_mesh_name: &str) -> FootstepSurface {
    try_classify_footstep_surface(material_or_mesh_name).unwrap_or(FootstepSurface::Concrete)
}

/// Maps a [`FootstepSurface`] to its corresponding [`cues::PlayAudioCue`] variant (**UNVERIFIED** host stand-in).
pub const fn footstep_cue_for_surface(surface: FootstepSurface) -> cues::PlayAudioCue {
    match surface {
        FootstepSurface::Concrete => cues::PlayAudioCue::Footstep,
        FootstepSurface::Metal => cues::PlayAudioCue::FootstepMetal,
        FootstepSurface::Snow => cues::PlayAudioCue::FootstepSnow,
        FootstepSurface::Ice => cues::PlayAudioCue::FootstepIce,
        FootstepSurface::Dirt => cues::PlayAudioCue::FootstepDirt,
        FootstepSurface::Wood => cues::PlayAudioCue::FootstepWood,
        FootstepSurface::Water => cues::PlayAudioCue::FootstepWater,
    }
}

/// Default cap on simultaneously active 3D `AkAmbientSound` emitters managed by
/// [`SpatialAmbientLoopManager`] (6–8 nearest emitters around the listener; **UNVERIFIED**).
pub const DEFAULT_MAX_SPATIAL_AMBIENT_EMITTERS: usize = 8;

/// Hard upper bound on simultaneously active 3D `AkAmbientSound` emitters (**UNVERIFIED**).
pub const MAX_SPATIAL_AMBIENT_EMITTERS: usize = 8;

/// Fallback attenuation radius (uu) for `AkAmbientSound` placements that omit a radius property
/// (**UNVERIFIED** host spatialization stand-in).
pub const DEFAULT_SPATIAL_AMBIENT_RADIUS_UU: f32 = 1_800.0;

/// Base gain scale for 3D `AkAmbientSound` emitters (`0.55` keeps localized fire barrels and wind
/// balanced beneath footsteps and VO; **UNVERIFIED**).
pub const DEFAULT_SPATIAL_AMBIENT_GAIN: f32 = 0.55;

/// Smooth fade-in / fade-out rate (gain-envelope units per second) for 3D `AkAmbientSound` emitters
/// entering or leaving attenuation range (**UNVERIFIED**).
const SPATIAL_AMBIENT_FADE_RATE_PER_SEC: f32 = 2.5;

/// Minimum and maximum randomized quiet gap (seconds) appended after a non-looping `RanSeqCntr`
/// ambient one-shot finishes (`Ak_Play_Amb_Wind_Haunting`, `Ak_Play_Amb_Obj_Ice_Crack`,
/// `Ak_Play_Amb_Obj_Ice_Creak`) so environmental accents breathe naturally instead of buzzing as
/// tight loops (**UNVERIFIED** host tuning).
pub const AMBIENT_ONESHOT_GAP_MIN_SEC: f32 = 4.0;
pub const AMBIENT_ONESHOT_GAP_MAX_SEC: f32 = 12.0;

/// Fallback assumed clip duration (seconds) when scheduling a non-looping ambient one-shot before
/// its `.wem` clip has finished decoding (**UNVERIFIED** host tuning).
const AMBIENT_ONESHOT_FALLBACK_CLIP_SEC: f32 = 2.6;

/// Returns `true` when `event_name` is a non-looping ambient environmental one-shot (such as
/// `Ak_Play_Amb_Wind_Haunting`, `Ak_Play_Amb_Obj_Ice_Crack`, or `Ak_Play_Amb_Obj_Ice_Creak`) that
/// should be re-triggered with randomized natural intervals rather than looped continuously
/// (**UNVERIFIED** host classification).
pub fn is_ambient_oneshot_event(event_name: &str) -> bool {
    let lower = event_name.trim().to_ascii_lowercase();
    if lower.is_empty() || lower.contains("loop") {
        return false;
    }
    lower.contains("wind_haunting")
        || lower.contains("ice_crack")
        || lower.contains("ice_creak")
        || lower.contains("icicle")
        || lower.contains("oneoff")
        || lower.contains("one_off")
        || lower.contains("oneshot")
        || lower.contains("one_shot")
}

fn ambient_oneshot_unit_hash(emitter_idx: usize, trigger_count: u64) -> f32 {
    let mut x = (emitter_idx as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(trigger_count.wrapping_mul(0xBF58_476D_1CE4_E5B9))
        ^ 0x94D0_49BB_1331_11EB;
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    ((x >> 40) as f32) / ((1u32 << 24) as f32)
}

fn is_ambience_loop_tag(tag: &str) -> bool {
    tag == cues::SANCTUARY_AMBIENCE_LOOP_TAG
        || tag.starts_with("sound_vol:")
        || tag.starts_with("replicated_amb:")
        || tag.starts_with("ambient_3d:")
}

/// Identifies outdoor wind/weather ambient bed loop tags that should be softly low-pass muffled
/// when the listener steps inside an indoor `WwiseSoundVolume` (**UNVERIFIED** host heuristic).
fn is_outdoor_ambient_loop_tag(tag: &str) -> bool {
    tag == cues::SANCTUARY_AMBIENCE_LOOP_TAG
        || tag.starts_with("replicated_amb:")
        || tag.starts_with("outdoor_amb:")
}

fn loop_layer_tag(base_tag: &str, layer_idx: usize) -> String {
    if layer_idx == 0 {
        base_tag.to_string()
    } else {
        format!("{base_tag}::layer:{layer_idx}")
    }
}

/// Tracked emitter entry inside [`SpatialAmbientLoopManager`].
#[derive(Debug, Clone)]
pub struct SpatialAmbientEmitter {
    pub index: usize,
    pub level: String,
    pub path: String,
    pub play_event: String,
    pub stop_event: Option<String>,
    pub location: [f64; 3],
    pub radius_uu: f32,
}

#[derive(Debug, Clone)]
struct ActiveSpatialAmbientVoice {
    tag: String,
    event_name: String,
    envelope: f32,
    last_gain: f32,
    last_pan: f32,
    started_in_engine: bool,
}

#[derive(Debug, Clone)]
struct ScheduledAmbientOneshot {
    event_name: String,
    time_until_next_sec: f32,
    last_scheduled_interval_sec: f32,
    trigger_count: u64,
    last_gain: f32,
    last_pan: f32,
}

/// Bounded 3D spatial loop & periodic one-shot manager for cooked `AkAudio.AkAmbientSound`
/// placements extracted by `ow_assets::scene::Scene::extract_ambient_sound_placements`
/// (**UNVERIFIED** against live `Borderlands2.exe`).
///
/// Evaluates the listener's 3D distance every tick, activates the nearest 6–8 in-radius emitters
/// (such as Claptrap's Place fire barrels/hearth and localized canyon wind in `Glacial_Audio.upk`),
/// loops continuous beds smoothly, and schedules non-looping `RanSeqCntr` ambient one-shots
/// (`Ak_Play_Amb_Wind_Haunting`, `Ak_Play_Amb_Obj_Ice_Crack`, `Ak_Play_Amb_Obj_Ice_Creak`) with
/// deterministic randomized natural intervals (`clip_len + 4..12 s`) instead of tight buzzing loops.
#[derive(Debug, Clone)]
pub struct SpatialAmbientLoopManager {
    emitters: Vec<SpatialAmbientEmitter>,
    active: BTreeMap<usize, ActiveSpatialAmbientVoice>,
    oneshots: BTreeMap<usize, ScheduledAmbientOneshot>,
    oneshot_triggers_fired: usize,
    failed_events: BTreeSet<String>,
    max_active: usize,
    base_gain: f32,
}

impl Default for SpatialAmbientLoopManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SpatialAmbientLoopManager {
    pub fn new() -> Self {
        Self {
            emitters: Vec::new(),
            active: BTreeMap::new(),
            oneshots: BTreeMap::new(),
            oneshot_triggers_fired: 0,
            failed_events: BTreeSet::new(),
            max_active: DEFAULT_MAX_SPATIAL_AMBIENT_EMITTERS,
            base_gain: DEFAULT_SPATIAL_AMBIENT_GAIN,
        }
    }

    /// Configures the maximum concurrent active 3D ambient emitters (`1..=8`).
    pub fn with_max_active_emitters(mut self, max_active: usize) -> Self {
        self.max_active = max_active.clamp(1, MAX_SPATIAL_AMBIENT_EMITTERS);
        self
    }

    pub fn max_active_emitters(&self) -> usize {
        self.max_active
    }

    /// Replaces the tracked `AkAmbientSound` placement list cleanly (filtering to finite,
    /// `auto_play` placements with a non-empty `play_event`).
    pub fn set_placements(&mut self, placements: Vec<ow_assets::scene::AmbientSoundPlacement>) {
        self.emitters.clear();
        self.oneshots.clear();
        self.failed_events.clear();
        for p in placements {
            if !p.auto_play {
                continue;
            }
            if !p.location.iter().all(|c| c.is_finite()) {
                continue;
            }
            let Some(play_event) = p
                .play_event
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let radius_uu = p
                .radius
                .filter(|r| r.is_finite() && *r > 1.0)
                .unwrap_or(DEFAULT_SPATIAL_AMBIENT_RADIUS_UU)
                .clamp(64.0, 25_000.0);
            let idx = self.emitters.len();
            self.emitters.push(SpatialAmbientEmitter {
                index: idx,
                level: p.level,
                path: p.path,
                play_event: play_event.to_string(),
                stop_event: p.stop_event,
                location: [
                    f64::from(p.location[0]),
                    f64::from(p.location[1]),
                    f64::from(p.location[2]),
                ],
                radius_uu,
            });
        }
    }

    pub fn placement_count(&self) -> usize {
        self.emitters.len()
    }

    pub fn active_emitter_count(&self) -> usize {
        self.active.len() + self.oneshots.len()
    }

    /// Number of currently active continuous looping 3D ambient emitters (excludes one-shot accents).
    pub fn active_loop_emitter_count(&self) -> usize {
        self.active.len()
    }

    /// Number of currently tracked in-radius periodic one-shot ambient emitters.
    pub fn active_oneshot_emitter_count(&self) -> usize {
        self.oneshots.len()
    }

    /// Total number of spatial ambient one-shot triggers fired since creation.
    pub fn oneshot_triggers_fired(&self) -> usize {
        self.oneshot_triggers_fired
    }

    /// Most recently scheduled natural re-trigger interval (seconds) for one-shot emitter `index`, if active.
    pub fn oneshot_last_interval_sec(&self, emitter_index: usize) -> Option<f32> {
        self.oneshots
            .get(&emitter_index)
            .map(|s| s.last_scheduled_interval_sec)
    }

    pub fn active_emitter_events(&self) -> Vec<String> {
        let mut out: Vec<String> = self.active.values().map(|v| v.event_name.clone()).collect();
        out.extend(self.oneshots.values().map(|s| s.event_name.clone()));
        out
    }

    /// Adds one synthetic 3D looping ambient emitter directly (for deterministic unit/integration
    /// testing without installed `.upk` packages).
    pub fn push_emitter(
        &mut self,
        level: impl Into<String>,
        path: impl Into<String>,
        location: [f64; 3],
        radius_uu: f32,
        play_event: impl Into<String>,
    ) {
        let play_event = play_event.into();
        if play_event.trim().is_empty()
            || !location.iter().all(|c| c.is_finite())
            || !radius_uu.is_finite()
            || radius_uu <= 1.0
        {
            return;
        }
        let index = self.emitters.len();
        self.emitters.push(SpatialAmbientEmitter {
            index,
            level: level.into(),
            path: path.into(),
            location,
            radius_uu,
            play_event,
            stop_event: None,
        });
    }

    /// Marks `event_name` as unplayable (used by tests or failed Wwise lookups so `select_nearest_active`
    /// never wastes a top-N slot on an unplayable emitter).
    pub fn mark_event_failed(&mut self, event_name: impl Into<String>) {
        self.failed_events.insert(event_name.into());
    }

    /// Returns `true` if `event_name` was permanently blacklisted after failing Wwise store resolution.
    pub fn is_event_blacklisted(&self, event_name: &str) -> bool {
        self.failed_events.contains(event_name)
    }

    /// Deterministically selects the nearest `max_active` playable in-radius emitters around
    /// `listener_eye` (excluding previously failed events so the top-N budget goes strictly to
    /// playable emitters), returning `(emitter_index, distance_uu, radius_uu)` sorted nearest-first.
    pub fn select_nearest_active(&self, listener_eye: [f64; 3]) -> Vec<(usize, f64, f32)> {
        if !listener_eye.iter().all(|c| c.is_finite()) || self.emitters.is_empty() {
            return Vec::new();
        }
        let mut candidates: Vec<(usize, f64, f32)> = Vec::new();
        for em in &self.emitters {
            if self.failed_events.contains(&em.play_event) {
                continue;
            }
            let dx = em.location[0] - listener_eye[0];
            let dy = em.location[1] - listener_eye[1];
            let dz = em.location[2] - listener_eye[2];
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if !dist_sq.is_finite() {
                continue;
            }
            let r = f64::from(em.radius_uu);
            if dist_sq <= r * r {
                candidates.push((em.index, sqrt_f64(dist_sq), em.radius_uu));
            }
        }
        candidates.sort_by(|a, b| {
            a.1.total_cmp(&b.1)
                .then_with(|| self.emitters[a.0].level.cmp(&self.emitters[b.0].level))
                .then_with(|| self.emitters[a.0].path.cmp(&self.emitters[b.0].path))
        });
        candidates.truncate(self.max_active);
        candidates
    }

    /// Updates spatial attenuation, stereo pan, and smooth fade-in/out for the nearest in-radius
    /// 3D `AkAmbientSound` emitters on `engine`. Returns the number of currently active emitter
    /// voices.
    pub fn update(
        &mut self,
        listener: &SpatialAudioListener,
        engine: &mut AudioEngine,
        dt_sec: f32,
    ) -> usize {
        let dt = if dt_sec.is_finite() && dt_sec > 0.0 {
            dt_sec.min(0.25)
        } else {
            0.0
        };
        let nearest = self.select_nearest_active(listener.eye);
        let desired_indices: BTreeSet<usize> = nearest.iter().map(|&(idx, _, _)| idx).collect();

        // Fade out and stop voices that left radius or fell outside the top-N nearest emitters.
        let mut to_remove = Vec::new();
        for (&idx, voice) in &mut self.active {
            if desired_indices.contains(&idx) {
                continue;
            }
            if dt > 0.0 {
                voice.envelope = (voice.envelope - SPATIAL_AMBIENT_FADE_RATE_PER_SEC * dt).max(0.0);
            } else {
                voice.envelope = 0.0;
            }
            if voice.envelope <= 1e-3 {
                if voice.started_in_engine {
                    let _ = engine.stop_loop(&voice.tag);
                }
                to_remove.push(idx);
            } else if voice.started_in_engine {
                let _ = engine.set_loop_gain_pan(
                    &voice.tag,
                    voice.last_gain * voice.envelope,
                    voice.last_pan,
                );
            }
        }
        for idx in to_remove {
            self.active.remove(&idx);
        }
        self.oneshots.retain(|idx, _| desired_indices.contains(idx));

        // Start or update all desired nearest emitters.
        for (idx, _dist, radius_uu) in nearest {
            let em = &self.emitters[idx];
            let ref_dist = DEFAULT_SPATIAL_REF_DISTANCE_UU.min(radius_uu * 0.25);
            let (spatial_gain, pan) = compute_spatial_gain_pan(
                listener,
                em.location,
                self.base_gain,
                ref_dist,
                radius_uu,
            );
            if spatial_gain <= SPATIAL_SILENCE_GAIN_EPS {
                if let Some(voice) = self.active.remove(&idx)
                    && voice.started_in_engine
                {
                    let _ = engine.stop_loop(&voice.tag);
                }
                self.oneshots.remove(&idx);
                continue;
            }

            if is_ambient_oneshot_event(&em.play_event) {
                let entry = self.oneshots.entry(idx).or_insert_with(|| {
                    // Brief deterministic initial stagger (0.35..=2.2 s) so nearby ice/wind accents
                    // never fire in unison on frame 1 (**UNVERIFIED**).
                    let stagger = 0.35 + ambient_oneshot_unit_hash(idx, 0) * 1.85;
                    ScheduledAmbientOneshot {
                        event_name: em.play_event.clone(),
                        time_until_next_sec: if dt == 0.0 { 0.0 } else { stagger },
                        last_scheduled_interval_sec: stagger,
                        trigger_count: 0,
                        last_gain: spatial_gain,
                        last_pan: pan,
                    }
                });
                entry.last_gain = spatial_gain;
                entry.last_pan = pan;
                if dt > 0.0 {
                    entry.time_until_next_sec -= dt;
                }
                if entry.time_until_next_sec <= 0.0 && !self.failed_events.contains(&em.play_event) {
                    let clip_len = engine
                        .event_cached_clip_duration_sec(&em.play_event, &[SWITCH_FIRST_PERSON])
                        .unwrap_or(AMBIENT_ONESHOT_FALLBACK_CLIP_SEC)
                        .clamp(0.4, 30.0);
                    let fired = engine.play_event_panned_with_switches(
                        &em.play_event,
                        &[SWITCH_FIRST_PERSON],
                        spatial_gain,
                        pan,
                    );
                    if fired {
                        entry.trigger_count = entry.trigger_count.saturating_add(1);
                        self.oneshot_triggers_fired = self.oneshot_triggers_fired.saturating_add(1);
                        let u = ambient_oneshot_unit_hash(idx, entry.trigger_count);
                        let gap = AMBIENT_ONESHOT_GAP_MIN_SEC
                            + u * (AMBIENT_ONESHOT_GAP_MAX_SEC - AMBIENT_ONESHOT_GAP_MIN_SEC);
                        let next_interval = clip_len + gap;
                        entry.time_until_next_sec = next_interval;
                        entry.last_scheduled_interval_sec = next_interval;
                    } else if engine.store().is_some() {
                        if !engine.store_has_playable_event(&em.play_event, &[SWITCH_FIRST_PERSON]) {
                            self.failed_events.insert(em.play_event.clone());
                            self.oneshots.remove(&idx);
                        } else {
                            // Transient async decode backpressure: retry after a brief backoff without blacklisting.
                            entry.time_until_next_sec = 0.25;
                        }
                    } else {
                        // Headless archive-less test mode: still advance deterministic schedule so
                        // callers can verify interval timing without buzzing.
                        entry.trigger_count = entry.trigger_count.saturating_add(1);
                        self.oneshot_triggers_fired = self.oneshot_triggers_fired.saturating_add(1);
                        let u = ambient_oneshot_unit_hash(idx, entry.trigger_count);
                        let gap = AMBIENT_ONESHOT_GAP_MIN_SEC
                            + u * (AMBIENT_ONESHOT_GAP_MAX_SEC - AMBIENT_ONESHOT_GAP_MIN_SEC);
                        let next_interval = AMBIENT_ONESHOT_FALLBACK_CLIP_SEC + gap;
                        entry.time_until_next_sec = next_interval;
                        entry.last_scheduled_interval_sec = next_interval;
                    }
                }
                continue;
            }

            if let Some(voice) = self.active.get_mut(&idx) {
                voice.envelope = if dt > 0.0 {
                    (voice.envelope + SPATIAL_AMBIENT_FADE_RATE_PER_SEC * dt).min(1.0)
                } else {
                    1.0
                };
                voice.last_gain = spatial_gain;
                voice.last_pan = pan;
                if voice.started_in_engine {
                    let _ = engine.set_loop_gain_pan(
                        &voice.tag,
                        spatial_gain * voice.envelope,
                        pan,
                    );
                }
            } else {
                let tag = format!("ambient_3d:{idx}");
                let initial_env = if dt > 0.0 {
                    (SPATIAL_AMBIENT_FADE_RATE_PER_SEC * dt).clamp(0.05, 1.0)
                } else {
                    1.0
                };
                let started = if !self.failed_events.contains(&em.play_event) {
                    let ok = engine.play_looping_event_panned_on_bus_with_switches(
                        &tag,
                        &em.play_event,
                        &[SWITCH_FIRST_PERSON],
                        spatial_gain * initial_env,
                        pan,
                        AudioBus::Sfx,
                    );
                    if !ok && !engine.store_has_playable_event(&em.play_event, &[SWITCH_FIRST_PERSON]) {
                        self.failed_events.insert(em.play_event.clone());
                    }
                    ok
                } else {
                    false
                };
                if started {
                    self.active.insert(
                        idx,
                        ActiveSpatialAmbientVoice {
                            tag,
                            event_name: em.play_event.clone(),
                            envelope: initial_env,
                            last_gain: spatial_gain,
                            last_pan: pan,
                            started_in_engine: true,
                        },
                    );
                }
            }
        }
        self.active.len() + self.oneshots.len()
    }

    /// Stops every active 3D spatial ambient emitter loop and clears scheduled one-shots cleanly.
    pub fn stop_all(&mut self, engine: &mut AudioEngine) {
        for voice in self.active.values() {
            if voice.started_in_engine {
                let _ = engine.stop_loop(&voice.tag);
            }
        }
        self.active.clear();
        self.oneshots.clear();
    }
}

/// Smooth exponential crossfade time constant (seconds) between exterior blizzard soundscape and
/// interior acoustic zones (e.g. Claptrap's Place `WwiseSoundVolume_1`; **UNVERIFIED** host tuning).
pub const SOUND_VOLUME_CROSSFADE_TAU_SEC: f32 = 0.65;

/// Target mix gain for multi-layer `WillowReplicatedAmbientSound` beds (e.g.
/// `Ak_Play_Map_Glacial_Wind_Blizzard_Start`, both `RanSeqCntr` gust layers; **UNVERIFIED**).
pub const DEFAULT_REPLICATED_AMBIENT_GAIN: f32 = 0.42;

/// Target mix gain for exterior `WwiseSoundVolume` loops (`Ak_Play_Amb_Map_Glacial_Wind_Blizzard`,
/// `Ak_Play_Amb_Wind_Soft_01`; **UNVERIFIED**).
pub const DEFAULT_EXTERIOR_SOUND_VOLUME_GAIN: f32 = 0.36;

/// Target mix gain for interior `WwiseSoundVolume` loops (`Ak_Play_Map_Glacial_Interior_Igloo`;
/// **UNVERIFIED**).
pub const DEFAULT_INTERIOR_SOUND_VOLUME_GAIN: f32 = 0.40;

/// Muffled distant exterior wind floor retained while sheltered indoors (`0.14` = gentle muffled
/// storm outside Claptrap's walls; **UNVERIFIED** host tuning).
pub const INTERIOR_EXTERIOR_WIND_FLOOR: f32 = 0.14;

/// Clip duration threshold (seconds) below which a multi-child container layer in
/// [`SoundVolumeManager`] is routed to periodic randomized one-shot gusts rather than a continuous
/// `set_loop_on_bus` voice (**UNVERIFIED** host tuning).
pub const REPLICATED_SHORT_GUST_DURATION_THRESHOLD_SEC: f32 = 3.5;

/// Clip duration split (seconds) between short `< 2.5 s` gusts (`3.0..8.5 s` quiet gap) and
/// medium `>= 2.5 s` gusts (`1.5..4.5 s` quiet gap) (**UNVERIFIED** host tuning).
pub const REPLICATED_SHORT_GUST_SPLIT_SEC: f32 = 2.5;

/// Minimum quiet gap (seconds) after a short (`< 2.5 s`) `RanSeqCntr` gust finishes (**UNVERIFIED**).
pub const REPLICATED_SHORT_GUST_GAP_MIN_SEC: f32 = 3.0;

/// Maximum quiet gap (seconds) after a short (`< 2.5 s`) `RanSeqCntr` gust finishes (**UNVERIFIED**).
pub const REPLICATED_SHORT_GUST_GAP_MAX_SEC: f32 = 8.5;

/// Minimum quiet gap (seconds) after a medium (`>= 2.5 s`) `RanSeqCntr` gust finishes (**UNVERIFIED**).
pub const REPLICATED_MEDIUM_GUST_GAP_MIN_SEC: f32 = 1.5;

/// Maximum quiet gap (seconds) after a medium (`>= 2.5 s`) `RanSeqCntr` gust finishes (**UNVERIFIED**).
pub const REPLICATED_MEDIUM_GUST_GAP_MAX_SEC: f32 = 4.5;

/// Fallback clip duration (seconds) when a gust WEM is still asynchronously decoding (**UNVERIFIED**).
pub const REPLICATED_GUST_FALLBACK_CLIP_SEC: f32 = 2.0;

/// Exterior blend threshold at or below which exterior periodic gust one-shots pause indoors
/// (e.g. inside Claptrap's Place or Sanctuary interiors; **UNVERIFIED** host tuning).
pub const REPLICATED_GUST_INTERIOR_SUPPRESS_THRESHOLD: f32 = 0.05;

/// Returns `true` if a `WwiseSoundVolume` / `WillowReplicatedAmbientSound` Play-action layer should
/// be scheduled as periodic randomized one-shot gusts rather than locked into `set_loop_on_bus`.
///
/// Prevents non-looping `RanSeqCntr` playlists (such as `Ak_Play_Map_Glacial_Wind_Blizzard_Start`'s
/// 7-child `1.05..1.20 s` and 6-child `4.44..9.47 s` gust containers) from repeating tightly at
/// ~0.94 Hz map-wide.
pub fn is_periodic_gust_layer(
    sources: &[WwiseSourceRef],
    meta: Option<&WwiseLayerMeta>,
    cached_duration_sec: Option<f32>,
) -> bool {
    if let Some(m) = meta {
        if m.is_random_playlist || !m.is_looping_hint {
            return true;
        }
        if (sources.len() > 1 || m.layer_sound_count > 1)
            && cached_duration_sec
                .is_some_and(|d| d.is_finite() && d < REPLICATED_SHORT_GUST_DURATION_THRESHOLD_SEC)
        {
            return true;
        }
        return false;
    }
    sources.len() > 1
        && cached_duration_sec
            .is_some_and(|d| d.is_finite() && d < REPLICATED_SHORT_GUST_DURATION_THRESHOLD_SEC)
}

#[inline]
fn next_gust_prng_u64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[inline]
fn next_gust_prng_unit(state: &mut u64) -> f32 {
    let bits = (next_gust_prng_u64(state) >> 40) as u32;
    (bits as f32) / ((1u32 << 24) as f32)
}

#[derive(Debug, Clone)]
struct ScheduledReplicatedGustLayer {
    actor_path: String,
    event_name: String,
    is_interior: bool,
    total_layer_count: usize,
    sources: Vec<WwiseSourceRef>,
    time_until_next_sec: f32,
    last_scheduled_interval_sec: f32,
    last_child_index: Option<usize>,
    last_source_id: Option<u32>,
    distinct_source_ids: BTreeSet<u32>,
    trigger_count: u64,
    prng_state: u64,
    current_gain: f32,
    suppressed_indoors: bool,
}

impl ScheduledReplicatedGustLayer {
    fn new(
        emitter_index: usize,
        layer_index: usize,
        actor_path: String,
        event_name: String,
        is_interior: bool,
        total_layer_count: usize,
        sources: Vec<WwiseSourceRef>,
        dt: f32,
        initial_gain: f32,
    ) -> Self {
        let seed = ((emitter_index as u64).wrapping_add(1))
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ ((layer_index as u64).wrapping_add(1)).wrapping_mul(0xBF58_476D_1CE4_E5B9)
            ^ u64::from(fnv1_32(&event_name));
        let mut prng_state = if seed == 0 { 0xCAFE_BABE_1234_5678 } else { seed };
        let u = next_gust_prng_unit(&mut prng_state);
        // Deterministic initial stagger so multi-layer gusts never slam simultaneously on frame 1
        // (**UNVERIFIED** host tuning).
        let stagger = if dt == 0.0 && layer_index == 0 {
            0.0
        } else if layer_index == 0 {
            0.25 + u * 0.75
        } else {
            0.75 + u * 1.50
        };
        Self {
            actor_path,
            event_name,
            is_interior,
            total_layer_count: total_layer_count.max(1),
            sources,
            time_until_next_sec: stagger,
            last_scheduled_interval_sec: stagger,
            last_child_index: None,
            last_source_id: None,
            distinct_source_ids: BTreeSet::new(),
            trigger_count: 0,
            prng_state,
            current_gain: initial_gain,
            suppressed_indoors: false,
        }
    }

    fn pick_next_child_index(&mut self) -> Option<usize> {
        let len = self.sources.len();
        if len == 0 {
            return None;
        }
        if len == 1 {
            return Some(0);
        }
        let r = next_gust_prng_u64(&mut self.prng_state);
        let mut idx = (r as usize) % len;
        if Some(idx) == self.last_child_index {
            let step = 1 + (((r >> 16) as usize) % (len - 1));
            idx = (idx + step) % len;
        }
        Some(idx)
    }

    fn step(
        &mut self,
        engine: &mut AudioEngine,
        target_gain: f32,
        suppressed_indoors: bool,
        dt: f32,
    ) -> bool {
        self.suppressed_indoors = suppressed_indoors;
        if suppressed_indoors {
            self.current_gain = 0.0;
            return false;
        }
        let clean_gain = sanitize_gain(target_gain, MAX_VOICE_GAIN);
        self.current_gain = clean_gain;
        if dt.is_finite() && dt > 0.0 {
            self.time_until_next_sec -= dt;
        }
        if !self.time_until_next_sec.is_finite() {
            self.time_until_next_sec = 0.0;
        }
        if self.time_until_next_sec > 0.0 {
            return false;
        }
        let Some(child_idx) = self.pick_next_child_index() else {
            return false;
        };
        let src = self.sources[child_idx];
        let layer_gain = clean_gain / (sqrt_f64(self.total_layer_count.max(1) as f64) as f32);
        let fired = engine.play_source_oneshot_on_bus(src, layer_gain, 0.0, AudioBus::Sfx);
        if fired {
            self.last_child_index = Some(child_idx);
            self.last_source_id = Some(src.source_id);
            self.distinct_source_ids.insert(src.source_id);
            self.trigger_count = self.trigger_count.saturating_add(1);
            let clip_len = engine
                .source_cached_duration_sec(src)
                .unwrap_or(REPLICATED_GUST_FALLBACK_CLIP_SEC)
                .clamp(0.4, 30.0);
            let u = next_gust_prng_unit(&mut self.prng_state);
            let gap = if clip_len < REPLICATED_SHORT_GUST_SPLIT_SEC {
                REPLICATED_SHORT_GUST_GAP_MIN_SEC
                    + u * (REPLICATED_SHORT_GUST_GAP_MAX_SEC - REPLICATED_SHORT_GUST_GAP_MIN_SEC)
            } else {
                REPLICATED_MEDIUM_GUST_GAP_MIN_SEC
                    + u * (REPLICATED_MEDIUM_GUST_GAP_MAX_SEC - REPLICATED_MEDIUM_GUST_GAP_MIN_SEC)
            };
            let next_interval = clip_len + gap;
            self.time_until_next_sec = next_interval;
            self.last_scheduled_interval_sec = next_interval;
            true
        } else {
            // Transient async decode backpressure: retry shortly without blacklisting.
            self.time_until_next_sec = 0.25;
            false
        }
    }
}

#[derive(Debug, Clone)]
struct ActiveSoundVolumeVoice {
    loop_tags: Vec<String>,
    actor_path: String,
    event_name: String,
    is_interior: bool,
    layer_count: usize,
    total_layer_count: usize,
    current_gain: f32,
}

#[derive(Debug, Clone)]
struct ActiveReplicatedAmbientVoice {
    loop_tags: Vec<String>,
    actor_path: String,
    event_name: String,
    layer_count: usize,
    total_layer_count: usize,
    current_gain: f32,
}

/// Listener-driven acoustic zone & multi-layer replicated-ambient soundscape manager
/// (**UNVERIFIED** against running `Borderlands2.exe`).
///
/// Drives:
/// - Multi-layer `WillowReplicatedAmbientSound` actors (e.g. `Glacial_Audio.upk`'s
///   `WillowReplicatedAmbientSound_2` -> `Ak_Play_Map_Glacial_Wind_Blizzard_Start`), routing
///   non-looping `RanSeqCntr` gust playlists through periodic randomized one-shot schedulers so
///   short wind gusts never lock into a tight repeating loop, while keeping continuous beds on
///   seamless `set_loop_on_bus` voices.
/// - Active exterior `WwiseSoundVolume` beds (e.g. `WwiseSoundVolume_2`
///   `Ak_Play_Amb_Map_Glacial_Wind_Blizzard` + `WwiseSoundVolume_0` `Ak_Play_Amb_Wind_Soft_01`).
/// - Smooth interior/exterior crossfade when entering a sheltered `WwiseSoundVolume` (such as
///   `WwiseSoundVolume_1` `Ak_Play_Map_Glacial_Interior_Igloo` in Claptrap's Place) or when
///   `weather_exposure` drops indoors, suppressing exterior wind/gusts and fading in interior room tone.
#[derive(Debug, Clone)]
pub struct SoundVolumeManager {
    volumes: Vec<ow_assets::sound_volumes::WwiseSoundVolumeZone>,
    replicated_sounds: Vec<ow_assets::sound_volumes::ReplicatedAmbientSoundPlacement>,
    active_volumes: BTreeMap<usize, ActiveSoundVolumeVoice>,
    volume_envelopes: BTreeMap<usize, f32>,
    active_replicated: BTreeMap<usize, ActiveReplicatedAmbientVoice>,
    scheduled_replicated_gusts: BTreeMap<(usize, usize), ScheduledReplicatedGustLayer>,
    scheduled_volume_gusts: BTreeMap<(usize, usize), ScheduledReplicatedGustLayer>,
    replicated_gust_triggers_fired: usize,
    volume_gust_triggers_fired: usize,
    failed_events: BTreeSet<String>,
    interior_blend: f32,
    active_reverb_effect: Option<String>,
    active_interior_zone: Option<String>,
    replicated_gain: f32,
    exterior_volume_gain: f32,
    interior_volume_gain: f32,
}

impl Default for SoundVolumeManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SoundVolumeManager {
    pub fn new() -> Self {
        Self {
            volumes: Vec::new(),
            replicated_sounds: Vec::new(),
            active_volumes: BTreeMap::new(),
            volume_envelopes: BTreeMap::new(),
            active_replicated: BTreeMap::new(),
            scheduled_replicated_gusts: BTreeMap::new(),
            scheduled_volume_gusts: BTreeMap::new(),
            replicated_gust_triggers_fired: 0,
            volume_gust_triggers_fired: 0,
            failed_events: BTreeSet::new(),
            interior_blend: 0.0,
            active_reverb_effect: None,
            active_interior_zone: None,
            replicated_gain: DEFAULT_REPLICATED_AMBIENT_GAIN,
            exterior_volume_gain: DEFAULT_EXTERIOR_SOUND_VOLUME_GAIN,
            interior_volume_gain: DEFAULT_INTERIOR_SOUND_VOLUME_GAIN,
        }
    }

    /// Loads extracted `WillowReplicatedAmbientSound` placements and `WwiseSoundVolume` zones.
    pub fn set_soundscape(
        &mut self,
        soundscape: ow_assets::sound_volumes::MapSoundscapeExtraction,
    ) {
        self.volumes = soundscape.sound_volumes;
        self.replicated_sounds = soundscape.replicated_ambient_sounds;
        self.active_volumes.clear();
        self.volume_envelopes.clear();
        self.active_replicated.clear();
        self.scheduled_replicated_gusts.clear();
        self.scheduled_volume_gusts.clear();
        self.replicated_gust_triggers_fired = 0;
        self.volume_gust_triggers_fired = 0;
        self.failed_events.clear();
        self.interior_blend = 0.0;
        self.active_reverb_effect = None;
        self.active_interior_zone = None;
    }

    pub fn volume_count(&self) -> usize {
        self.volumes.len()
    }

    pub fn replicated_sound_count(&self) -> usize {
        self.replicated_sounds.len()
    }

    /// Current smooth interior occlusion blend in `[0.0, 1.0]` (`0.0` = full exterior, `1.0` = full interior).
    pub fn interior_blend(&self) -> f32 {
        self.interior_blend
    }

    /// Current smooth exterior storm gain multiplier (`1.0` outdoors -> [`INTERIOR_EXTERIOR_WIND_FLOOR`] indoors).
    pub fn exterior_blend(&self) -> f32 {
        (1.0 - self.interior_blend * (1.0 - INTERIOR_EXTERIOR_WIND_FLOOR)).clamp(0.0, 1.0)
    }

    /// Active acoustic reverb/environmental effect name resolved from the innermost non-suppressed
    /// containing `WwiseSoundVolume` (preferring interior zones over exterior zones).
    pub fn active_reverb_effect(&self) -> Option<&str> {
        self.active_reverb_effect.as_deref()
    }

    /// Actor path of the innermost non-suppressed active interior `WwiseSoundVolume`, if any.
    pub fn active_interior_zone(&self) -> Option<&str> {
        self.active_interior_zone.as_deref()
    }

    /// Returns the number of tracked per-volume fade envelopes (exposed for leak-regression tests).
    pub fn volume_envelope_count(&self) -> usize {
        self.volume_envelopes.len()
    }

    /// Currently active `WwiseSoundVolume` event names (continuous beds and scheduled gust layers).
    pub fn active_volume_events(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .active_volumes
            .values()
            .map(|v| v.event_name.clone())
            .collect();
        for g in self.scheduled_volume_gusts.values() {
            if !out.iter().any(|e| e == &g.event_name) {
                out.push(g.event_name.clone());
            }
        }
        out
    }

    /// Number of currently active continuous looping `WwiseSoundVolume` voices in the mixer.
    pub fn active_volume_loop_count(&self) -> usize {
        self.active_volumes.values().map(|v| v.layer_count).sum()
    }

    /// Number of currently scheduled periodic `RanSeqCntr` gust layers on `WwiseSoundVolume` zones.
    pub fn active_volume_gust_layer_count(&self) -> usize {
        self.scheduled_volume_gusts.len()
    }

    /// Number of currently active interior `WwiseSoundVolume` voices.
    pub fn active_interior_volume_count(&self) -> usize {
        self.active_volumes.values().filter(|v| v.is_interior).count()
    }

    /// Currently active `WillowReplicatedAmbientSound` event names (continuous beds and scheduled gust layers).
    pub fn active_replicated_events(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .active_replicated
            .values()
            .map(|v| v.event_name.clone())
            .collect();
        for g in self.scheduled_replicated_gusts.values() {
            if !out.iter().any(|e| e == &g.event_name) {
                out.push(g.event_name.clone());
            }
        }
        out
    }

    /// Sum of simultaneous Play-action layers currently active across all `WillowReplicatedAmbientSound`
    /// voices (both continuous looping beds and scheduled periodic `RanSeqCntr` gust layers).
    pub fn active_replicated_layer_count(&self) -> usize {
        self.active_replicated
            .values()
            .map(|v| v.layer_count)
            .sum::<usize>()
            + self.scheduled_replicated_gusts.len()
    }

    /// Number of `WillowReplicatedAmbientSound` layers currently attached as continuous
    /// `set_loop_on_bus` mixer loops (excludes periodic `RanSeqCntr` gust one-shot schedulers).
    pub fn active_replicated_loop_count(&self) -> usize {
        self.active_replicated.values().map(|v| v.layer_count).sum()
    }

    /// Number of `WillowReplicatedAmbientSound` layers currently scheduled as periodic randomized
    /// `RanSeqCntr` one-shot gusts.
    pub fn active_replicated_gust_layer_count(&self) -> usize {
        self.scheduled_replicated_gusts.len()
    }

    /// Child `.wem` source counts for each scheduled `RanSeqCntr` gust layer matching
    /// `actor_path_or_event`, ordered by layer index.
    pub fn replicated_gust_layer_child_counts(&self, actor_path_or_event: &str) -> Vec<usize> {
        self.scheduled_replicated_gusts
            .values()
            .filter(|g| {
                g.actor_path.eq_ignore_ascii_case(actor_path_or_event)
                    || g.event_name.eq_ignore_ascii_case(actor_path_or_event)
            })
            .map(|g| g.sources.len())
            .collect()
    }

    /// Total number of periodic `WillowReplicatedAmbientSound` gust one-shots fired since creation.
    pub fn replicated_gust_triggers_fired(&self) -> usize {
        self.replicated_gust_triggers_fired
    }

    /// Total number of periodic `WwiseSoundVolume` gust one-shots fired since creation.
    pub fn volume_gust_triggers_fired(&self) -> usize {
        self.volume_gust_triggers_fired
    }

    /// Number of distinct child `.wem` source IDs played across scheduled replicated gust layers
    /// matching `actor_path_or_event`.
    pub fn replicated_gust_distinct_sources_played(&self, actor_path_or_event: &str) -> usize {
        let mut union = BTreeSet::new();
        for g in self.scheduled_replicated_gusts.values() {
            if g.actor_path.eq_ignore_ascii_case(actor_path_or_event)
                || g.event_name.eq_ignore_ascii_case(actor_path_or_event)
            {
                union.extend(g.distinct_source_ids.iter().copied());
            }
        }
        union.len()
    }

    /// Most recently scheduled interval (seconds) for replicated gust `(rep_index, layer_index)`.
    pub fn replicated_gust_last_interval_sec(
        &self,
        rep_index: usize,
        layer_index: usize,
    ) -> Option<f32> {
        self.scheduled_replicated_gusts
            .get(&(rep_index, layer_index))
            .map(|g| g.last_scheduled_interval_sec)
    }

    /// Current linear mix gain of the active `WwiseSoundVolume` matching `actor_path_or_event`, if active.
    pub fn active_volume_gain(&self, actor_path_or_event: &str) -> Option<f32> {
        self.active_volumes
            .values()
            .find(|v| {
                v.actor_path.eq_ignore_ascii_case(actor_path_or_event)
                    || v.event_name.eq_ignore_ascii_case(actor_path_or_event)
            })
            .map(|v| v.current_gain)
            .or_else(|| {
                self.scheduled_volume_gusts
                    .values()
                    .find(|g| {
                        g.actor_path.eq_ignore_ascii_case(actor_path_or_event)
                            || g.event_name.eq_ignore_ascii_case(actor_path_or_event)
                    })
                    .map(|g| g.current_gain)
            })
    }

    /// Current linear mix gain of the active `WillowReplicatedAmbientSound` matching `actor_path_or_event`, if active.
    pub fn active_replicated_gain(&self, actor_path_or_event: &str) -> Option<f32> {
        self.active_replicated
            .values()
            .find(|v| {
                v.actor_path.eq_ignore_ascii_case(actor_path_or_event)
                    || v.event_name.eq_ignore_ascii_case(actor_path_or_event)
            })
            .map(|v| v.current_gain)
            .or_else(|| {
                self.scheduled_replicated_gusts
                    .values()
                    .find(|g| {
                        g.actor_path.eq_ignore_ascii_case(actor_path_or_event)
                            || g.event_name.eq_ignore_ascii_case(actor_path_or_event)
                    })
                    .map(|g| g.current_gain)
            })
    }

    /// Returns `true` if `event_name` was permanently blacklisted after failing Wwise store resolution.
    pub fn is_event_blacklisted(&self, event_name: &str) -> bool {
        self.failed_events.contains(event_name)
    }

    /// Computes wall/doorway occlusion in `0.0..=1.0` between `listener_pos` and `emitter_pos`
    /// using this manager's loaded `WwiseSoundVolume` zones (**UNVERIFIED** host acoustic heuristic).
    pub fn compute_emitter_occlusion(&self, listener_pos: [f64; 3], emitter_pos: [f64; 3]) -> f32 {
        compute_sound_volume_occlusion_impl(&self.volumes, listener_pos, emitter_pos)
    }

    /// Advances acoustic zone membership, interior/exterior crossfades, and multi-layer ambient voices.
    ///
    /// Returns the total number of active sound-volume + replicated-ambient voices.
    pub fn update(
        &mut self,
        listener: &SpatialAudioListener,
        weather_exposure: f32,
        engine: &mut AudioEngine,
        dt_sec: f32,
    ) -> usize {
        if !listener.eye.iter().all(|c| c.is_finite()) {
            return self.active_volumes.len() + self.active_replicated.len();
        }
        let dt = if dt_sec.is_finite() && dt_sec > 0.0 {
            dt_sec.min(0.25)
        } else {
            0.0
        };
        let exposure = if weather_exposure.is_finite() {
            weather_exposure.clamp(0.0, 1.0)
        } else {
            1.0
        };

        // 1. Evaluate zone membership and interior suppression.
        let mut inside_indices: Vec<usize> = Vec::new();
        let mut active_interior_indices: Vec<usize> = Vec::new();
        for (idx, zone) in self.volumes.iter().enumerate() {
            if zone.contains_point(listener.eye) {
                inside_indices.push(idx);
                if zone.is_interior_zone() {
                    active_interior_indices.push(idx);
                }
            }
        }

        let interior_target = if !active_interior_indices.is_empty() {
            1.0_f32
        } else {
            (1.0 - exposure).clamp(0.0, 1.0)
        };
        if dt > 0.0 {
            let alpha = (dt / (SOUND_VOLUME_CROSSFADE_TAU_SEC + dt)).clamp(0.0, 1.0);
            let next = self.interior_blend + (interior_target - self.interior_blend) * alpha;
            self.interior_blend = if (next - interior_target).abs() <= 1e-3 {
                interior_target
            } else {
                next.clamp(0.0, 1.0)
            };
        } else {
            self.interior_blend = interior_target;
        }
        let exterior_scale = self.exterior_blend();

        // Determine non-suppressed active interior volumes (handles nested interiors such as
        // Sanctuary_Audio.upk's WwiseSoundVolume_7 suppressing WwiseSoundVolume_5) and resolve
        // the innermost active reverb effect + interior zone deterministically.
        let non_suppressed_interiors: Vec<usize> = active_interior_indices
            .iter()
            .copied()
            .filter(|&idx| {
                !active_interior_indices.iter().any(|&other_idx| {
                    other_idx != idx
                        && self.volumes[other_idx]
                            .occlusion_for_volume(&self.volumes[idx].actor_path)
                            .is_some_and(|occ| occ >= 0.99)
                })
            })
            .collect();
        let rank_zone = |a: &usize, b: &usize| {
            self.volumes[*a]
                .radius_uu
                .total_cmp(&self.volumes[*b].radius_uu)
                .then_with(|| self.volumes[*a].actor_path.cmp(&self.volumes[*b].actor_path))
        };
        let mut best_interior: Option<usize> = None;
        for &idx in &non_suppressed_interiors {
            if best_interior.is_none_or(|cur| rank_zone(&idx, &cur).is_lt()) {
                best_interior = Some(idx);
            }
        }
        self.active_interior_zone = best_interior.map(|i| self.volumes[i].actor_path.clone());

        let mut best_reverb_idx: Option<usize> = None;
        for &idx in &non_suppressed_interiors {
            if self.volumes[idx].reverb_effect.is_some()
                && best_reverb_idx.is_none_or(|cur| rank_zone(&idx, &cur).is_lt())
            {
                best_reverb_idx = Some(idx);
            }
        }
        if best_reverb_idx.is_none() {
            for &idx in &inside_indices {
                if !self.volumes[idx].is_interior_zone()
                    && self.volumes[idx].reverb_effect.is_some()
                    && best_reverb_idx.is_none_or(|cur| rank_zone(&idx, &cur).is_lt())
                {
                    best_reverb_idx = Some(idx);
                }
            }
        }
        self.active_reverb_effect =
            best_reverb_idx.and_then(|i| self.volumes[i].reverb_effect.clone());
        engine.set_indoor_reverb_effect(self.active_reverb_effect.as_deref());

        // 2. Update multi-layer `WillowReplicatedAmbientSound` beds and periodic `RanSeqCntr` gust layers.
        const MAX_SOUNDSCAPE_ACTION_LAYERS: usize = 4;
        let open_exterior_factor = (1.0 - self.interior_blend).clamp(0.0, 1.0);
        let gusts_suppressed_indoors = exterior_scale <= REPLICATED_GUST_INTERIOR_SUPPRESS_THRESHOLD
            || open_exterior_factor <= REPLICATED_GUST_INTERIOR_SUPPRESS_THRESHOLD;

        let mut desired_replicated: BTreeMap<usize, f32> = BTreeMap::new();
        for (idx, rep) in self.replicated_sounds.iter().enumerate() {
            if !rep.enabled {
                continue;
            }
            let Some(event) = rep
                .play_event
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            if self.failed_events.contains(event) {
                continue;
            }
            let max_r = rep
                .max_attenuation_radius
                .filter(|r| r.is_finite() && *r > 1.0)
                .unwrap_or(25_000.0);
            let dx = f64::from(rep.location[0]) - listener.eye[0];
            let dy = f64::from(rep.location[1]) - listener.eye[1];
            let dz = f64::from(rep.location[2]) - listener.eye[2];
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if !dist_sq.is_finite() {
                continue;
            }
            let dist = sqrt_f64(dist_sq) as f32;
            if dist > max_r {
                continue;
            }
            // Wide-area blizzard emitters (e.g. r = 125,000 uu) stay near full gain across the map,
            // tapering gently only near the outer 20% of attenuation radius.
            let dist_frac = (dist / max_r).clamp(0.0, 1.0);
            let atten = if dist_frac <= 0.80 {
                1.0
            } else {
                (1.0 - (dist_frac - 0.80) / 0.20).clamp(0.0, 1.0)
            };
            let target_gain = (self.replicated_gain * atten * exterior_scale).clamp(0.0, MAX_VOICE_GAIN);
            if target_gain > SPATIAL_SILENCE_GAIN_EPS {
                desired_replicated.insert(idx, target_gain);
            }
        }

        let mut stop_rep = Vec::new();
        for (&idx, voice) in &self.active_replicated {
            if !desired_replicated.contains_key(&idx) {
                for tag in &voice.loop_tags {
                    let _ = engine.stop_loop(tag);
                }
                stop_rep.push(idx);
            }
        }
        for idx in stop_rep {
            self.active_replicated.remove(&idx);
        }
        self.scheduled_replicated_gusts
            .retain(|&(idx, _), _| desired_replicated.contains_key(&idx));

        for (idx, target_gain) in desired_replicated {
            let rep = &self.replicated_sounds[idx];
            let event = rep.play_event.as_deref().unwrap_or_default();
            let has_loop = self.active_replicated.contains_key(&idx);
            let has_gust = self
                .scheduled_replicated_gusts
                .keys()
                .any(|&(r_idx, _)| r_idx == idx);

            if !has_loop && !has_gust {
                if engine.store().is_some() {
                    let layers = engine
                        .resolve_event_action_layers_with_switches(event, &[SWITCH_FIRST_PERSON]);
                    if layers.is_empty() {
                        if !engine.store_has_playable_event(event, &[SWITCH_FIRST_PERSON]) {
                            self.failed_events.insert(event.to_string());
                        }
                        continue;
                    }
                    let metas = engine
                        .resolve_event_layer_metas_with_switches(event, &[SWITCH_FIRST_PERSON]);
                    let take_n = layers.len().min(MAX_SOUNDSCAPE_ACTION_LAYERS);
                    let mut loop_candidates: Vec<(usize, WwiseSourceRef)> = Vec::new();
                    let mut gust_candidates: Vec<(usize, Vec<WwiseSourceRef>)> = Vec::new();
                    for (layer_idx, layer_sources) in layers.iter().take(take_n).enumerate() {
                        if layer_sources.is_empty() {
                            continue;
                        }
                        let meta = metas.get(layer_idx);
                        let is_multi_child = layer_sources.len() > 1
                            || meta.is_some_and(|m| m.layer_sound_count > 1);
                        let cached_dur = if is_multi_child {
                            engine.source_cached_duration_sec(layer_sources[0])
                        } else {
                            None
                        };
                        if is_periodic_gust_layer(layer_sources, meta, cached_dur) {
                            gust_candidates.push((layer_idx, layer_sources.clone()));
                        } else {
                            loop_candidates.push((layer_idx, layer_sources[0]));
                        }
                    }
                    let total_layers = (loop_candidates.len() + gust_candidates.len()).max(1);
                    let layer_gain = target_gain / (sqrt_f64(total_layers as f64) as f32);

                    let mut started_tags = Vec::new();
                    let base_tag = format!("replicated_amb:{idx}");
                    for (layer_idx, src) in loop_candidates {
                        let layer_tag = loop_layer_tag(&base_tag, layer_idx);
                        if engine.play_source_loop_on_bus(
                            &layer_tag,
                            src,
                            layer_gain,
                            0.0,
                            AudioBus::Sfx,
                        ) {
                            started_tags.push(layer_tag);
                        }
                    }
                    if !started_tags.is_empty() {
                        let layer_count = started_tags.len();
                        self.active_replicated.insert(
                            idx,
                            ActiveReplicatedAmbientVoice {
                                loop_tags: started_tags,
                                actor_path: rep.actor_path.clone(),
                                event_name: event.to_string(),
                                layer_count,
                                total_layer_count: total_layers,
                                current_gain: target_gain,
                            },
                        );
                    }
                    for (layer_idx, sources) in gust_candidates {
                        let sched = ScheduledReplicatedGustLayer::new(
                            idx,
                            layer_idx,
                            rep.actor_path.clone(),
                            event.to_string(),
                            false,
                            total_layers,
                            sources,
                            dt,
                            if gusts_suppressed_indoors { 0.0 } else { target_gain },
                        );
                        self.scheduled_replicated_gusts.insert((idx, layer_idx), sched);
                    }
                } else {
                    // Headless archive-less test mode: track logical crossfade gain cleanly.
                    self.active_replicated.insert(
                        idx,
                        ActiveReplicatedAmbientVoice {
                            loop_tags: vec![format!("replicated_amb:{idx}")],
                            actor_path: rep.actor_path.clone(),
                            event_name: event.to_string(),
                            layer_count: 1,
                            total_layer_count: 1,
                            current_gain: target_gain,
                        },
                    );
                }
            } else if let Some(voice) = self.active_replicated.get_mut(&idx) {
                voice.current_gain = target_gain;
                let layer_gain = target_gain / (sqrt_f64(voice.total_layer_count.max(1) as f64) as f32);
                for tag in &voice.loop_tags {
                    let _ = engine.set_loop_gain_pan(tag, layer_gain, 0.0);
                }
            }

            let gust_keys: Vec<(usize, usize)> = self
                .scheduled_replicated_gusts
                .keys()
                .copied()
                .filter(|&(r_idx, _)| r_idx == idx)
                .collect();
            for key in gust_keys {
                if let Some(gust) = self.scheduled_replicated_gusts.get_mut(&key)
                    && gust.step(engine, target_gain, gusts_suppressed_indoors, dt)
                {
                    self.replicated_gust_triggers_fired =
                        self.replicated_gust_triggers_fired.saturating_add(1);
                }
            }
        }

        // 3. Update exterior and interior `WwiseSoundVolume` loops with smooth per-volume crossfade.
        //    Each interior volume tracks its own entry/exit envelope (`0.0..=1.0`) so leaving an
        //    interior volume cleanly fades out and stops its voice even if `weather_exposure` stays 0.0.
        let env_alpha = if dt > 0.0 {
            (dt / (SOUND_VOLUME_CROSSFADE_TAU_SEC + dt)).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let mut desired_volumes: BTreeMap<usize, f32> = BTreeMap::new();
        for (idx, zone) in self.volumes.iter().enumerate() {
            let Some(event) = zone
                .ambient_sound_event
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            if self.failed_events.contains(event) {
                self.volume_envelopes.remove(&idx);
                continue;
            }
            let is_interior = zone.is_interior_zone();
            let inside = inside_indices.contains(&idx);
            let max_occ = active_interior_indices
                .iter()
                .filter(|&&i_idx| i_idx != idx)
                .filter_map(|&i_idx| self.volumes[i_idx].occlusion_for_volume(&zone.actor_path))
                .fold(0.0_f32, f32::max);
            let target_gain = if is_interior {
                let suppressed_by_nested_interior = inside && max_occ >= 0.99;
                let effective_inside = inside && !suppressed_by_nested_interior;
                let prev_env = self.volume_envelopes.get(&idx).copied().unwrap_or(0.0);
                let target_env = if effective_inside {
                    (1.0 - max_occ).clamp(0.0, 1.0)
                } else {
                    0.0_f32
                };
                let next_env = if dt > 0.0 {
                    let stepped = prev_env + (target_env - prev_env) * env_alpha;
                    if (stepped - target_env).abs() <= 1e-3 {
                        target_env
                    } else {
                        stepped.clamp(0.0, 1.0)
                    }
                } else {
                    target_env
                };
                if next_env <= 0.01 && !effective_inside {
                    self.volume_envelopes.remove(&idx);
                    0.0
                } else {
                    self.volume_envelopes.insert(idx, next_env);
                    (self.interior_volume_gain * next_env).clamp(0.0, MAX_VOICE_GAIN)
                }
            } else if inside && zone.auto_play {
                let suppression = if max_occ > 0.0 {
                    (1.0 - max_occ * self.interior_blend).clamp(0.0, 1.0)
                } else {
                    exterior_scale
                };
                (self.exterior_volume_gain * suppression).clamp(0.0, MAX_VOICE_GAIN)
            } else {
                0.0
            };
            if target_gain > SPATIAL_SILENCE_GAIN_EPS {
                desired_volumes.insert(idx, target_gain);
            }
        }

        let mut stop_vols = Vec::new();
        for (&idx, voice) in &self.active_volumes {
            if !desired_volumes.contains_key(&idx) {
                for tag in &voice.loop_tags {
                    let _ = engine.stop_loop(tag);
                }
                stop_vols.push(idx);
            }
        }
        for idx in stop_vols {
            self.active_volumes.remove(&idx);
        }
        self.scheduled_volume_gusts
            .retain(|&(idx, _), _| desired_volumes.contains_key(&idx));

        for (idx, target_gain) in desired_volumes {
            let zone = &self.volumes[idx];
            let event = zone.ambient_sound_event.as_deref().unwrap_or_default();
            let is_interior = zone.is_interior_zone();
            let has_loop = self.active_volumes.contains_key(&idx);
            let has_gust = self
                .scheduled_volume_gusts
                .keys()
                .any(|&(v_idx, _)| v_idx == idx);

            if !has_loop && !has_gust {
                if engine.store().is_some() {
                    let layers = engine
                        .resolve_event_action_layers_with_switches(event, &[SWITCH_FIRST_PERSON]);
                    if layers.is_empty() {
                        if !engine.store_has_playable_event(event, &[SWITCH_FIRST_PERSON]) {
                            self.failed_events.insert(event.to_string());
                            self.volume_envelopes.remove(&idx);
                        }
                        continue;
                    }
                    let metas = engine
                        .resolve_event_layer_metas_with_switches(event, &[SWITCH_FIRST_PERSON]);
                    let take_n = layers.len().min(MAX_SOUNDSCAPE_ACTION_LAYERS);
                    let mut loop_candidates: Vec<(usize, WwiseSourceRef)> = Vec::new();
                    let mut gust_candidates: Vec<(usize, Vec<WwiseSourceRef>)> = Vec::new();
                    for (layer_idx, layer_sources) in layers.iter().take(take_n).enumerate() {
                        if layer_sources.is_empty() {
                            continue;
                        }
                        let meta = metas.get(layer_idx);
                        let is_multi_child = layer_sources.len() > 1
                            || meta.is_some_and(|m| m.layer_sound_count > 1);
                        let cached_dur = if is_multi_child {
                            engine.source_cached_duration_sec(layer_sources[0])
                        } else {
                            None
                        };
                        if is_periodic_gust_layer(layer_sources, meta, cached_dur) {
                            gust_candidates.push((layer_idx, layer_sources.clone()));
                        } else {
                            loop_candidates.push((layer_idx, layer_sources[0]));
                        }
                    }
                    let total_layers = (loop_candidates.len() + gust_candidates.len()).max(1);
                    let layer_gain = target_gain / (sqrt_f64(total_layers as f64) as f32);

                    let mut started_tags = Vec::new();
                    let base_tag = format!("sound_vol:{idx}");
                    for (layer_idx, src) in loop_candidates {
                        let layer_tag = loop_layer_tag(&base_tag, layer_idx);
                        if engine.play_source_loop_on_bus(
                            &layer_tag,
                            src,
                            layer_gain,
                            0.0,
                            AudioBus::Sfx,
                        ) {
                            started_tags.push(layer_tag);
                        }
                    }
                    if !started_tags.is_empty() {
                        let layer_count = started_tags.len();
                        self.active_volumes.insert(
                            idx,
                            ActiveSoundVolumeVoice {
                                loop_tags: started_tags,
                                actor_path: zone.actor_path.clone(),
                                event_name: event.to_string(),
                                is_interior,
                                layer_count,
                                total_layer_count: total_layers,
                                current_gain: target_gain,
                            },
                        );
                    }
                    let vol_suppressed = !is_interior && gusts_suppressed_indoors;
                    for (layer_idx, sources) in gust_candidates {
                        let sched = ScheduledReplicatedGustLayer::new(
                            idx.saturating_add(1_000),
                            layer_idx,
                            zone.actor_path.clone(),
                            event.to_string(),
                            is_interior,
                            total_layers,
                            sources,
                            dt,
                            if vol_suppressed { 0.0 } else { target_gain },
                        );
                        self.scheduled_volume_gusts.insert((idx, layer_idx), sched);
                    }
                } else {
                    self.active_volumes.insert(
                        idx,
                        ActiveSoundVolumeVoice {
                            loop_tags: vec![format!("sound_vol:{idx}")],
                            actor_path: zone.actor_path.clone(),
                            event_name: event.to_string(),
                            is_interior,
                            layer_count: 1,
                            total_layer_count: 1,
                            current_gain: target_gain,
                        },
                    );
                }
            } else if let Some(voice) = self.active_volumes.get_mut(&idx) {
                voice.current_gain = target_gain;
                let layer_gain = target_gain / (sqrt_f64(voice.total_layer_count.max(1) as f64) as f32);
                for tag in &voice.loop_tags {
                    let _ = engine.set_loop_gain_pan(tag, layer_gain, 0.0);
                }
            }

            let gust_keys: Vec<(usize, usize)> = self
                .scheduled_volume_gusts
                .keys()
                .copied()
                .filter(|&(v_idx, _)| v_idx == idx)
                .collect();
            for key in gust_keys {
                if let Some(gust) = self.scheduled_volume_gusts.get_mut(&key) {
                    let vol_suppressed = !gust.is_interior && gusts_suppressed_indoors;
                    if gust.step(engine, target_gain, vol_suppressed, dt) {
                        self.volume_gust_triggers_fired =
                            self.volume_gust_triggers_fired.saturating_add(1);
                    }
                }
            }
        }

        self.active_volumes.len()
            + self.active_replicated.len()
            + self.scheduled_replicated_gusts.len()
            + self.scheduled_volume_gusts.len()
    }

    /// Stops all active `WwiseSoundVolume` and `WillowReplicatedAmbientSound` voices cleanly.
    pub fn stop_all(&mut self, engine: &mut AudioEngine) {
        for voice in self.active_volumes.values() {
            for tag in &voice.loop_tags {
                let _ = engine.stop_loop(tag);
            }
        }
        for voice in self.active_replicated.values() {
            for tag in &voice.loop_tags {
                let _ = engine.stop_loop(tag);
            }
        }
        self.active_volumes.clear();
        self.volume_envelopes.clear();
        self.active_replicated.clear();
        self.scheduled_replicated_gusts.clear();
        self.scheduled_volume_gusts.clear();
        self.active_reverb_effect = None;
        self.active_interior_zone = None;
        engine.set_indoor_reverb_effect(None);
    }
}

/// Returns ordered `(ambient_music_candidates, combat_music_candidates)` Wwise event names for
/// Borderlands 2's first-hour maps (`Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`), plus
/// `Menumap`. Exact `MusicSwitchCntr` transitions remain **UNVERIFIED** against running game.
pub fn map_music_event_candidates(map_name: &str) -> (&'static [&'static str], &'static [&'static str]) {
    let trimmed = map_name.trim();
    let stem = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let lower = stem.to_ascii_lowercase();
    let lower = lower.strip_suffix(".upk").unwrap_or(&lower);
    let combat = cues::cue_candidates(cues::PlayAudioCue::CombatMusic);

    if lower.contains("menumap") {
        (cues::cue_candidates(cues::PlayAudioCue::MenumapMusic), &[])
    } else if lower.contains("southernshelf") || lower.contains("southern_shelf") {
        (cues::cue_candidates(cues::PlayAudioCue::SouthernShelfMusic), combat)
    } else if lower == "ice_p"
        || lower == "ice"
        || lower.starts_with("ice_")
        || lower.contains("threehorns")
    {
        (
            &[
                "Ak_Play_Music_Act1_Ice",
                "Ak_Play_Music_Act1_Glacial",
            ],
            combat,
        )
    } else if lower.contains("glacial") {
        (cues::cue_candidates(cues::PlayAudioCue::GlacialMusic), combat)
    } else if lower.contains("sanctuary") {
        (cues::cue_candidates(cues::PlayAudioCue::SanctuaryMusic), combat)
    } else {
        (&[], combat)
    }
}

/// Maps a Borderlands 2 map package or display name to its default looping ambient [`cues::PlayAudioCue`], if one
/// is currently wired (**UNVERIFIED** host stand-in).
pub fn ambient_cue_for_map(map_name: &str) -> Option<cues::PlayAudioCue> {
    let lower = map_name.trim().to_ascii_lowercase();
    if lower.contains("sanctuary") {
        Some(cues::PlayAudioCue::SanctuaryAmbience)
    } else if lower.contains("glacial")
        || lower.contains("southernshelf")
        || lower.contains("southern_shelf")
        || lower.starts_with("ice")
        || lower.contains("threehorns")
    {
        Some(cues::PlayAudioCue::GlacialAmbience)
    } else {
        None
    }
}

/// Maps a Borderlands 2 map package or display name to its peaceful exploration [`cues::ZoneMusicTrack`]
/// (**UNVERIFIED** host stand-in).
pub fn zone_music_track_for_map(map_name: &str) -> cues::ZoneMusicTrack {
    let trimmed = map_name.trim();
    let stem = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let lower = stem.to_ascii_lowercase();
    let lower = lower.strip_suffix(".upk").unwrap_or(&lower);

    if lower.contains("menumap") {
        cues::ZoneMusicTrack::Menumap
    } else if lower.contains("southernshelf") || lower.contains("southern_shelf") {
        cues::ZoneMusicTrack::SouthernShelf
    } else if lower.contains("glacial")
        || lower == "ice_p"
        || lower == "ice"
        || lower.starts_with("ice_")
        || lower.contains("threehorns")
    {
        cues::ZoneMusicTrack::Glacial
    } else if lower.contains("sanctuary") {
        cues::ZoneMusicTrack::Sanctuary
    } else {
        cues::ZoneMusicTrack::None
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

pub use cues::{
    DynamicMusicStateMachine, EchoMenuAudioEdgeTracker, FfylPrewarmState,
    MUSIC_COMBAT_DECAY_COOLDOWN_SEC, MUSIC_CROSSFADE_FALL_SEC, MUSIC_CROSSFADE_RISE_SEC,
    MUSIC_TENSION_DECAY_COOLDOWN_SEC, MUSIC_VICTORY_STINGER_DURATION_SEC, MusicIntensitySignals,
    MusicIntensityState, MusicIntensityTransition,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod dialog_tests {
    use super::*;
    use ow_core::num::sin_f64;
    use std::fs;
    use std::path::PathBuf;

    struct DialogTempDir(PathBuf);

    impl DialogTempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ow-host-dialog-story-a2-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for DialogTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_request(line_id: u64, speaker: &str, priority: u8, fallback_sec: f32, is_echo: bool) -> DialogLineRequest {
        DialogLineRequest {
            line_id,
            speaker: speaker.to_string(),
            subtitle_text: format!("Synthetic line {line_id}"),
            portrait_hint: Some(speaker.to_string()),
            wem_source_id: None,
            ak_event_id: None,
            event_name: None,
            is_echo,
            priority,
            fallback_duration_sec: fallback_sec,
            ..Default::default()
        }
    }

    fn make_tone_clip(sample_rate: u32, frames: usize, freq_hz: f64, amplitude: f32) -> Arc<PcmClip> {
        let mut samples = Vec::with_capacity(frames * 2);
        let two_pi = 2.0 * std::f64::consts::PI;
        for i in 0..frames {
            let t = (i as f64) / f64::from(sample_rate);
            let s = (sin_f64(two_pi * freq_hz * t) as f32) * amplitude;
            samples.push(s);
            samples.push(s);
        }
        Arc::new(PcmClip { sample_rate, channels: 2, samples })
    }

    fn synth_pcm16_wav_bytes(sample_rate: u32, samples_i16: &[i16]) -> Vec<u8> {
        let mut fmt_body = Vec::new();
        fmt_body.extend_from_slice(&WAVE_FORMAT_PCM.to_le_bytes());
        fmt_body.extend_from_slice(&1u16.to_le_bytes());
        fmt_body.extend_from_slice(&sample_rate.to_le_bytes());
        fmt_body.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        fmt_body.extend_from_slice(&2u16.to_le_bytes());
        fmt_body.extend_from_slice(&16u16.to_le_bytes());

        let mut data_body = Vec::with_capacity(samples_i16.len() * 2);
        for &s in samples_i16 {
            data_body.extend_from_slice(&s.to_le_bytes());
        }

        let mut wave = Vec::new();
        wave.extend_from_slice(b"WAVE");
        wave.extend_from_slice(b"fmt ");
        wave.extend_from_slice(&(fmt_body.len() as u32).to_le_bytes());
        wave.extend_from_slice(&fmt_body);
        wave.extend_from_slice(b"data");
        wave.extend_from_slice(&(data_body.len() as u32).to_le_bytes());
        wave.extend_from_slice(&data_body);

        let mut riff = Vec::new();
        riff.extend_from_slice(b"RIFF");
        riff.extend_from_slice(&(wave.len() as u32).to_le_bytes());
        riff.extend_from_slice(&wave);
        riff
    }

    fn synth_stream_pck(streams: &[(u32, &[u8])]) -> Vec<u8> {
        let lang_size = 4u32;
        let bank_size = 4u32;
        let stream_size = 4u32 + (streams.len() as u32) * 20;
        let ext_size = 4u32;
        let header_size = 20 + lang_size + bank_size + stream_size + ext_size;
        let mut cursor = (8 + header_size) as usize;

        let mut pck = Vec::new();
        pck.extend_from_slice(b"AKPK");
        pck.extend_from_slice(&header_size.to_le_bytes());
        pck.extend_from_slice(&1u32.to_le_bytes());
        pck.extend_from_slice(&lang_size.to_le_bytes());
        pck.extend_from_slice(&bank_size.to_le_bytes());
        pck.extend_from_slice(&stream_size.to_le_bytes());
        pck.extend_from_slice(&ext_size.to_le_bytes());
        pck.extend_from_slice(&0u32.to_le_bytes());
        pck.extend_from_slice(&0u32.to_le_bytes());
        pck.extend_from_slice(&(streams.len() as u32).to_le_bytes());
        for &(id, bytes) in streams {
            pck.extend_from_slice(&id.to_le_bytes());
            pck.extend_from_slice(&1u32.to_le_bytes());
            pck.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            pck.extend_from_slice(&(cursor as u32).to_le_bytes());
            pck.extend_from_slice(&0u32.to_le_bytes());
            cursor += bytes.len();
        }
        pck.extend_from_slice(&0u32.to_le_bytes());
        for &(_, bytes) in streams {
            pck.extend_from_slice(bytes);
        }
        pck
    }

    #[test]
    fn dialog_queue_fifo_sequencing_and_duration_tracking() {
        let mut q = DialogQueueState::new();
        assert!(!q.is_active());
        assert_eq!(q.active_dialog(), None);

        // Line 1 has a real 0.25 s clip (12,000 frames @ 48 kHz); Line 2 uses 1.5 s fallback.
        let clip1 = make_tone_clip(48_000, 12_000, 1_000.0, 0.5);
        assert_eq!(
            q.enqueue(make_request(1, "Claptrap", 5, 9.0, true), Some(clip1)),
            DialogEnqueueOutcome::StartedImmediately
        );
        assert_eq!(
            q.enqueue(make_request(2, "Hammerlock", 5, 1.5, true), None),
            DialogEnqueueOutcome::Queued
        );
        assert_eq!(q.pending_count(), 1);

        let cur = q.active_dialog().expect("line 1 active");
        assert_eq!(cur.line_id, 1);
        assert!(cur.has_audio);
        assert!((cur.total_duration_sec - 0.25).abs() < 1e-4);
        assert!((cur.remaining_sec - 0.25).abs() < 1e-4);

        // Advance halfway through line 1: no overlap, line 2 stays queued.
        assert!(q.advance(0.10).is_none());
        let mid = q.active_dialog().expect("line 1 still active");
        assert_eq!(mid.line_id, 1);
        assert!((mid.elapsed_sec - 0.10).abs() < 1e-4);
        assert!((mid.remaining_sec - 0.15).abs() < 1e-4);
        assert!((mid.progress() - 0.4).abs() < 1e-3);

        // Finish line 1 -> promotes line 2 cleanly.
        let promoted = q.advance(0.20).expect("line 2 promoted");
        assert_eq!(promoted.line_id, 2);
        assert!(promoted.clip.is_none());
        assert_eq!(q.pending_count(), 0);
        let cur2 = q.active_dialog().expect("line 2 active");
        assert_eq!(cur2.line_id, 2);
        assert!(!cur2.has_audio);
        assert!((cur2.total_duration_sec - 1.5).abs() < 1e-4);

        // Finish line 2 -> returns to idle.
        assert!(q.advance(1.5).is_none());
        assert!(q.active_dialog().is_none());
        assert!(!q.is_active());
    }

    #[test]
    fn dialog_queue_priority_preemption_replaces_lower_priority_bark() {
        let mut q = DialogQueueState::new();
        assert_eq!(
            q.enqueue(make_request(10, "Bandit", 1, 3.0, false), None),
            DialogEnqueueOutcome::StartedImmediately
        );
        assert_eq!(
            q.enqueue(make_request(11, "Bandit", 1, 3.0, false), None),
            DialogEnqueueOutcome::Queued
        );

        // Higher-priority story ECHO preempts active ambient bark immediately.
        assert_eq!(
            q.enqueue(make_request(20, "Angel", 10, 2.0, true), None),
            DialogEnqueueOutcome::Preempted { replaced_line_id: 10 }
        );
        assert_eq!(q.active_dialog().map(|d| d.line_id), Some(20));

        // Same-priority follow-up story ECHO queues FIFO behind line 20 and ahead of prio-1 line 11.
        assert_eq!(
            q.enqueue(make_request(21, "Angel", 10, 1.0, true), None),
            DialogEnqueueOutcome::Queued
        );
        assert_eq!(q.pending_count(), 2);

        let next1 = q.advance(2.0).expect("line 21 promoted next");
        assert_eq!(next1.line_id, 21);
        let next2 = q.advance(1.0).expect("line 11 promoted after higher-priority lines");
        assert_eq!(next2.line_id, 11);
        assert!(q.advance(3.0).is_none());
        assert!(q.active_dialog().is_none());
    }

    #[test]
    fn echo_radio_filter_is_finite_clamped_and_attenuates_low_rumble() {
        let rate = 48_000u32;
        let frames = 4_800usize;
        let two_pi = 2.0 * std::f64::consts::PI;

        // 1. Constant DC + 40 Hz rumble clip -> strongly attenuated by 300 Hz HPF.
        let mut low_samples = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = (i as f64) / f64::from(rate);
            let s = 0.5 + 0.4 * (sin_f64(two_pi * 40.0 * t) as f32);
            low_samples.push(s);
            low_samples.push(s);
        }
        let low_clip = PcmClip { sample_rate: rate, channels: 2, samples: low_samples };
        let filtered_low = apply_echo_radio_filter(&low_clip);
        assert_eq!(filtered_low.samples.len(), low_clip.samples.len());
        let tail_low_peak = filtered_low.samples[frames..]
            .iter()
            .fold(0.0f32, |acc, &s| acc.max(s.abs()));
        assert!(tail_low_peak < 0.15, "expected HPF to attenuate DC/40Hz rumble, got peak={tail_low_peak}");

        // 2. 2 kHz vocal presence tone -> preserved clearly and strictly bounded.
        let voice_clip = make_tone_clip(rate, frames, 2_000.0, 0.5);
        let filtered_voice = apply_echo_radio_filter(&voice_clip);
        let tail_voice_peak = filtered_voice.samples[frames..]
            .iter()
            .fold(0.0f32, |acc, &s| acc.max(s.abs()));
        assert!(tail_voice_peak > 0.35 && tail_voice_peak <= 1.0, "expected audible 2kHz tone, got peak={tail_voice_peak}");

        // 3. Pathological NaN/Inf/extreme spikes -> every output sample stays finite and within [-1.0, 1.0].
        let dirty = PcmClip {
            sample_rate: rate,
            channels: 2,
            samples: vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 100.0, -100.0, 0.5, -0.5, 0.0],
        };
        let clean = apply_echo_radio_filter(&dirty);
        assert_eq!(clean.samples.len(), dirty.samples.len());
        for &s in &clean.samples {
            assert!(s.is_finite() && (-1.0..=1.0).contains(&s), "non-finite or out-of-range sample: {s}");
        }
    }

    #[test]
    fn dialog_ducking_ramps_smoothly_in_queue_and_mixer() {
        // Queue ducking ramp: 1.0 -> DIALOG_DUCK_GAIN (0.55) -> 1.0.
        let mut q = DialogQueueState::new();
        assert!((q.dialog_duck_factor() - 1.0).abs() < 1e-6);
        q.enqueue(make_request(1, "Roland", 8, 0.5, true), None);

        q.advance(0.04);
        let mid_attack = q.dialog_duck_factor();
        assert!(
            mid_attack < 1.0 && mid_attack > DIALOG_DUCK_GAIN,
            "expected smooth partial attack ducking, got {mid_attack}"
        );
        q.advance(0.10);
        assert!(
            (q.dialog_duck_factor() - DIALOG_DUCK_GAIN).abs() < 1e-4,
            "expected settled ducking at {DIALOG_DUCK_GAIN}, got {}",
            q.dialog_duck_factor()
        );

        // Complete the line (0.5s total -> advance remaining 0.36s + 0.04s release).
        q.advance(0.36);
        assert!(q.active_dialog().is_none());
        q.advance(0.15);
        let mid_release = q.dialog_duck_factor();
        assert!(
            mid_release > DIALOG_DUCK_GAIN && mid_release < 1.0,
            "expected smooth release ramp, got {mid_release}"
        );
        q.advance(0.30);
        assert!((q.dialog_duck_factor() - 1.0).abs() < 1e-5);

        // AudioMixer VoiceOverBus ducks looping background music cleanly and recovers after VO drains.
        let mut mixer = AudioMixer::new(1_000);
        let music = Arc::new(PcmClip {
            sample_rate: 1_000,
            channels: 2,
            samples: vec![0.8, 0.8, 0.8, 0.8],
        });
        mixer.set_loop("music", music, 1.0, 0.0);

        // Idle loop output is 0.8.
        let mut idle_out = [0.0f32; 4];
        mixer.mix_into_stereo(&mut idle_out);
        assert!((idle_out[0] - 0.8).abs() < 1e-4);

        // Start a 150-frame (0.15 s @ 1 kHz) silent VO clip so we observe pure music ducking.
        let vo_silent = Arc::new(PcmClip {
            sample_rate: 1_000,
            channels: 2,
            samples: vec![0.0; 300],
        });
        mixer.set_voice_over(99, vo_silent, 1.0);
        let mut ducked_buf = vec![0.0f32; 300];
        mixer.mix_into_stereo(&mut ducked_buf);
        // After 0.08 s attack, end of 0.15 s buffer is settled at 0.8 * 0.55 = 0.44.
        let settled_sample = ducked_buf[ducked_buf.len() - 2];
        assert!(
            (settled_sample - 0.8 * DIALOG_DUCK_GAIN).abs() < 1e-3,
            "expected ducked loop sample ~0.44, got {settled_sample}"
        );
        assert!(!mixer.is_voice_over_playing());

        // Mix 450 frames (0.45 s > 0.35 s release) -> ducking recovers to 1.0 (loop back to 0.8).
        let mut release_buf = vec![0.0f32; 900];
        mixer.mix_into_stereo(&mut release_buf);
        let recovered = release_buf[release_buf.len() - 2];
        assert!((recovered - 0.8).abs() < 1e-3, "expected recovered loop ~0.8, got {recovered}");
        assert!((mixer.dialog_duck_factor() - 1.0).abs() < 1e-4);
    }

    #[test]
    fn audio_engine_dialog_plays_synthetic_vo_stream_with_echo_filter() {
        let dir = DialogTempDir::new("engine-vo");
        let en_dir = dir.0.join("WillowGame").join("CookedPCConsole").join("English(US)");
        fs::create_dir_all(&en_dir).unwrap();

        // Build a 0.1 s 1.5 kHz mono PCM16 .wem at 24 kHz inside English(US)/Audio_Streaming.pck.
        let rate = 24_000u32;
        let frames = 2_400usize;
        let two_pi = 2.0 * std::f64::consts::PI;
        let mut pcm_i16 = Vec::with_capacity(frames);
        for i in 0..frames {
            let t = (i as f64) / f64::from(rate);
            let v = (sin_f64(two_pi * 1_500.0 * t) * 16_000.0) as i16;
            pcm_i16.push(v);
        }
        let wem = synth_pcm16_wav_bytes(rate, &pcm_i16);
        fs::write(en_dir.join("Audio_Streaming.pck"), synth_stream_pck(&[(777_001, &wem)])).unwrap();

        let mut engine = AudioEngine::new_headless(Some(&dir.0), 48_000);
        assert_eq!(engine.vo_catalog().stream_count(), 1);

        let mut req = make_request(42, "Marcus", 8, 5.0, true);
        req.wem_source_id = Some(777_001);
        assert_eq!(engine.enqueue_dialog(req), DialogEnqueueOutcome::StartedImmediately);

        let active = engine.active_dialog().expect("active VO dialog");
        assert_eq!(active.line_id, 42);
        assert!(active.has_audio);
        assert!((active.total_duration_sec - 0.1).abs() < 0.01);

        // Mixer outputs non-silent finite stereo PCM on VoiceOverBus.
        let mut stereo = vec![0.0f32; 1024];
        engine.mixer().lock().unwrap().mix_into_stereo(&mut stereo);
        let peak = stereo.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
        assert!(peak > 0.05 && peak <= 1.0, "expected audible VO PCM, got peak={peak}");
        assert!(stereo.iter().all(|s| s.is_finite()));

        // Tick past duration -> returns to idle.
        assert!(engine.tick_dialog(0.15).is_none());
        assert!(engine.active_dialog().is_none());
    }

    #[test]
    fn voice_over_gain_applies_linearly_and_queue_eviction_handles_u8_max_and_non_finite_dt() {
        // 1. `AudioEngine::set_voice_over_gain` applies linearly (not squared) on active & promoted lines.
        let dir = DialogTempDir::new("engine-vo-gain");
        let en_dir = dir.0.join("WillowGame").join("CookedPCConsole").join("English(US)");
        fs::create_dir_all(&en_dir).unwrap();
        let pcm_i16 = vec![16_384i16; 2_400]; // constant +0.5 amplitude DC pulse (no ECHO filter)
        let wem = synth_pcm16_wav_bytes(24_000, &pcm_i16);
        fs::write(en_dir.join("Audio_Streaming.pck"), synth_stream_pck(&[(888_001, &wem)])).unwrap();

        let mut engine = AudioEngine::new_headless(Some(&dir.0), 48_000);
        engine.set_voice_over_gain(0.5);
        let mut req = make_request(1, "Synth", 5, 1.0, false);
        req.wem_source_id = Some(888_001);
        assert_eq!(engine.enqueue_dialog(req), DialogEnqueueOutcome::StartedImmediately);
        let mut stereo = vec![0.0f32; 64];
        engine.mixer().lock().unwrap().mix_into_stereo(&mut stereo);
        let peak = stereo.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
        // 0.5 input * 0.5 linear gain = ~0.25 (squared would wrongly produce ~0.125).
        assert!(
            (peak - 0.25).abs() < 0.03,
            "expected linear 0.5x voice_over_gain (~0.25 peak), got {peak}"
        );

        // 2. Queue-full eviction works consistently at priority `u8::MAX` and ignores non-finite dt/fallback.
        let mut q = DialogQueueState::new();
        assert_eq!(
            q.enqueue(make_request(1, "Lead", u8::MAX, f32::NAN, false), None),
            DialogEnqueueOutcome::StartedImmediately
        );
        assert!(q.active_dialog().unwrap().total_duration_sec.is_finite());
        for i in 0..MAX_DIALOG_QUEUE_LEN {
            assert_eq!(
                q.enqueue(make_request(10 + i as u64, "Q", u8::MAX, f32::INFINITY, false), None),
                DialogEnqueueOutcome::Queued
            );
        }
        assert_eq!(q.pending_count(), MAX_DIALOG_QUEUE_LEN);
        // Incoming u8::MAX evicts oldest u8::MAX (id=10) instead of wrongly returning DroppedQueueFull.
        assert_eq!(
            q.enqueue(make_request(999, "NewMax", u8::MAX, -5.0, false), None),
            DialogEnqueueOutcome::Queued
        );
        assert_eq!(q.pending_count(), MAX_DIALOG_QUEUE_LEN);
        // Non-finite and negative dt do not corrupt active timers or ducking.
        for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0] {
            assert!(q.advance(bad_dt).is_none());
            assert!(q.dialog_duck_factor().is_finite());
            assert!(q.active_dialog().unwrap().remaining_sec.is_finite());
        }
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_vo_catalog_decodes_real_vo_wem_to_finite_pcm() {
        let root = std::env::var_os("OPENWILLOW_BL2")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        if !root.is_dir() {
            eprintln!("skipping real_install_vo_catalog_decodes_real_vo_wem_to_finite_pcm: BL2 not found at {}", root.display());
            return;
        }

        let catalog = WwiseVoCatalog::discover(&root, None);
        assert!(catalog.archive_count() >= 4);
        assert!(catalog.localized_archive_count() >= 2);
        let source_id = catalog
            .first_localized_stream_id()
            .expect("at least one localized VO stream in BL2 install");

        let wem = catalog.read_vo_wem_by_source_id(source_id).expect("read real VO .wem stream");
        let decoded = decode_wem_to_pcm(&wem).expect("decode real BL2 VO .wem to PCM");
        assert!(decoded.frame_count() > 0);
        assert!(decoded.samples.iter().all(|s| s.is_finite()));
        assert!(decoded.peak_amplitude() > 0.001, "expected non-silent real VO clip");

        let stereo = decoded.to_stereo_at_rate(DEFAULT_HEADLESS_SAMPLE_RATE);
        let echo_filtered = apply_echo_radio_filter(&stereo);
        assert_eq!(echo_filtered.samples.len(), stereo.samples.len());
        assert!(echo_filtered.samples.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));

        // Also verify end-to-end AudioEngine dialog enqueue & VoiceOverBus mixing on real BL2 VO stream.
        let mut engine = AudioEngine::new_headless(Some(&root), DEFAULT_HEADLESS_SAMPLE_RATE);
        let mut req = make_request(1, "BL2_VO_Test", 10, 2.0, true);
        req.wem_source_id = Some(source_id);
        assert_eq!(engine.enqueue_dialog(req), DialogEnqueueOutcome::StartedImmediately);
        let active = engine.active_dialog().expect("active real BL2 dialog");
        assert!(active.has_audio);
        assert!(active.total_duration_sec > 0.05);

        let mut buf = vec![0.0f32; 4096];
        engine.mixer().lock().unwrap().mix_into_stereo(&mut buf);
        assert!(buf.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)));
        eprintln!(
            "Real BL2 VO decode OK: source_id={} frames={} rate={}Hz ch={} dur={}s peak={}",
            source_id,
            decoded.frame_count(),
            decoded.sample_rate,
            decoded.channels,
            ow_core::fmt::fmt_f(decoded.duration_seconds(), 3),
            ow_core::fmt::fmt_f(f64::from(decoded.peak_amplitude()), 4)
        );

        // Also verify Claptrap speaker fallback resolves and decodes a real localized Claptrap VO clip.
        let mut ct_req = make_request(2, "Claptrap", 90, 3.0, false);
        ct_req.event_name = None;
        ct_req.wem_source_id = None;
        let _ = engine.enqueue_dialog(ct_req);
        assert!(
            engine.has_event("Ak_Play_VOCT_Claptrap_Quest_New")
                || engine.has_event("Ak_Play_VOCT_Claptrap_Quest_During")
                || engine.has_event("Ak_Play_VOCT_Claptrap_Quest_No_New"),
            "expected at least one localized Claptrap VO event in real BL2 install"
        );
    }

    #[test]
    fn vo_event_classifier_and_speaker_candidates_are_deterministic() {
        assert!(is_vo_event_name("Ak_Play_VOCT_Claptrap_Quest_New"));
        assert!(is_vo_event_name("Play_VO_Ep01_Claptrap"));
        assert!(is_vo_event_name("Ak_Play_VOSQ_RockPaperGeno_01_EchoX_Marcus"));
        assert!(!is_vo_event_name("Ak_Play_Wep_Revolver_Shot"));
        assert!(!is_vo_event_name("Ak_Play_UI_Volume_Tick"));
        assert!(!speaker_vo_event_candidates("Claptrap").is_empty());
        assert!(!speaker_vo_event_candidates("Sir Hammerlock").is_empty());
        assert!(speaker_vo_event_candidates("UnknownNPC").is_empty());
    }

    #[test]
    fn cinematic_2d_event_name_classifier_is_case_insensitive_and_precise() {
        assert!(is_cinematic_2d_event_name("Ak_Play_Cin_Claptrap_Eye_Stolen"));
        assert!(is_cinematic_2d_event_name("Play_Cin_Claptrap_Eye_Stolen"));
        assert!(is_cinematic_2d_event_name("ak_play_cin_titlecard_knuckledragger"));
        assert!(is_cinematic_2d_event_name("  PLAY_CIN_TITLECARD_FLYNT  "));
        assert!(!is_cinematic_2d_event_name("Ak_Play_Obj_BullyMong_Pile_Open"));
        assert!(!is_cinematic_2d_event_name("Ak_Play_Wep_Pistol_Maliwan_Shot"));
        assert!(!is_cinematic_2d_event_name("Ak_Play_VO_Ep2_Pt1_01_echo_Angel"));
        assert!(!is_cinematic_2d_event_name("Ak_Play_UI_HUD_Initialize_Sequence"));
        assert!(!is_cinematic_2d_event_name(""));
    }

    #[test]
    fn async_dialog_echo_uses_fallback_then_refines_duration_and_plays_filtered_pcm() {
        let dir = DialogTempDir::new("async-echo-angel");
        let en_dir = dir.0.join("WillowGame").join("CookedPCConsole").join("English(US)");
        fs::create_dir_all(&en_dir).unwrap();

        // Build a 0.25 s 1.5 kHz mono PCM16 .wem at 24 kHz inside English(US)/Audio_Streaming.pck.
        let rate = 24_000u32;
        let frames = 6_000usize;
        let two_pi = 2.0 * std::f64::consts::PI;
        let mut pcm_i16 = Vec::with_capacity(frames);
        for i in 0..frames {
            let t = (i as f64) / f64::from(rate);
            let v = (sin_f64(two_pi * 1_500.0 * t) * 18_000.0) as i16;
            pcm_i16.push(v);
        }
        let wem = synth_pcm16_wav_bytes(rate, &pcm_i16);
        fs::write(en_dir.join("Audio_Streaming.pck"), synth_stream_pck(&[(901_001, &wem)])).unwrap();

        let mut engine = AudioEngine::new_headless(Some(&dir.0), 48_000).with_async_decode(true);
        assert!(engine.is_async_decode_enabled());

        // Line 1: Angel ECHO with zero/invalid fallback -> must never drop or zero-duration while decoding.
        let mut req1 = make_request(101, "Angel", 10, 0.0, true);
        req1.wem_source_id = Some(901_001);
        assert_eq!(engine.enqueue_dialog(req1), DialogEnqueueOutcome::StartedImmediately);
        {
            let active = engine.active_dialog().expect("Angel ECHO must be active while decoding");
            assert_eq!(active.line_id, 101);
            assert!(active.is_echo);
            assert!(
                (active.total_duration_sec - DEFAULT_DIALOG_FALLBACK_SEC).abs() < 1e-4,
                "expected fallback duration {:?}, got {:?}",
                DEFAULT_DIALOG_FALLBACK_SEC,
                active.total_duration_sec
            );
            assert!(!active.has_audio);
        }

        // Line 2: Queued follow-up ECHO line while line 1 is active.
        let mut req2 = make_request(102, "Angel", 10, 3.0, true);
        req2.wem_source_id = Some(901_001);
        assert_eq!(engine.enqueue_dialog(req2), DialogEnqueueOutcome::Queued);

        // Drain async decodes -> active line refines to real 0.25 s duration and streams audio on VoiceOverBus.
        let drained = engine.drain_async_decodes();
        assert!(drained >= 1, "expected at least one decoded async dialog clip, got {drained}");
        {
            let active = engine.active_dialog().expect("Angel ECHO still active after decode");
            assert_eq!(active.line_id, 101);
            assert!(active.has_audio);
            assert!(
                (active.total_duration_sec - 0.25).abs() < 0.02,
                "expected refined clip duration ~0.25s, got {:?}",
                active.total_duration_sec
            );
        }

        let mut stereo = vec![0.0f32; 1024];
        engine.mixer().lock().unwrap().mix_into_stereo(&mut stereo);
        let peak = stereo.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
        assert!(
            peak > 0.05 && peak <= 1.0,
            "expected audible ECHO-filtered PCM after async drain, got peak={peak:?}"
        );
        assert!(stereo.iter().all(|s| s.is_finite()));

        // Finishing line 1 promotes line 2 with its decoded clip already attached (real 0.25 s duration).
        let next = engine.tick_dialog(0.30).expect("line 2 promoted");
        assert_eq!(next.line_id, 102);
        assert!(next.has_audio);
        assert!((next.total_duration_sec - 0.25).abs() < 0.02);
    }
}

#[cfg(test)]
mod southern_shelf_audio_tests {
    use super::*;
    use crate::audio::cues::{
        PlayAudioBridge, PlayAudioCue, TITLECARD_FLAVORTEXT_SFX_BOOM_BEWM, TITLECARD_FLAVORTEXT_SFX_FLYNT,
        TITLECARD_FLAVORTEXT_SFX_HAMMERLOCK, TITLECARD_SFX_BOOM_BEWM, TITLECARD_SFX_FLYNT,
        TITLECARD_SFX_HAMMERLOCK, ZoneMusicTrack,
    };
    use std::fs;
    use std::path::PathBuf;

    struct ShelfTempDir(PathBuf);

    impl ShelfTempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ow-host-shelf-audio-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for ShelfTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn synth_pcm16_wav(sample_rate: u32, samples_i16: &[i16]) -> Vec<u8> {
        let mut fmt_body = Vec::new();
        fmt_body.extend_from_slice(&WAVE_FORMAT_PCM.to_le_bytes());
        fmt_body.extend_from_slice(&1u16.to_le_bytes());
        fmt_body.extend_from_slice(&sample_rate.to_le_bytes());
        fmt_body.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        fmt_body.extend_from_slice(&2u16.to_le_bytes());
        fmt_body.extend_from_slice(&16u16.to_le_bytes());

        let mut data_body = Vec::with_capacity(samples_i16.len() * 2);
        for &s in samples_i16 {
            data_body.extend_from_slice(&s.to_le_bytes());
        }

        let mut wave = Vec::new();
        wave.extend_from_slice(b"WAVE");
        wave.extend_from_slice(b"fmt ");
        wave.extend_from_slice(&(fmt_body.len() as u32).to_le_bytes());
        wave.extend_from_slice(&fmt_body);
        wave.extend_from_slice(b"data");
        wave.extend_from_slice(&(data_body.len() as u32).to_le_bytes());
        wave.extend_from_slice(&data_body);

        let mut riff = Vec::new();
        riff.extend_from_slice(b"RIFF");
        riff.extend_from_slice(&(wave.len() as u32).to_le_bytes());
        riff.extend_from_slice(&wave);
        riff
    }

    fn build_synth_banks_pck(entries: &[(&str, &[i16])]) -> Vec<u8> {
        let bank_id = ow_assets::wwise::fnv1_32("Synth_SouthernShelf_Bank");
        let chunk = |tag: &[u8; 4], payload: &[u8]| {
            let mut c = Vec::with_capacity(8 + payload.len());
            c.extend_from_slice(tag);
            c.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            c.extend_from_slice(payload);
            c
        };
        let mut bkhd = Vec::new();
        bkhd.extend_from_slice(&62u32.to_le_bytes());
        bkhd.extend_from_slice(&bank_id.to_le_bytes());

        let mut didx = Vec::new();
        let mut data = Vec::new();
        let mut hirc_bodies = Vec::new();
        let mut hirc_count = 0u32;
        for (idx, &(ev_name, pcm)) in entries.iter().enumerate() {
            let source_id = 7_000u32 + idx as u32;
            let sound_id = 70_000u32 + idx as u32;
            let action_id = 80_000u32 + idx as u32;
            let wav = synth_pcm16_wav(48_000, pcm);
            let offset = data.len() as u32;
            data.extend_from_slice(&wav);
            didx.extend_from_slice(&source_id.to_le_bytes());
            didx.extend_from_slice(&offset.to_le_bytes());
            didx.extend_from_slice(&(wav.len() as u32).to_le_bytes());

            hirc_bodies.push(ow_assets::wwise::HIRC_SOUND);
            hirc_bodies.extend_from_slice(&16u32.to_le_bytes());
            hirc_bodies.extend_from_slice(&sound_id.to_le_bytes());
            hirc_bodies.extend_from_slice(&0x0001_0001u32.to_le_bytes());
            hirc_bodies.extend_from_slice(&0u32.to_le_bytes());
            hirc_bodies.extend_from_slice(&source_id.to_le_bytes());

            hirc_bodies.push(ow_assets::wwise::HIRC_ACTION);
            hirc_bodies.extend_from_slice(&17u32.to_le_bytes());
            hirc_bodies.extend_from_slice(&action_id.to_le_bytes());
            hirc_bodies.extend_from_slice(&ow_assets::wwise::HIRC_ACTION_PLAY.to_le_bytes());
            hirc_bodies.extend_from_slice(&sound_id.to_le_bytes());
            hirc_bodies.extend_from_slice(&[0, 0, 4]);
            hirc_bodies.extend_from_slice(&bank_id.to_le_bytes());

            hirc_bodies.push(ow_assets::wwise::HIRC_EVENT);
            hirc_bodies.extend_from_slice(&12u32.to_le_bytes());
            hirc_bodies.extend_from_slice(&ow_assets::wwise::fnv1_32(ev_name).to_le_bytes());
            hirc_bodies.extend_from_slice(&1u32.to_le_bytes());
            hirc_bodies.extend_from_slice(&action_id.to_le_bytes());
            hirc_count += 3;
        }
        let mut hirc = Vec::with_capacity(4 + hirc_bodies.len());
        hirc.extend_from_slice(&hirc_count.to_le_bytes());
        hirc.extend_from_slice(&hirc_bodies);

        let mut bnk = Vec::new();
        bnk.extend_from_slice(&chunk(b"BKHD", &bkhd));
        bnk.extend_from_slice(&chunk(b"DIDX", &didx));
        bnk.extend_from_slice(&chunk(b"DATA", &data));
        bnk.extend_from_slice(&chunk(b"HIRC", &hirc));

        let header_size = 20 + 4 + 24 + 4 + 4u32;
        let data_offset = 8 + header_size;
        let mut pck = Vec::new();
        pck.extend_from_slice(b"AKPK");
        pck.extend_from_slice(&header_size.to_le_bytes());
        pck.extend_from_slice(&1u32.to_le_bytes());
        pck.extend_from_slice(&4u32.to_le_bytes());
        pck.extend_from_slice(&24u32.to_le_bytes());
        pck.extend_from_slice(&4u32.to_le_bytes());
        pck.extend_from_slice(&4u32.to_le_bytes());
        pck.extend_from_slice(&0u32.to_le_bytes());
        pck.extend_from_slice(&1u32.to_le_bytes());
        pck.extend_from_slice(&bank_id.to_le_bytes());
        pck.extend_from_slice(&1u32.to_le_bytes());
        pck.extend_from_slice(&(bnk.len() as u32).to_le_bytes());
        pck.extend_from_slice(&data_offset.to_le_bytes());
        pck.extend_from_slice(&0u32.to_le_bytes());
        pck.extend_from_slice(&0u32.to_le_bytes());
        pck.extend_from_slice(&0u32.to_le_bytes());
        pck.extend_from_slice(&bnk);
        pck
    }

    #[test]
    fn southern_shelf_map_routing_and_synthetic_music_and_titlecard_resolution() {
        assert_eq!(zone_music_track_for_map("SouthernShelf_P"), ZoneMusicTrack::SouthernShelf);
        assert_eq!(zone_music_track_for_map("southern_shelf.upk"), ZoneMusicTrack::SouthernShelf);
        assert_eq!(zone_music_track_for_map("Glacial_P"), ZoneMusicTrack::Glacial);
        assert_eq!(zone_music_track_for_map("Sanctuary_P"), ZoneMusicTrack::Sanctuary);
        assert_eq!(zone_music_track_for_map("Menumap"), ZoneMusicTrack::Menumap);
        assert_eq!(zone_music_track_for_map("Unknown_P"), ZoneMusicTrack::None);
        assert_eq!(ambient_cue_for_map("SouthernShelf_P"), Some(PlayAudioCue::GlacialAmbience));
        assert_eq!(ambient_cue_for_map("southern_shelf"), Some(PlayAudioCue::GlacialAmbience));
        assert_eq!(footstep_surface_for_map("SouthernShelf_P"), FootstepSurface::Snow);

        // 1. Primary Southern Shelf music + all 6 Ch.2 titlecard stings resolve and play cleanly.
        let dir = ShelfTempDir::new("primary");
        let pck = build_synth_banks_pck(&[
            ("Play_Music_Act1_Southern_Shelf", &[16_000, -16_000, 16_000, -16_000]),
            ("Play_Cin_Titlecard_Hammerlock", &[20_000, -20_000]),
            ("Play_Cin_Titlecard_Hammerlock_FLAVORTEXT", &[12_000, -12_000]),
            ("Play_Cin_Titlecard_BoomBoom", &[22_000, -22_000]),
            ("Play_Cin_Titlecard_BoomBoom_FLAVORTEXT", &[14_000, -14_000]),
            ("Play_Cin_Titlecard_Flynt", &[24_000, -24_000]),
            ("Play_Cin_Titlecard_Flynt_FLAVORTEXT", &[15_000, -15_000]),
        ]);
        fs::write(dir.0.join("Audio_Banks.pck"), &pck).unwrap();

        let mut bridge = PlayAudioBridge::new_headless(Some(&dir.0), 48_000, "SouthernShelf_P");
        bridge.set_zone_music(ZoneMusicTrack::SouthernShelf);
        bridge.update_zone_music(2.0);
        assert_eq!(bridge.active_zone_music(), ZoneMusicTrack::SouthernShelf);
        assert_eq!(
            bridge.resolved_event_name(PlayAudioCue::SouthernShelfMusic),
            Some("Ak_Play_Music_Act1_Southern_Shelf")
        );

        let mut music_buf = [0.0f32; 8];
        bridge.engine().mixer().lock().unwrap().mix_into_stereo(&mut music_buf);
        let peak = music_buf.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
        assert!(peak > 0.05 && peak <= 1.0, "expected audible SouthernShelfMusic, got peak={peak}");

        for ev in [
            TITLECARD_SFX_HAMMERLOCK,
            TITLECARD_FLAVORTEXT_SFX_HAMMERLOCK,
            TITLECARD_SFX_BOOM_BEWM,
            TITLECARD_FLAVORTEXT_SFX_BOOM_BEWM,
            TITLECARD_SFX_FLYNT,
            TITLECARD_FLAVORTEXT_SFX_FLYNT,
        ] {
            assert!(
                bridge.engine_mut().has_event_with_switches(ev, &[]),
                "synthetic pack must resolve {ev}"
            );
            assert!(
                bridge.engine_mut().play_event_with_switches(ev, &[], 0.6),
                "synthetic pack must play {ev}"
            );
        }

        // 2. Synthetic fallback: if Play_Music_Act1_Southern_Shelf is absent, falls back cleanly to Glacial music.
        let dir_fb = ShelfTempDir::new("fallback");
        let pck_fb = build_synth_banks_pck(&[
            ("Play_Music_Act1_Glacial", &[14_000, -14_000, 14_000, -14_000]),
        ]);
        fs::write(dir_fb.0.join("Audio_Banks.pck"), &pck_fb).unwrap();

        let mut fb_bridge = PlayAudioBridge::new_headless(Some(&dir_fb.0), 48_000, "SouthernShelf_P");
        fb_bridge.set_zone_music(ZoneMusicTrack::SouthernShelf);
        fb_bridge.update_zone_music(2.0);
        assert_eq!(
            fb_bridge.resolved_event_name(PlayAudioCue::SouthernShelfMusic),
            Some("Ak_Play_Music_Act1_Glacial")
        );
    }

    #[test]
    fn async_decode_worker_avoids_blocking_populates_cache_and_plays_on_drain() {
        let dir = ShelfTempDir::new("async-decode");
        let pck = build_synth_banks_pck(&[
            ("Play_Obj_BullyMong_Pile_Open", &[20_000, -20_000, 20_000, -20_000]),
            ("Play_Amb_Wind_Med_01", &[16_000, -16_000, 16_000, -16_000]),
        ]);
        fs::write(dir.0.join("Audio_Banks.pck"), &pck).unwrap();

        let mut engine = AudioEngine::new_headless(Some(&dir.0), 48_000).with_async_decode(true);
        assert_eq!(engine.cached_clip_count(), 0);

        // Cache miss enqueues async decode and deduplicates duplicate triggers while in-flight.
        assert!(engine.play_event("Ak_Play_Obj_BullyMong_Pile_Open", 0.8));
        assert!(engine.play_event("Ak_Play_Obj_BullyMong_Pile_Open", 0.8));
        assert_eq!(engine.cached_clip_count(), 0);
        assert_eq!(engine.pending_async_decode_count(), 1);
        assert_eq!(engine.pending_oneshot_count(), 2);

        // Also queue an async looping event and update its gain before decode completes.
        assert!(engine.play_looping_event("wind", "Ak_Play_Amb_Wind_Med_01", 0.0));
        assert!(engine.set_loop_gain("wind", 0.5));

        // Draining populates the cache and starts both pending oneshots and the loop cleanly.
        let drained = engine.drain_async_decodes();
        assert_eq!(drained, 2);
        assert_eq!(engine.cached_clip_count(), 2);
        assert_eq!(engine.pending_async_decode_count(), 0);
        assert_eq!(engine.pending_oneshot_count(), 0);
        assert!(engine.active_voice_count() >= 3);

        let mut buf = [0.0f32; 8];
        engine.mixer().lock().unwrap().mix_into_stereo(&mut buf);
        let peak = buf.iter().fold(0.0f32, |acc, &s| acc.max(s.abs()));
        assert!(peak > 0.1 && peak <= 1.0, "expected audible mixed PCM, got peak={peak:?}");

        // Second trigger hits cache immediately with zero async queue activity.
        engine.mixer().lock().unwrap().stop_all();
        assert!(engine.play_event("Ak_Play_Obj_BullyMong_Pile_Open", 0.7));
        assert_eq!(engine.pending_async_decode_count(), 0);
        assert_eq!(engine.pending_oneshot_count(), 0);
        assert_eq!(engine.active_voice_count(), 1);
    }

    #[test]
    fn cinematic_2d_event_bypasses_3d_distance_attenuation_in_spatial_and_bridge_calls() {
        let dir = ShelfTempDir::new("cinematic-2d");
        let pck = build_synth_banks_pck(&[
            ("Play_Cin_Claptrap_Eye_Stolen", &[16_384, 16_384, 16_384, 16_384]),
            ("Play_Obj_BullyMong_Pile_Open", &[16_384, 16_384, 16_384, 16_384]),
        ]);
        fs::write(dir.0.join("Audio_Banks.pck"), &pck).unwrap();

        let listener = SpatialAudioListener {
            eye: [0.0, 0.0, 1_800.0],
            forward: [1.0, 0.0, 0.0],
            right: [0.0, 1.0, 0.0],
        };
        let far_source = [0.0, 500.0, 0.0]; // > 1,800 uu away and offset to the right

        let mut engine = AudioEngine::new_headless(Some(&dir.0), 48_000);
        // Non-cinematic world event beyond max_distance is silent and skipped.
        assert!(!engine.play_event_spatial(
            "Ak_Play_Obj_BullyMong_Pile_Open",
            &[SWITCH_FIRST_PERSON],
            &listener,
            far_source,
            0.8,
            1_500.0,
        ));
        assert_eq!(engine.active_voice_count(), 0);

        // Cinematic Eye-Rip event at the exact same far distance plays full-volume 2D center-panned (L == R).
        assert!(engine.play_event_spatial(
            "Ak_Play_Cin_Claptrap_Eye_Stolen",
            &[SWITCH_FIRST_PERSON],
            &listener,
            far_source,
            0.8,
            1_500.0,
        ));
        let mut cin_buf = [0.0f32; 4];
        engine.mixer().lock().unwrap().mix_into_stereo(&mut cin_buf);
        // Input 16384/32768 = 0.5 * 0.8 gain = 0.40 on both L and R channels.
        assert!(
            (cin_buf[0] - 0.40).abs() < 0.02 && (cin_buf[1] - 0.40).abs() < 0.02,
            "expected full unattenuated 2D stereo (0.40, 0.40), got ({:?}, {:?})",
            cin_buf[0],
            cin_buf[1]
        );

        // Also verify PlayAudioBridge::play_world_or_cinematic_event routes identically.
        let mut bridge = PlayAudioBridge::new_headless(Some(&dir.0), 48_000, "Glacial_P");
        assert!(bridge.play_world_or_cinematic_event(
            "Ak_Play_Cin_Claptrap_Eye_Stolen",
            &[SWITCH_FIRST_PERSON],
            Some(&listener),
            far_source,
            0.6,
            1_000.0,
        ));
        let mut bridge_buf = [0.0f32; 4];
        bridge.engine().mixer().lock().unwrap().mix_into_stereo(&mut bridge_buf);
        assert!(
            (bridge_buf[0] - 0.30).abs() < 0.02 && (bridge_buf[1] - 0.30).abs() < 0.02,
            "expected full 2D bridge playback (0.30, 0.30), got ({:?}, {:?})",
            bridge_buf[0],
            bridge_buf[1]
        );
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_verifies_southern_shelf_music_and_ch2_titlecard_wwise_stings() {
        let root = std::env::var_os("OPENWILLOW_BL2")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        let cooked = ow_core::install::cooked_or_join(&root).expect("BL2 CookedPCConsole");
        assert!(cooked.is_dir(), "BL2 CookedPCConsole not found at {}", cooked.display());

        let store = WwiseAudioStore::open(&cooked).expect("open BL2 WwiseAudioStore");

        // 1. Verify bank-presence of Ak_Play_Music_Act1_Southern_Shelf in SouthernShelf_P_SFX.
        assert!(
            store.has_event_name("Ak_Play_Music_Act1_Southern_Shelf"),
            "Ak_Play_Music_Act1_Southern_Shelf must exist in installed Audio_Banks.pck"
        );

        // 2. Verify PlayAudioBridge activates SouthernShelfMusic cleanly on SouthernShelf_P.
        let mut bridge = PlayAudioBridge::new_headless(Some(&cooked), 48_000, "SouthernShelf_P");
        bridge.set_zone_music(ZoneMusicTrack::SouthernShelf);
        bridge.update_zone_music(2.0);
        let winning_music = bridge
            .resolved_event_name(PlayAudioCue::SouthernShelfMusic)
            .expect("SouthernShelfMusic must resolve a playable Southern Shelf event");
        eprintln!("SouthernShelfMusic resolved -> {winning_music}");

        // 3. Verify all 6 Chapter 2 TitleCard Wwise stings resolve through WwiseAudioStore and AudioEngine.
        let mut engine = AudioEngine::new_headless(Some(&cooked), DEFAULT_HEADLESS_SAMPLE_RATE);
        let titlecard_events = [
            TITLECARD_SFX_HAMMERLOCK,
            TITLECARD_FLAVORTEXT_SFX_HAMMERLOCK,
            TITLECARD_SFX_BOOM_BEWM,
            TITLECARD_FLAVORTEXT_SFX_BOOM_BEWM,
            TITLECARD_SFX_FLYNT,
            TITLECARD_FLAVORTEXT_SFX_FLYNT,
        ];
        for ev in titlecard_events {
            let trace = store
                .resolve_event_trace_with_switches(ev, &[])
                .unwrap_or_else(|| panic!("{ev} failed to resolve in Audio_Banks.pck"));
            assert!(!trace.sources.is_empty(), "{ev} resolved 0 sources");
            assert!(engine.has_event_with_switches(ev, &[]), "AudioEngine::has_event failed for {ev}");

            let wem = store.read_wem(&trace.sources[0]).expect("read_wem");
            let hdr = parse_wem_header(&wem).expect("parse_wem_header");
            let clip = decode_wem_to_pcm(&wem).expect("decode_wem_to_pcm");
            assert!(clip.frame_count() > 0, "{ev} decoded zero frames");
            assert!(clip.samples.iter().all(|s| s.is_finite()), "{ev} decoded non-finite sample");
            assert!(
                engine.play_event_with_switches(ev, &[], 0.6),
                "AudioEngine::play_event_with_switches failed for {ev}"
            );
            eprintln!(
                "  TITLECARD-OK {:<46} | bank={:<22} | fmt=0x{:04x} | {}Hz {}ch | frames={} | dur={}ms | peak={}",
                ev,
                trace.bank_name.as_deref().unwrap_or("-"),
                hdr.format_tag,
                clip.sample_rate,
                clip.channels,
                clip.frame_count(),
                ow_core::fmt::fmt_f(clip.duration_seconds() * 1_000.0, 1),
                ow_core::fmt::fmt_f(f64::from(clip.peak_amplitude()), 4),
            );
        }
    }
}

#[cfg(test)]
mod p5_13_audio_tests {
    use super::*;
    use crate::audio::cues::{
        BULLYMONG_ICE_BREAK_SFX, BULLYMONG_ROAR_SFX, EYE_RIP_STOLEN_SFX, EYE_RIP_VO_CLAPTRAP_BLIND,
        EYE_RIP_VO_CLAPTRAP_PANIC, PlayAudioBridge, PlayAudioCue, SWITCH_PM_FLESH,
        TITLECARD_FLAVORTEXT_SFX_KNUCKLE_DRAGGER, TITLECARD_SFX_KNUCKLE_DRAGGER, ZoneMusicTrack,
        cue_candidates, cue_switches,
    };
    use crate::pause_movie::HostUserOptions;
    use ow_assets::wwise::{SWITCH_PM_ICE, SWITCH_PM_METAL_SOLID, SWITCH_PM_SNOW, SWITCH_THIRD_PERSON};
    use std::fs;
    use std::path::PathBuf;

    struct P513TempDir(PathBuf);

    impl P513TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ow-host-p5-13-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for P513TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn synth_pcm16_wav_mono(samples_i16: &[i16]) -> Vec<u8> {
        let sample_rate = 48_000u32;
        let mut fmt_body = Vec::new();
        fmt_body.extend_from_slice(&WAVE_FORMAT_PCM.to_le_bytes());
        fmt_body.extend_from_slice(&1u16.to_le_bytes());
        fmt_body.extend_from_slice(&sample_rate.to_le_bytes());
        fmt_body.extend_from_slice(&(sample_rate * 2).to_le_bytes());
        fmt_body.extend_from_slice(&2u16.to_le_bytes());
        fmt_body.extend_from_slice(&16u16.to_le_bytes());

        let mut data_body = Vec::with_capacity(samples_i16.len() * 2);
        for &s in samples_i16 {
            data_body.extend_from_slice(&s.to_le_bytes());
        }

        let mut wave = Vec::new();
        wave.extend_from_slice(b"WAVE");
        wave.extend_from_slice(b"fmt ");
        wave.extend_from_slice(&(fmt_body.len() as u32).to_le_bytes());
        wave.extend_from_slice(&fmt_body);
        wave.extend_from_slice(b"data");
        wave.extend_from_slice(&(data_body.len() as u32).to_le_bytes());
        wave.extend_from_slice(&data_body);

        let mut riff = Vec::new();
        riff.extend_from_slice(b"RIFF");
        riff.extend_from_slice(&(wave.len() as u32).to_le_bytes());
        riff.extend_from_slice(&wave);
        riff
    }

    fn build_synth_pck(entries: &[(&str, &[i16])]) -> Vec<u8> {
        let bank_id = ow_assets::wwise::fnv1_32("Synth_P5_13_Audio_Bank");
        let chunk = |tag: &[u8; 4], payload: &[u8]| {
            let mut c = Vec::with_capacity(8 + payload.len());
            c.extend_from_slice(tag);
            c.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            c.extend_from_slice(payload);
            c
        };
        let mut bkhd = Vec::new();
        bkhd.extend_from_slice(&62u32.to_le_bytes());
        bkhd.extend_from_slice(&bank_id.to_le_bytes());
        let mut didx = Vec::new();
        let mut data = Vec::new();
        let mut hirc_bodies = Vec::new();
        let mut hirc_count = 0u32;
        for (idx, &(ev_name, pcm)) in entries.iter().enumerate() {
            let source_id = 41_000u32 + idx as u32;
            let sound_id = 141_000u32 + idx as u32;
            let action_id = 241_000u32 + idx as u32;
            let wav = synth_pcm16_wav_mono(pcm);
            let offset = data.len() as u32;
            data.extend_from_slice(&wav);
            didx.extend_from_slice(&source_id.to_le_bytes());
            didx.extend_from_slice(&offset.to_le_bytes());
            didx.extend_from_slice(&(wav.len() as u32).to_le_bytes());

            hirc_bodies.push(ow_assets::wwise::HIRC_SOUND);
            hirc_bodies.extend_from_slice(&16u32.to_le_bytes());
            hirc_bodies.extend_from_slice(&sound_id.to_le_bytes());
            hirc_bodies.extend_from_slice(&0x0001_0001u32.to_le_bytes());
            hirc_bodies.extend_from_slice(&0u32.to_le_bytes());
            hirc_bodies.extend_from_slice(&source_id.to_le_bytes());

            hirc_bodies.push(ow_assets::wwise::HIRC_ACTION);
            hirc_bodies.extend_from_slice(&17u32.to_le_bytes());
            hirc_bodies.extend_from_slice(&action_id.to_le_bytes());
            hirc_bodies.extend_from_slice(&ow_assets::wwise::HIRC_ACTION_PLAY.to_le_bytes());
            hirc_bodies.extend_from_slice(&sound_id.to_le_bytes());
            hirc_bodies.extend_from_slice(&[0, 0, 4]);
            hirc_bodies.extend_from_slice(&bank_id.to_le_bytes());

            hirc_bodies.push(ow_assets::wwise::HIRC_EVENT);
            hirc_bodies.extend_from_slice(&12u32.to_le_bytes());
            hirc_bodies.extend_from_slice(&ow_assets::wwise::fnv1_32(ev_name).to_le_bytes());
            hirc_bodies.extend_from_slice(&1u32.to_le_bytes());
            hirc_bodies.extend_from_slice(&action_id.to_le_bytes());
            hirc_count += 3;
        }
        let mut hirc = Vec::with_capacity(4 + hirc_bodies.len());
        hirc.extend_from_slice(&hirc_count.to_le_bytes());
        hirc.extend_from_slice(&hirc_bodies);
        let mut bnk = Vec::new();
        bnk.extend_from_slice(&chunk(b"BKHD", &bkhd));
        bnk.extend_from_slice(&chunk(b"DIDX", &didx));
        bnk.extend_from_slice(&chunk(b"DATA", &data));
        bnk.extend_from_slice(&chunk(b"HIRC", &hirc));

        let header_size = 20 + 4 + 24 + 4 + 4u32;
        let data_offset = 8 + header_size;
        let mut pck = Vec::new();
        pck.extend_from_slice(b"AKPK");
        pck.extend_from_slice(&header_size.to_le_bytes());
        pck.extend_from_slice(&1u32.to_le_bytes());
        pck.extend_from_slice(&4u32.to_le_bytes());
        pck.extend_from_slice(&24u32.to_le_bytes());
        pck.extend_from_slice(&4u32.to_le_bytes());
        pck.extend_from_slice(&4u32.to_le_bytes());
        pck.extend_from_slice(&0u32.to_le_bytes());
        pck.extend_from_slice(&1u32.to_le_bytes());
        pck.extend_from_slice(&bank_id.to_le_bytes());
        pck.extend_from_slice(&1u32.to_le_bytes());
        pck.extend_from_slice(&(bnk.len() as u32).to_le_bytes());
        pck.extend_from_slice(&data_offset.to_le_bytes());
        pck.extend_from_slice(&0u32.to_le_bytes());
        pck.extend_from_slice(&0u32.to_le_bytes());
        pck.extend_from_slice(&0u32.to_le_bytes());
        pck.extend_from_slice(&bnk);
        pck
    }

    #[test]
    fn p5_13_four_bus_independent_volume_mixing_matches_host_user_options() {
        // 1. Percentage & HostUserOptions conversion + NaN/Inf sanitization.
        let pct = AudioBusVolumes::from_percent(80, 50, 25, 120);
        assert!((pct.master - 0.80).abs() < 1e-6);
        assert!((pct.sfx - 0.50).abs() < 1e-6);
        assert!((pct.music - 0.25).abs() < 1e-6);
        assert!((pct.dialogue - 1.00).abs() < 1e-6);

        let dirty = AudioBusVolumes {
            master: f32::NAN,
            sfx: f32::INFINITY,
            music: -0.5,
            dialogue: 2.0,
        }
        .sanitized();
        assert_eq!(dirty, AudioBusVolumes { master: 0.0, sfx: 0.0, music: 0.0, dialogue: 1.0 });

        let opts = HostUserOptions {
            master_volume: 0.8,
            sfx_volume: 0.5,
            music_volume: 0.25,
            voice_volume: 0.75,
            ..HostUserOptions::default()
        };
        let from_opts = AudioBusVolumes::from_host_options(&opts);
        assert_eq!(
            from_opts,
            AudioBusVolumes { master: 0.8, sfx: 0.5, music: 0.25, dialogue: 0.75 }
        );

        // 2. Direct 4-bus isolation in AudioMixer (SFX / Music / Dialogue / Master).
        let dc_half = Arc::new(PcmClip {
            sample_rate: 48_000,
            channels: 2,
            samples: vec![0.5; 16],
        });
        let mut mixer = AudioMixer::new(48_000);

        // Mute SFX only -> Music and Dialogue stay audible!
        mixer.set_bus_volumes(AudioBusVolumes { master: 1.0, sfx: 0.0, music: 1.0, dialogue: 1.0 });
        mixer.push_oneshot_on_bus(Arc::clone(&dc_half), 1.0, 0.0, AudioBus::Sfx);
        let mut buf = [0.0f32; 4];
        mixer.mix_into_stereo(&mut buf);
        assert_eq!(buf[0], 0.0, "muted SFX bus must output silence");

        mixer.set_loop_on_bus(cues::ZONE_MUSIC_LOOP_TAG, Arc::clone(&dc_half), 1.0, 0.0, AudioBus::Music);
        mixer.mix_into_stereo(&mut buf);
        assert!((buf[0] - 0.5).abs() < 1e-4, "Music bus unaffected by SFX mute, got {:?}", buf[0]);

        // Mute Music only -> Music silences, SFX and Dialogue remain audible!
        mixer.stop_all();
        mixer.set_loop_on_bus(cues::ZONE_MUSIC_LOOP_TAG, Arc::clone(&dc_half), 1.0, 0.0, AudioBus::Music);
        mixer.set_bus_volumes(AudioBusVolumes { master: 1.0, sfx: 1.0, music: 0.0, dialogue: 1.0 });
        mixer.mix_into_stereo(&mut buf);
        assert_eq!(buf[0], 0.0, "muted Music bus must output silence");
        mixer.push_oneshot_on_bus(Arc::clone(&dc_half), 1.0, 0.0, AudioBus::Sfx);
        mixer.mix_into_stereo(&mut buf);
        assert!((buf[0] - 0.5).abs() < 1e-4, "SFX bus unaffected by Music mute, got {:?}", buf[0]);

        // Mute Dialogue only -> VoiceOverBus and Dialogue oneshots silence, SFX remains audible!
        mixer.stop_all();
        mixer.set_bus_volumes(AudioBusVolumes { master: 1.0, sfx: 1.0, music: 1.0, dialogue: 0.0 });
        mixer.set_voice_over(1, Arc::clone(&dc_half), 1.0);
        mixer.push_oneshot_on_bus(Arc::clone(&dc_half), 1.0, 0.0, AudioBus::Dialogue);
        mixer.mix_into_stereo(&mut buf);
        assert_eq!(buf[0], 0.0, "muted Dialogue bus must silence VO and dialogue oneshots");

        // Linear scaling with Master = 0.8, Dialogue = 0.5 -> 0.5 * 0.5 * 0.8 = 0.20!
        mixer.stop_all();
        mixer.set_bus_volumes(AudioBusVolumes { master: 0.8, sfx: 0.5, music: 0.25, dialogue: 0.5 });
        mixer.set_voice_over(2, Arc::clone(&dc_half), 1.0);
        mixer.mix_into_stereo(&mut buf);
        assert!((buf[0] - 0.20).abs() < 1e-3, "expected Master(0.8)*Dialogue(0.5)*0.5=0.20, got {:?}", buf[0]);

        // Master = 0.0 silences every bus immediately.
        mixer.stop_all();
        mixer.set_bus_volumes(AudioBusVolumes { master: 0.0, sfx: 1.0, music: 1.0, dialogue: 1.0 });
        mixer.push_oneshot_on_bus(Arc::clone(&dc_half), 1.0, 0.0, AudioBus::Sfx);
        mixer.set_loop_on_bus(cues::ZONE_MUSIC_LOOP_TAG, Arc::clone(&dc_half), 1.0, 0.0, AudioBus::Music);
        mixer.set_voice_over(3, Arc::clone(&dc_half), 1.0);
        mixer.mix_into_stereo(&mut buf);
        assert_eq!(buf[0], 0.0, "Master = 0.0 must silence all buses");

        // 3. PlayAudioBridge::apply_user_options wires all 4 buses cleanly without double-scaling Music!
        let dir = P513TempDir::new("four-bus-bridge");
        let pck = build_synth_pck(&[
            ("Play_Music_Act1_Glacial", &[16_384, 16_384, 16_384, 16_384]),
            ("Play_Obj_BullyMong_Pile_Open", &[16_384, 16_384, 16_384, 16_384]),
            ("Play_VOCT_Claptrap_Quest_New", &[16_384, 16_384, 16_384, 16_384]),
        ]);
        fs::write(dir.0.join("Audio_Banks.pck"), &pck).unwrap();

        let mut bridge = PlayAudioBridge::new_headless(Some(&dir.0), 48_000, "Glacial_P");
        bridge.apply_user_options(&opts);
        assert_eq!(bridge.bus_volumes(), from_opts);

        // Start Glacial music at full crossfade (1.0): expected linear sample = 0.5 * cue_default_gain * music(0.25) * master(0.8).
        bridge.set_zone_music(ZoneMusicTrack::Glacial);
        bridge.update_zone_music(2.0);
        let expected_music = 0.5 * cues::cue_default_gain(PlayAudioCue::GlacialMusic) * 0.25 * 0.8;
        bridge.engine().mixer().lock().unwrap().mix_into_stereo(&mut buf);
        assert!(
            (buf[0] - expected_music).abs() < 1e-3,
            "expected linearly scaled music {:?} (no double-scaling), got {:?}",
            expected_music,
            buf[0]
        );

        // NPC voice cue routes through Dialogue bus (voice_volume = 0.0 silences it even when sfx_volume = 1.0).
        bridge.engine().mixer().lock().unwrap().stop_all();
        bridge.apply_user_options(&HostUserOptions {
            master_volume: 1.0,
            sfx_volume: 1.0,
            music_volume: 0.0,
            voice_volume: 0.0,
            ..HostUserOptions::default()
        });
        assert!(bridge.trigger(PlayAudioCue::NpcVoiceClaptrap));
        bridge.engine().mixer().lock().unwrap().mix_into_stereo(&mut buf);
        assert_eq!(buf[0], 0.0, "NpcVoice cue must respect Dialogue bus mute independently of SFX");
    }

    #[test]
    fn p5_13_async_per_frame_submission_cap_cinematic_priority_and_fast_cache_hit() {
        let dir = P513TempDir::new("per-frame-cap");
        let events: Vec<(&str, &[i16])> = vec![
            ("Play_P513_Sfx_01", &[12_000, -12_000]),
            ("Play_P513_Sfx_02", &[12_000, -12_000]),
            ("Play_P513_Sfx_03", &[12_000, -12_000]),
            ("Play_P513_Sfx_04", &[12_000, -12_000]),
            ("Play_P513_Sfx_05", &[12_000, -12_000]),
            ("Play_P513_Sfx_06", &[12_000, -12_000]),
            ("Play_P513_Sfx_07", &[12_000, -12_000]),
            ("Play_P513_Sfx_08", &[12_000, -12_000]),
            ("Play_Cin_Claptrap_Eye_Stolen", &[22_000, -22_000, 22_000, -22_000]),
        ];
        fs::write(dir.0.join("Audio_Banks.pck"), build_synth_pck(&events)).unwrap();

        let mut engine = AudioEngine::new_headless(Some(&dir.0), 48_000).with_async_decode(true);
        assert_eq!(engine.max_decode_submissions_per_frame(), MAX_DECODE_SUBMISSIONS_PER_FRAME);
        engine.set_max_decode_submissions_per_frame(3);

        // Burst of 8 cold SFX triggers in a single frame: only 3 submitted immediately, 5 deferred without blocking!
        for i in 1..=8 {
            let name = format!("Ak_Play_P513_Sfx_{i:02}");
            assert!(engine.play_event(&name, 0.7));
        }
        assert_eq!(engine.frame_decode_submissions(), 3);
        assert_eq!(engine.deferred_decode_count(), 5);

        // 2D cinematic Eye-Rip event gets high priority even after the per-frame SFX cap is hit!
        assert!(engine.play_event(EYE_RIP_STOLEN_SFX, 0.9));
        assert_eq!(engine.frame_decode_submissions(), 4);
        assert_eq!(engine.deferred_decode_count(), 5);

        // Draining flushes all deferred + in-flight jobs cleanly and populates all 9 clips.
        let drained = engine.drain_async_decodes();
        assert_eq!(drained, 9, "expected all 9 clips decoded after drain, got {drained:?}");
        assert_eq!(engine.cached_clip_count(), 9);
        assert_eq!(engine.deferred_decode_count(), 0);
        assert_eq!(engine.pending_async_decode_count(), 0);

        // Measure 200 back-to-back cache hits on hot Eye-Rip & SFX events -> average strictly < 50 us!
        engine.mixer().lock().unwrap().stop_all();
        let t0 = Instant::now();
        for _ in 0..200 {
            assert!(engine.play_event(EYE_RIP_STOLEN_SFX, 0.8));
        }
        let elapsed_us = t0.elapsed().as_micros();
        let avg_us = (elapsed_us as f64) / 200.0;
        assert_eq!(engine.pending_async_decode_count(), 0);
        assert!(
            avg_us < 50.0,
            "expected < 50 us average cache-hit latency, got {:?} us (total {elapsed_us:?} us / 200)",
            avg_us
        );
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_verifies_glacial_eye_rip_loot_and_combat_wwise_cues() {
        let root = std::env::var_os("OPENWILLOW_BL2")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        let cooked = ow_core::install::cooked_or_join(&root).expect("BL2 CookedPCConsole");
        assert!(cooked.is_dir(), "BL2 CookedPCConsole not found at {}", cooked.display());

        let store = WwiseAudioStore::open(&cooked).expect("open BL2 WwiseAudioStore");
        let vo_catalog = WwiseVoCatalog::discover(&cooked, None);

        // 1. Verify every P5-13 cue (Eye-Rip, Bullymong, KD intro, loot/ice-pile/Eridium/XP/ECHO/FastTravel,
        //    shield hit, flesh/metal/snow/ice bullet impacts, FFYL heartbeat) resolves & decodes to finite PCM!
        eprintln!(
            "\n{:<26} | {:<46} | {:<22} | {:>4} | {:>10} | {:>8} | {:>6}",
            "P5-13 CUE", "SELECTED AKEVENT", "BANK", "SRCS", "RATE/CH", "DUR(ms)", "PEAK"
        );
        eprintln!("{}", "-".repeat(140));

        let mut verified_p513 = 0usize;
        for &cue in PlayAudioCue::ALL_P5_13 {
            let switches = cue_switches(cue);
            let mut resolved = None;
            for &cand in cue_candidates(cue) {
                if let Some(trace) = store.resolve_event_trace_with_switches(cand, switches)
                    && !trace.sources.is_empty()
                {
                    resolved = Some((cand, trace));
                    break;
                }
            }
            let (winning, trace) = resolved
                .unwrap_or_else(|| panic!("P5-13 cue {:?} failed to resolve any candidate in local BL2", cue));
            for ms in &trace.matched_switches {
                assert_ne!(
                    ms.matched_switch,
                    Some(SWITCH_THIRD_PERSON),
                    "cue {:?} ({winning}) must not hit ThirdPerson",
                    cue
                );
            }
            // Verify surface bullet impacts select their exact Ground_Textures SwitchCntr branch!
            let expected_sw = match cue {
                PlayAudioCue::BulletImpactFlesh => Some(SWITCH_PM_FLESH),
                PlayAudioCue::BulletImpactMetal => Some(SWITCH_PM_METAL_SOLID),
                PlayAudioCue::BulletImpactSnow => Some(SWITCH_PM_SNOW),
                PlayAudioCue::BulletImpactIce => Some(SWITCH_PM_ICE),
                _ => None,
            };
            if let Some(req_sw) = expected_sw {
                assert!(
                    trace.matched_switches.iter().any(|ms| ms.matched_switch == Some(req_sw)),
                    "cue {:?} ({winning}) did not match expected Ground_Textures switch 0x{req_sw:08x}",
                    cue
                );
            }

            let wem = store.read_wem(&trace.sources[0]).expect("read_wem");
            let clip = decode_wem_to_pcm(&wem).expect("decode_wem_to_pcm");
            let peak = clip.peak_amplitude();
            assert!(clip.frame_count() > 0, "{winning} decoded zero frames");
            assert!(clip.samples.iter().all(|s| s.is_finite()), "{winning} decoded non-finite PCM");
            assert!(peak > 0.005 && peak <= 2.5, "unexpected peak {:?} for {winning}", peak);

            eprintln!(
                "{:<26} | {:<46} | {:<22} | {:>4} | {:>5}Hz {}c | {:>8} | {:>6}",
                cue.label(),
                winning,
                trace.bank_name.as_deref().unwrap_or("-"),
                trace.sources.len(),
                clip.sample_rate,
                clip.channels,
                ow_core::fmt::fmt_f(clip.duration_seconds() * 1_000.0, 1),
                ow_core::fmt::fmt_f(f64::from(peak), 4),
            );
            verified_p513 += 1;
        }
        assert_eq!(verified_p513, PlayAudioCue::ALL_P5_13.len());

        // 2. Verify Eye-Rip Claptrap VO lines & upgraded UI/weapon handling events decode cleanly!
        for vo_ev in [EYE_RIP_VO_CLAPTRAP_PANIC, EYE_RIP_VO_CLAPTRAP_BLIND] {
            let sources = vo_catalog.resolve_event_sources(vo_ev);
            assert!(!sources.is_empty(), "Eye-Rip VO {vo_ev} resolved 0 sources in localized VO catalog");
            let wem = vo_catalog.read_wem_source(&sources[0]).expect("read Eye-Rip VO .wem");
            let clip = decode_wem_to_pcm(&wem).expect("decode Eye-Rip VO .wem");
            assert!(clip.frame_count() > 0 && clip.peak_amplitude() > 0.005);
            eprintln!(
                "  EYE-RIP-VO-OK {:<44} | {}Hz {}c | dur={} ms | peak={}",
                vo_ev,
                clip.sample_rate,
                clip.channels,
                ow_core::fmt::fmt_f(clip.duration_seconds() * 1_000.0, 1),
                ow_core::fmt::fmt_f(f64::from(clip.peak_amplitude()), 4),
            );
        }

        for extra_ev in [
            "Ak_Play_UI_Inventory_Equip",
            "Ak_Play_UI_Inventory_Drop_Item",
            "Ak_Play_Fol_Player_Weapon_Down",
            "Ak_Play_Wep_Pistol_Dahl_Action",
            "Ak_Play_Wep_SMG_Dahl_Reload_Cock",
            "Ak_Play_Wep_Rifle_Dahl_Reload_Hammerback",
            "Ak_Play_Wep_Shotgun_Hyperion_Reload_Cock_Back",
            "Ak_Play_Wep_Sniper_Jakobs_Reload_Hammer",
            TITLECARD_SFX_KNUCKLE_DRAGGER,
            TITLECARD_FLAVORTEXT_SFX_KNUCKLE_DRAGGER,
        ] {
            let trace = store
                .resolve_event_trace_with_switches(extra_ev, &[])
                .unwrap_or_else(|| panic!("extra event {extra_ev} failed to resolve"));
            let wem = store.read_wem(&trace.sources[0]).expect("read_wem");
            let clip = decode_wem_to_pcm(&wem).expect("decode_wem_to_pcm");
            assert!(clip.frame_count() > 0 && clip.samples.iter().all(|s| s.is_finite()));
        }

        // 3. Verify non-blocking Glacial background prewarm + < 50 us cache hits on Eye-Rip, loot, and level-up!
        let mut glacial_bridge =
            PlayAudioBridge::new_headless_async(Some(&cooked), DEFAULT_HEADLESS_SAMPLE_RATE, "Glacial_P");
        let spawn_t0 = Instant::now();
        assert!(
            glacial_bridge.start_background_prewarm(),
            "start_background_prewarm should launch background worker for Glacial_P"
        );
        let spawn_ms = spawn_t0.elapsed().as_secs_f64() * 1_000.0;
        assert!(
            spawn_ms < 50.0,
            "start_background_prewarm must not block main thread, took {:?} ms",
            spawn_ms
        );
        let prewarmed = glacial_bridge.drain_background_prewarm();
        assert!(
            prewarmed >= 40,
            "expected >= 40 prewarmed Glacial/Eye-Rip/loot/combat clips, got {prewarmed:?}"
        );
        eprintln!(
            "  GLACIAL-BG-PREWARM-OK | spawn={} ms | prewarmed_clips={} | cached_clips={} | resolved_cues={}",
            ow_core::fmt::fmt_f(spawn_ms, 2),
            prewarmed,
            glacial_bridge.engine().cached_clip_count(),
            glacial_bridge.stats().resolved_cues,
        );

        let hot_events = [
            EYE_RIP_STOLEN_SFX,
            TITLECARD_SFX_KNUCKLE_DRAGGER,
            BULLYMONG_ROAR_SFX,
            BULLYMONG_ICE_BREAK_SFX,
            "Ak_Play_Obj_BullyMong_Pile_Open",
            "Ak_Play_Metal_Crate_Open",
            "Ak_Play_UI_Alert_Level_Up",
        ];
        for ev in hot_events {
            // Prime event_layers_cache for &[SWITCH_FIRST_PERSON], then measure 100 repeated cache hits.
            assert!(glacial_bridge.engine_mut().play_event(ev, 0.7));
            let t0 = Instant::now();
            for _ in 0..100 {
                assert!(glacial_bridge.engine_mut().play_event(ev, 0.7));
            }
            let avg_us = (t0.elapsed().as_micros() as f64) / 100.0;
            assert_eq!(
                glacial_bridge.engine().pending_async_decode_count(),
                0,
                "prewarmed event {ev} should hit cache with 0 pending async decodes"
            );
            assert!(
                avg_us < 50.0,
                "expected < 50 us prewarmed cache hit for {ev}, got {:?} us",
                avg_us
            );
            eprintln!(
                "  CACHE-HIT-OK {:<44} | avg={} us/trigger",
                ev,
                ow_core::fmt::fmt_f(avg_us, 2),
            );
        }
        eprintln!(
            "P5-13 REAL BL2 GLACIAL EYE-RIP, LOOT & COMBAT WWISE VERIFICATION: {verified_p513}/{} CUES PASSED",
            PlayAudioCue::ALL_P5_13.len()
        );
    }

    #[test]
    fn explicit_dialog_event_never_falls_back_to_random_banter_sync_and_async() {
        static NEXT_DIR_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let seq = NEXT_DIR_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "ow-host-phase1a-no-banter-{}-{seq}-{nanos}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let cooked = dir.join("WillowGame").join("CookedPCConsole");
        fs::create_dir_all(&cooked).unwrap();

        // Populate ONLY generic Claptrap banter (`Play_VOCT_Claptrap_Quest_New`) plus one real
        // story event stored under `_live_`.
        let banter_pcm: Vec<i16> = (0..4_800).map(|i| if (i / 12) % 2 == 0 { 9_000 } else { -9_000 }).collect();
        let story_pcm: Vec<i16> = (0..9_600).map(|i| if (i / 24) % 2 == 0 { 14_000 } else { -14_000 }).collect();
        let pck = build_synth_pck(&[
            ("Play_VOCT_Claptrap_Quest_New", &banter_pcm),
            ("Play_vo_ep2_pt1_07d_live_claptrap", &story_pcm),
        ]);
        fs::write(cooked.join("Audio_Banks.pck"), pck).unwrap();

        // 1. Synchronous decode: missing explicit event (and whitespace-only explicit event) for
        //    Claptrap MUST NOT play banter!
        let mut sync_engine = AudioEngine::new_headless(Some(&cooked), 48_000);
        let missing_req = DialogLineRequest {
            line_id: 1,
            speaker: "Claptrap".to_string(),
            subtitle_text: "Synthetic missing story line".to_string(),
            portrait_hint: Some("Claptrap".to_string()),
            wem_source_id: None,
            ak_event_id: None,
            event_name: Some("Ak_Play_VO_Ep2_Pt1_999_EchoX_Claptrap".to_string()),
            is_echo: false,
            priority: 90,
            fallback_duration_sec: 2.5,
            ..Default::default()
        };
        assert_eq!(sync_engine.enqueue_dialog(missing_req), DialogEnqueueOutcome::StartedImmediately);
        assert!(
            !sync_engine.active_dialog().expect("active").has_audio,
            "unresolvable explicit event_name must NEVER silently fall back to Claptrap banter (sync)"
        );

        let whitespace_req = DialogLineRequest {
            line_id: 11,
            speaker: "Claptrap".to_string(),
            subtitle_text: "Synthetic whitespace event".to_string(),
            portrait_hint: Some("Claptrap".to_string()),
            wem_source_id: None,
            ak_event_id: None,
            event_name: Some("   \t  ".to_string()),
            is_echo: false,
            priority: 92,
            fallback_duration_sec: 2.0,
            ..Default::default()
        };
        assert!(matches!(
            sync_engine.enqueue_dialog(whitespace_req),
            DialogEnqueueOutcome::Preempted { .. }
        ));
        assert!(
            !sync_engine.active_dialog().expect("active whitespace").has_audio,
            "whitespace-only explicit event_name must NEVER fall back to Claptrap banter"
        );

        // Missing explicit ak_event_id MUST NOT play banter either!
        let missing_id_req = DialogLineRequest {
            line_id: 2,
            speaker: "Claptrap".to_string(),
            subtitle_text: "Synthetic missing ShortId".to_string(),
            portrait_hint: Some("Claptrap".to_string()),
            wem_source_id: None,
            ak_event_id: Some(0xDEAD_BEEF),
            event_name: None,
            is_echo: false,
            priority: 95,
            fallback_duration_sec: 2.0,
            ..Default::default()
        };
        assert!(matches!(
            sync_engine.enqueue_dialog(missing_id_req),
            DialogEnqueueOutcome::Preempted { .. }
        ));
        assert!(
            !sync_engine.active_dialog().expect("active").has_audio,
            "unresolvable explicit ak_event_id must NEVER fall back to Claptrap banter"
        );

        // 2. Delivery-tag match (`_EchoX_` -> `_live_`) AND exact `ak_event_id` BOTH resolve real PCM!
        let delivery_req = DialogLineRequest {
            line_id: 3,
            speaker: "Claptrap".to_string(),
            subtitle_text: "Synthetic delivery tag line".to_string(),
            portrait_hint: Some("Claptrap".to_string()),
            wem_source_id: None,
            ak_event_id: None,
            event_name: Some("Ak_Play_VO_Ep2_Pt1_07d_EchoX_Claptrap".to_string()),
            is_echo: false,
            priority: 96,
            fallback_duration_sec: 2.0,
            ..Default::default()
        };
        let _ = sync_engine.enqueue_dialog(delivery_req);
        let active_delivery = sync_engine.active_dialog().expect("active delivery line");
        assert!(active_delivery.has_audio, "_EchoX_ must resolve to cooked _live_ event");
        assert!(
            (active_delivery.total_duration_sec - 0.20).abs() < 0.03,
            "expected 0.20s story clip (not 0.10s banter), got {}",
            active_delivery.total_duration_sec
        );

        let short_id = ow_assets::wwise::fnv1_32("Play_vo_ep2_pt1_07d_live_claptrap");
        let short_id_req = DialogLineRequest {
            line_id: 4,
            speaker: "Claptrap".to_string(),
            subtitle_text: "Synthetic ShortId line".to_string(),
            portrait_hint: Some("Claptrap".to_string()),
            wem_source_id: None,
            ak_event_id: Some(short_id),
            event_name: None,
            is_echo: false,
            priority: 97,
            fallback_duration_sec: 2.0,
            ..Default::default()
        };
        let _ = sync_engine.enqueue_dialog(short_id_req);
        let active_id = sync_engine.active_dialog().expect("active ShortId line");
        assert!(active_id.has_audio, "exact ak_event_id must resolve directly to real .wem clip");
        assert_eq!(active_id.ak_event_id, Some(short_id));
        assert!((active_id.total_duration_sec - 0.20).abs() < 0.03);

        // 3. `ak_event_id` cache hit via `vo_catalog` when `store` is `None` (e.g. DLC / localized
        //    VO archive discovered only by `WwiseVoCatalog`).
        let mut vo_only_engine = AudioEngine::new_headless(Some(&cooked), 48_000);
        vo_only_engine.store = None;
        let vo_id_req = DialogLineRequest {
            line_id: 20,
            speaker: "Claptrap".to_string(),
            subtitle_text: "Synthetic vo_catalog ShortId line".to_string(),
            portrait_hint: Some("Claptrap".to_string()),
            wem_source_id: None,
            ak_event_id: Some(short_id),
            event_name: None,
            is_echo: true,
            priority: 98,
            fallback_duration_sec: 2.0,
            ..Default::default()
        };
        assert_eq!(vo_only_engine.enqueue_dialog(vo_id_req.clone()), DialogEnqueueOutcome::StartedImmediately);
        assert!(vo_only_engine.active_dialog().expect("vo_only active").has_audio);
        assert!(
            vo_only_engine.try_cached_dialog_clip(&vo_id_req).is_some(),
            "ak_event_id decoded via vo_catalog must hit try_cached_dialog_clip on subsequent lookup"
        );

        // 4. Asynchronous decode worker: missing explicit event MUST NOT play banter, and
        //    deferred-queue eviction must clear `pending_dialog_lines` so `has_pending_dialog_audio()`
        //    never sticks `true`.
        let mut async_engine = AudioEngine::new_headless(Some(&cooked), 48_000).with_async_decode(true);
        let missing_async = DialogLineRequest {
            line_id: 10,
            speaker: "Claptrap".to_string(),
            subtitle_text: "Synthetic missing async line".to_string(),
            portrait_hint: Some("Claptrap".to_string()),
            wem_source_id: None,
            ak_event_id: None,
            event_name: Some("Ak_Play_VO_Ep2_Pt1_998_EchoX_Claptrap".to_string()),
            is_echo: false,
            priority: 90,
            fallback_duration_sec: 2.5,
            ..Default::default()
        };
        assert_eq!(async_engine.enqueue_dialog(missing_async), DialogEnqueueOutcome::StartedImmediately);
        let async_deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while async_engine.has_pending_dialog_audio() && std::time::Instant::now() < async_deadline {
            let _ = async_engine.tick_dialog(0.0);
            if !async_engine.has_pending_dialog_audio() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let _ = async_engine.tick_dialog(0.0);
        assert!(!async_engine.has_pending_dialog_audio());
        assert!(
            !async_engine.active_dialog().expect("active async").has_audio,
            "unresolvable explicit event_name must NEVER silently fall back to Claptrap banter (async)"
        );

        // Deferred decode eviction test: fill deferred queue with a DialogLine at the back, then
        // force eviction via high-priority insertion and confirm `pending_dialog_lines` clears.
        let victim_id = 777_001u64;
        async_engine.pending_dialog_lines.insert(victim_id);
        let dummy_job = || DecodeJob::Clip(WwiseSourceRef { bank_id: 1, source_id: 1, in_bank: true });
        for i in 0..MAX_DEFERRED_DECODE_JOBS.saturating_sub(1) {
            let _ = async_engine.enqueue_deferred_decode_job(
                DecodeKey::Clip(WwiseSourceRef { bank_id: 1, source_id: i as u32 + 10, in_bank: true }),
                dummy_job(),
                false,
            );
        }
        let _ = async_engine.enqueue_deferred_decode_job(
            DecodeKey::DialogLine(victim_id),
            DecodeJob::DialogLine {
                line_id: victim_id,
                wem_source_id: None,
                ak_event_id: None,
                event_name: None,
                speaker: "Synth".to_string(),
                is_echo: false,
                pick_counter: 0,
            },
            false,
        );
        assert!(async_engine.has_pending_dialog_audio());
        let _ = async_engine.enqueue_deferred_decode_job(
            DecodeKey::Clip(WwiseSourceRef { bank_id: 1, source_id: 999_999, in_bank: true }),
            dummy_job(),
            true,
        );
        assert!(
            !async_engine.pending_dialog_lines.contains(&victim_id),
            "evicting DecodeKey::DialogLine from deferred queue must clear pending_dialog_lines"
        );

        drop(vo_only_engine);
        drop(async_engine);
        drop(sync_engine);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn spatial_ambient_loop_manager_stops_silenced_active_voice_and_skips_failed_events() {
        let mut engine = AudioEngine::new_headless(None, 48_000);
        let mut mgr = SpatialAmbientLoopManager::new().with_max_active_emitters(1);
        mgr.push_emitter("Glacial_Audio", "Amb_Fail", [50.0, 0.0, 0.0], 1000.0, "Ak_Missing_Event");
        mgr.push_emitter("Glacial_Audio", "Amb_Ok", [200.0, 0.0, 0.0], 1000.0, "Ak_Playable_Event");

        // 1. Failed playback does NOT insert a dead slot into `mgr.active` and marks event failed,
        //    so subsequent `select_nearest_active` immediately promotes the playable emitter.
        let listener_near = SpatialAudioListener {
            eye: [0.0, 0.0, 0.0],
            forward: [1.0, 0.0, 0.0],
            right: [0.0, 1.0, 0.0],
        };
        assert_eq!(mgr.update(&listener_near, &mut engine, 0.1), 0);
        assert!(mgr.failed_events.contains("Ak_Missing_Event"));
        let next = mgr.select_nearest_active(listener_near.eye);
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].0, 1, "failed emitter must be excluded from top-N selection");

        // 2. Seed an active spatial loop voice in both `mgr.active` and `engine.mixer`, then move
        //    listener right to the outer boundary (`dist == radius_uu`) where `spatial_gain <= EPS`:
        //    `update` must stop and remove the silenced voice instead of leaving it pinned!
        let clip = Arc::new(PcmClip {
            sample_rate: 48_000,
            channels: 2,
            samples: vec![0.25_f32; 64],
        });
        engine
            .mixer()
            .lock()
            .unwrap()
            .set_loop_on_bus("ambient_3d:1", clip, 0.3, 0.0, AudioBus::Sfx);
        mgr.active.insert(
            1,
            ActiveSpatialAmbientVoice {
                tag: "ambient_3d:1".to_string(),
                event_name: "Ak_Playable_Event".to_string(),
                envelope: 1.0,
                last_gain: 0.3,
                last_pan: 0.0,
                started_in_engine: true,
            },
        );
        assert_eq!(engine.mixer().lock().unwrap().loop_voice_count(), 1);

        // Move listener to exact edge of radius (`dist = 1000.0 <= radius 1000.0`, `spatial_gain == 0.0`).
        let listener_edge = SpatialAudioListener {
            eye: [1200.0, 0.0, 0.0],
            forward: [1.0, 0.0, 0.0],
            right: [0.0, 1.0, 0.0],
        };
        assert_eq!(mgr.update(&listener_edge, &mut engine, 0.1), 0);
        assert!(mgr.active.is_empty(), "silenced voice must be removed from active map");
        assert_eq!(
            engine.mixer().lock().unwrap().loop_voice_count(),
            0,
            "silenced voice must be stopped in AudioMixer"
        );
    }

    #[test]
    fn fixed_allpass_is_unit_magnitude_across_impulse_dc_and_nyquist() {
        // 1. Unit impulse: peak <= 1.0 and Parseval energy == 1.0 (true unit-magnitude Schroeder allpass).
        let mut ap = FixedAllpass::<16>::new(5);
        let mut energy = 0.0_f64;
        let mut max_abs = 0.0_f32;
        for i in 0..256 {
            let x = if i == 0 { 1.0 } else { 0.0 };
            let y = ap.process(x);
            assert!(y.is_finite());
            max_abs = max_abs.max(y.abs());
            energy += f64::from(y) * f64::from(y);
        }
        assert!(
            max_abs <= 1.0,
            "Schroeder allpass impulse peak must stay <= 1.0, got {max_abs}"
        );
        assert!(
            (energy - 1.0).abs() < 1e-4,
            "Schroeder allpass impulse Parseval energy must equal 1.0, got {energy}"
        );

        // 2. Steady-state Nyquist alternating wave [+1, -1, +1, -1, ...] with odd delay length:
        //    must settle to exact unit magnitude (1.0), never Freeverb's 1.67x peak.
        let mut ap_nyq = FixedAllpass::<16>::new(5);
        let mut steady_max = 0.0_f32;
        for i in 0..512 {
            let x = if i % 2 == 0 { 1.0 } else { -1.0 };
            let y = ap_nyq.process(x);
            assert!(y.is_finite());
            if i >= 256 {
                steady_max = steady_max.max(y.abs());
            }
        }
        assert!(
            (steady_max - 1.0).abs() < 1e-3,
            "Schroeder allpass steady-state Nyquist magnitude must equal 1.0, got {steady_max}"
        );

        // 3. Steady-state DC [+1, +1, ...] must also settle to exact unit magnitude (1.0).
        let mut ap_dc = FixedAllpass::<16>::new(5);
        let mut last_dc = 0.0_f32;
        for _ in 0..512 {
            last_dc = ap_dc.process(1.0);
        }
        assert!(
            (last_dc - 1.0).abs() < 1e-3,
            "Schroeder allpass steady-state DC magnitude must equal 1.0, got {last_dc}"
        );
    }
}
