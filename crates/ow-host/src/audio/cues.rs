//! Verified Borderlands 2 Wwise event catalog and live-play audio cue router.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Lanes `A2` (`lane/a2-live-play-audio`), `F3`
//! (`lane/f3-accurate-wwise-audio-attribution`), `WA2`
//! (`lane/wa2-wwise-combat-shield-ffyl-and-spatial-audio`), `WD8`
//! (`lane/wd8-combat-surface-and-ambient-audio`), `WF3`
//! (`lane/wf3-wwise-zone-music-and-npc-voice`), `P3-AUDIO`
//! (`lane/p3-audio-glacial-snow-menumap-mix`), `W2-AUDIO-LOC` (`lane/w2-shelf-audio-and-localization`),
//! `WD-6` (`lane/wd-6-audio-spatial-music-v3`), and `P5-13` (`lane/p5-13-wwise-eyerip-loot-combat-audio`).
//! Decisions:
//! - `docs/decisions/2026-12/2026-12-08-14-live-play-audio-cues.md`
//! - `docs/decisions/2026-12/2026-12-08-19-accurate-wwise-switch-and-weapon-audio-attribution.md`
//!
//! Maps high-level gameplay cues ([`PlayAudioCue`]) and per-weapon `(WeaponFamily, WeaponManufacturerAudio, is_etech)`
//! profiles to real Borderlands 2 Wwise `AkEvent` names verified against the player's installed `.pck` banks and
//! `.wem` Vorbis decoders (`ow_assets::wwise::WwiseAudioStore` + [`crate::audio::decode_wem_to_pcm`]), passing
//! verified Wwise bank-v62 switch priorities (`FirstPerson` and active map `Ground_Textures` physical material)
//! and driving live audio playback from per-frame [`Snapshot`] diffs via [`PlayAudioBridge`].
//!
//! ## Verification status
//! - **Event identity, v62 `SwitchCntr` routing & decoding**: every primary, per-weapon, and fallback
//!   event name in [`weapon_fire_candidates`], [`weapon_reload_candidates`], [`weapon_reload_clip_out_candidates`],
//!   [`weapon_reload_clip_in_candidates`], [`weapon_equip_candidates`], `MenumapMusic` (`Ak_Play_Mus_MainMenu_100`),
//!   `CombatMusic` (`Ak_Play_Mus_Slaughter_*` / `Ak_Play_Mus_VoG_Chamber_Com_130`), `PhaselockLoop`
//!   (`Ak_Play_FX_Player_Phaselock_Loop`), `Ak_Play_Fs_Run`, and pre-WF3 entries of [`cue_candidates`] was scanned
//!   from installed BL2 `.upk` packages and verified to resolve in `WwiseAudioStore` (following Play-only `0x0403`
//!   actions and parsed v62 `SwitchCntr` branches) and decode to finite, non-silent PCM via `ww2ogg` (aoTuV 6.03
//!   codebooks) + `lewton`. Remaining WF3 interactive-music (`MusicSwitchCntr`), NPC voice, and scope-zoom stand-ins
//!   remain **UNVERIFIED** against running-game behaviour.
//! - **Host stand-ins (UNVERIFIED in the running game)**:
//!   - Relative per-cue mix gains ([`cue_default_gain`]) are tasteful host stand-ins (BL2's Wwise bus hierarchy,
//!     attenuation curves, RTPCs, and voice ducking are not modelled here).
//!   - Footstep `BobTime` cadence uses the native formula `floor(BobTime * 9 / pi + pi / 2)` with `GroundSpeed = 440`
//!     and `min_horiz_speed = 10 uu/s` (`docs/verification/NATIVE_PLAYER_MOVEMENT.md:276-279`); sprint floor speed
//!     calibration ([`FOOTSTEP_SPRINT_SPEED_UU`] = `600 uu/s`, `~0.278 s` stride), grounded threshold
//!     ([`GROUNDED_MAX_VZ_UU`] = `40 uu/s`), and jump threshold are host stand-ins (**UNVERIFIED**).
//!   - Landing thud threshold [`FALL_MIN_SPEED_UU`] = `300 uu/s` matches `BodyClass_Siren.LandedMinVel`
//!     (`docs/verification/NATIVE_PLAYER_MOVEMENT.md:70,253`; **UNVERIFIED** in running game).
//!   - Movement cues (`Footstep`, `Jump`, `Land`, sprint `Ak_Play_Fs_Run`) route through the active map's
//!     [`FootstepSurface`] (`PM_Snow`, `PM_Metal_Solid`, `PM_Dirt`, `PM_Concrete`); dynamic per-triangle
//!     `PhysicalMaterial` raycast switching is not yet wired (**UNVERIFIED**).
//!   - Reload notify scheduling uses `Reload_Maliwan` (`0.371 s` / `1.306 s`) and `Reload_Maliwan_Fast`
//!     (`0.209 s` / `0.677 s`) `AnimNotify_AkEvent` offsets (`docs/verification/SLICE_AUDIO_CHAIN.md:115-116`)
//!     scaled by reload duration; applying these offsets across all weapon families is a host stand-in (**UNVERIFIED**).
//!   - E-Tech weapon detection from `LoadoutHudView` (`title`/`weapon_type`/`rarity_name`) is a clean-room host
//!     heuristic until live weapon-part barrel audio properties are read directly (**UNVERIFIED**).
//!   - Random-container variation selection uses [`AudioEngine`]'s deterministic round-robin (**UNVERIFIED**).
//!   - Zone music crossfade duration ([`ZoneMusicController`]), Sanctuary NPC voice cues (`NpcVoice*`), scope zoom
//!     cues (`ScopeZoomIn`, `ScopeZoomOut`), and [`NpcVoiceDirector`] per-NPC cooldown / single-voice overlap timing
//!     are clean-room host stand-ins (**UNVERIFIED** until confirmed in the running game).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole};
use ow_assets::wwise::{
    SWITCH_FIRST_PERSON, SWITCH_PM_CONCRETE, SWITCH_PM_DIRT, SWITCH_PM_ICE, SWITCH_PM_METAL_SOLID,
    SWITCH_PM_SNOW, SWITCH_PM_WATER, SWITCH_PM_WOOD, WwiseSourceRef,
};
use ow_core::num::{cos_f64, sin_f64, sqrt_f64, trunc_i32_f64};

use crate::anim::arms::ArmsAction;
pub use crate::audio::{
    classify_footstep_surface, is_cinematic_2d_event_name, try_classify_footstep_surface,
};
use crate::audio::{
    AsyncDecodeResult, AudioBus, AudioBusVolumes, AudioEngine, DEFAULT_SPATIAL_INNER_RADIUS_UU,
    DEFAULT_SPATIAL_REF_DISTANCE_UU, FootstepSurface, PcmClip, SpatialAudioListener, VoicePriority,
    compute_spatial_3d, compute_spatial_gain_pan, decode_clip_from_sources,
    footstep_cue_for_surface, footstep_surface_for_map,
};
use crate::doors::DoorAudioCue;
use crate::down::DownPhase;
use crate::loadout::WeaponFamily;
use crate::sim::{LoadoutHudView, Snapshot, WorldAudioCue};
use crate::story_actors::StoryActorDrawInstance;

/// Tail padding (seconds) appended to a decoded Wwise dialogue clip duration so subtitles remain
/// legible for a brief beat after speech concludes (**UNVERIFIED** host calibration).
pub const SUBTITLE_CLIP_TAIL_PAD_SEC: f32 = 0.35;

/// Minimum and maximum clamped subtitle durations (seconds) when driven by a real decoded Wwise
/// dialogue clip (**UNVERIFIED** host calibration).
pub const SUBTITLE_CLIP_MIN_SEC: f32 = 1.2;
pub const SUBTITLE_CLIP_MAX_SEC: f32 = 22.0;

/// Computes the display duration (seconds) for a dialogue subtitle line:
/// - When `clip_duration_sec` is `Some(d)` (`d.is_finite() && d > 0.0`, computed directly from a
///   decoded Wwise PCM clip's sample count / sample rate), returns `(d + 0.35).clamp(1.2, 22.0)`.
/// - When `clip_duration_sec` is unavailable (headless or missing audio), computes reading-rate
///   duration `(1.4 + line.trim().len() as f32 / 15.0).clamp(2.2, 12.0)` instead of a flat `4.0 s`.
pub fn subtitle_duration_for_dialog_line(line: &str, clip_duration_sec: Option<f32>) -> f32 {
    if let Some(d) = clip_duration_sec
        && d.is_finite()
        && d > 0.0
    {
        return (d + SUBTITLE_CLIP_TAIL_PAD_SEC).clamp(SUBTITLE_CLIP_MIN_SEC, SUBTITLE_CLIP_MAX_SEC);
    }
    (1.4 + line.trim().len() as f32 / 15.0).clamp(2.2, 12.0)
}

/// Named looping voice tag used for Sanctuary's ambient bed inside [`crate::audio::AudioMixer`].
pub const SANCTUARY_AMBIENCE_LOOP_TAG: &str = "sanctuary_ambience";

/// Named looping voice tag used for zone music playback inside [`crate::audio::AudioMixer`] (**UNVERIFIED**).
pub const ZONE_MUSIC_LOOP_TAG: &str = "zone_music";

/// Named looping voice tag used for Maya's sustained Phaselock orb loop (`Ak_Play_FX_Player_Phaselock_Loop`,
/// observed live in `docs/verification/SLICE_AUDIO_LIVE.md:15`).
pub const PHASELOCK_LOOP_TAG: &str = "phaselock_loop";

/// Default linear crossfade duration (seconds) for [`ZoneMusicController`] (**UNVERIFIED** host stand-in).
pub const DEFAULT_ZONE_MUSIC_CROSSFADE_SECONDS: f32 = 1.5;

/// Hold duration (seconds) after boss defeat or combat activity ends before [`PlayAudioCue::CombatMusic`]
/// fades smoothly back to exploration ambience (**UNVERIFIED** host tuning).
pub const COMBAT_MUSIC_COOLDOWN_SEC: f32 = 6.0;

/// Default per-NPC cooldown interval (seconds) for [`NpcVoiceDirector`] (**UNVERIFIED** host stand-in).
pub const DEFAULT_NPC_VOICE_COOLDOWN_SECONDS: f64 = 12.0;

/// Default single-voice non-overlapping guard duration (seconds) for [`NpcVoiceDirector`] (**UNVERIFIED** host stand-in).
pub const DEFAULT_NPC_VOICE_DURATION_SECONDS: f64 = 4.0;

/// Maximum audible range (Unreal Units) for spatialized NPC voice lines (**UNVERIFIED** host stand-in).
pub const NPC_VOICE_MAX_DISTANCE_UU: f32 = 2_400.0;

/// Nominal run footstep stride interval in seconds at `440 uu/s` (`pi / 9.0 ~= 0.349 s`, matching
/// `floor(BobTime * 9 / pi + pi / 2)` in `docs/verification/NATIVE_PLAYER_MOVEMENT.md:276-279`; **UNVERIFIED** in game).
pub const FOOTSTEP_STRIDE_SECONDS: f32 = 0.349;

/// Nominal sprint footstep stride interval in seconds (`~0.278 s`, **UNVERIFIED** host calibration).
pub const SPRINT_FOOTSTEP_STRIDE_SECONDS: f32 = 0.278;

/// Reference ground speed (uu/s) used in `BobTime` rate calculation (`Default__WillowPawn.GroundSpeed = 440.0`,
/// `docs/verification/NATIVE_PLAYER_MOVEMENT.md:51,56`).
pub const FOOTSTEP_GROUND_SPEED_UU: f64 = 440.0;

/// Sprint speed floor (uu/s) used for `BobTime` cadence while `snap.player_sprinting` is active (`~0.278 s` stride;
/// cooked Maya sprint is `594 uu/s` -> `0.280 s`, **UNVERIFIED** host calibration).
pub const FOOTSTEP_SPRINT_SPEED_UU: f64 = 600.0;

/// Minimum horizontal ground speed (uu/s) before footsteps cadence triggers (`10.0 uu/s` in
/// `docs/verification/NATIVE_PLAYER_MOVEMENT.md:279`).
pub const FOOTSTEP_MIN_HORIZ_SPEED_UU: f64 = 10.0;

/// Maximum absolute vertical speed (uu/s) treated as roughly grounded (**UNVERIFIED** host stand-in).
pub const GROUNDED_MAX_VZ_UU: f64 = 40.0;

/// Upward vertical velocity threshold (uu/s) that triggers a jump audio cue (**UNVERIFIED** host stand-in).
pub const JUMP_MIN_VZ_UU: f64 = 140.0;

/// Downward vertical velocity threshold (uu/s) that arms a landing thud on touchdown
/// (`BodyClass_Siren.LandedMinVel = 300.0 uu/s`, `docs/verification/NATIVE_PLAYER_MOVEMENT.md:70,253`).
pub const FALL_MIN_SPEED_UU: f64 = 300.0;

/// Initial integer phase `floor(0 * 9 / pi + pi / 2) = 1` for `BobTime` footstep detection.
const INITIAL_BOB_STEP: i32 = 1;

/// `Reload_Maliwan` clip-out `AnimNotify_AkEvent` offset (seconds; `docs/verification/SLICE_AUDIO_CHAIN.md:115`).
pub const RELOAD_NOTIFY_CLIP_OUT_SEC: f32 = 0.371;

/// `Reload_Maliwan` clip-in `AnimNotify_AkEvent` offset (seconds; `docs/verification/SLICE_AUDIO_CHAIN.md:116`).
pub const RELOAD_NOTIFY_CLIP_IN_SEC: f32 = 1.306;

/// `Reload_Maliwan_Fast` clip-out `AnimNotify_AkEvent` offset (seconds; `docs/verification/SLICE_AUDIO_CHAIN.md:115`).
pub const RELOAD_NOTIFY_FAST_CLIP_OUT_SEC: f32 = 0.209;

/// `Reload_Maliwan_Fast` clip-in `AnimNotify_AkEvent` offset (seconds; `docs/verification/SLICE_AUDIO_CHAIN.md:116`).
pub const RELOAD_NOTIFY_FAST_CLIP_IN_SEC: f32 = 0.677;

/// Nominal reference duration (seconds) for standard reload notify scaling (**UNVERIFIED** host stand-in).
pub const RELOAD_NOTIFY_BASE_DURATION_SEC: f32 = 2.0;

/// Nominal reference duration (seconds) for fast reload notify scaling (**UNVERIFIED** host stand-in).
pub const RELOAD_NOTIFY_FAST_BASE_DURATION_SEC: f32 = 1.1;

/// Reload duration threshold (seconds) at or below which fast-reload notify offsets are selected
/// (**UNVERIFIED** host stand-in).
pub const RELOAD_NOTIFY_FAST_THRESHOLD_SEC: f32 = 1.25;

/// Verified sprint footstep Wwise event (`SFX=True`, `WillowGame_SFX` in `Audio_Banks.pck`).
pub const SPRINT_FOOTSTEP_EVENT: &str = "Ak_Play_Fs_Run";

/// Verified BL2 Wwise bullet-impact physical material switch IDs under `Ground_Textures` (`0x2114eb9f`),
/// observed directly in `WillowGame_SFX` (`Play_Imp_Bullets` `SwitchCntr` `145912706`; checked via `fnv1_32`).
pub const SWITCH_PM_FLESH: u32 = 0xaaba_ff37;
pub const SWITCH_PM_ARMOR: u32 = 0x49a5_add4;
pub const SWITCH_PM_SHIELD: u32 = 0xeace_1d48;

/// Verified Glacial Eye-Rip ambush & Knuckle Dragger Wwise events confirmed in `Glacial_Dynamic.upk`
/// (`InterpData_11`, `InterpData_1`, `Anim_Glacial`, `Anim_Claptrap`), `Glacial_P_SFX` (`Audio_Banks.pck` /
/// `Audio_Streaming.pck`), `English(US)/Audio_Banks.pck` (`Glacial_P_Voice` / `Startup_Voice`), and live
/// `glacial_story_truth.json` (`kd_audio_events`: `Ake_Mon_Bullymong.Ak_Play_Mon_BMong_Rock_Impact`).
/// Exact live-game mixing/ducking balances remain **UNVERIFIED**.
pub const EYE_RIP_STOLEN_SFX: &str = "Ak_Play_Cin_Claptrap_Eye_Stolen";
pub const EYE_RIP_VO_CLAPTRAP_PANIC: &str = "Ak_Play_VO_Ep17_Pt1_09g_EchoX_Claptrap_01";
pub const EYE_RIP_VO_CLAPTRAP_BLIND: &str = "Ak_Play_VO_Ep2_Pt1_16_live_Claptrap";
pub const BULLYMONG_ICE_BREAK_SFX: &str = "Ak_Play_Seq_Ep01_Bullymong_Ice_Break";
pub const BULLYMONG_ROAR_SFX: &str = "Ak_Play_Mon_BMong_Vox_Roar";
pub const BULLYMONG_GROUND_POUND_SFX: &str = "Ak_Play_Mon_BMong_Ground_Pound";
pub const BULLYMONG_ROCK_IMPACT_SFX: &str = "Ak_Play_Mon_BMong_Rock_Impact";

/// Bank-verified Wwise boss/character intro titlecard stings (`Glacial_P_SFX` / `SouthernShelf_P_SFX`
/// in `Audio_Banks.pck`, streaming from `Audio_Streaming.pck`; `SouthernShelf_Dynamic.upk`).
pub const TITLECARD_SFX_KNUCKLE_DRAGGER: &str = "Ak_Play_Cin_Titlecard_Knuckledragger";
pub const TITLECARD_FLAVORTEXT_SFX_KNUCKLE_DRAGGER: &str = "Ak_Play_Cin_Titlecard_Knuckledragger_FLAVORTEXT";
pub const TITLECARD_SFX_HAMMERLOCK: &str = "Ak_Play_Cin_Titlecard_Hammerlock";
pub const TITLECARD_FLAVORTEXT_SFX_HAMMERLOCK: &str = "Ak_Play_Cin_Titlecard_Hammerlock_FLAVORTEXT";
pub const TITLECARD_SFX_BOOM_BEWM: &str = "Ak_Play_Cin_Titlecard_BoomBoom";
pub const TITLECARD_FLAVORTEXT_SFX_BOOM_BEWM: &str = "Ak_Play_Cin_Titlecard_BoomBoom_FLAVORTEXT";
pub const TITLECARD_SFX_FLYNT: &str = "Ak_Play_Cin_Titlecard_Flynt";
pub const TITLECARD_FLAVORTEXT_SFX_FLYNT: &str = "Ak_Play_Cin_Titlecard_Flynt_FLAVORTEXT";

/// Bank-verified Chapter 2 Southern Shelf story & boss sequence SFX (`SouthernShelf_P_SFX` in `Audio_Banks.pck`).
pub const HAMMERLOCK_EYE_FIX_SFX: &str = "Ak_Play_Seq_Ep02_Hammerlock_Eye_Fix";
pub const BOOM_BEWM_CANNON_FIRE_SFX: &str = "Ak_Play_Seq_Ep02_Boom_Boom_Cannon_Fire";

/// Maps a Chapter 1 / Chapter 2 boss or character intro key to its bank-verified `(main_sting, flavortext_sting)`
/// Wwise `AkEvent` pair (`SouthernShelf_Dynamic.upk` / `Glacial_Dynamic.upk` -> `Audio_Banks.pck`).
pub fn titlecard_sfx_events(boss_key: &str) -> Option<(&'static str, &'static str)> {
    let lower = boss_key.trim().to_ascii_lowercase();
    let compact = lower.replace(['_', '-', ' '], "");
    match compact.as_str() {
        "knuckledragger" => Some((TITLECARD_SFX_KNUCKLE_DRAGGER, TITLECARD_FLAVORTEXT_SFX_KNUCKLE_DRAGGER)),
        "sirhammerlock" | "hammerlock" => Some((TITLECARD_SFX_HAMMERLOCK, TITLECARD_FLAVORTEXT_SFX_HAMMERLOCK)),
        "boombewm" | "boomboom" | "boom" | "bewm" => {
            Some((TITLECARD_SFX_BOOM_BEWM, TITLECARD_FLAVORTEXT_SFX_BOOM_BEWM))
        }
        "captainflynt" | "flynt" => Some((TITLECARD_SFX_FLYNT, TITLECARD_FLAVORTEXT_SFX_FLYNT)),
        _ => None,
    }
}

/// Maximum plausible single-frame speed (uu/s) before treating eye motion as a teleport/respawn (**UNVERIFIED**).
const TELEPORT_SPEED_GUARD_UU: f64 = 3_000.0;

/// Health ratio threshold (`< 25%`) that triggers the one-shot [`PlayAudioCue::LowHealthWarning`] sting
/// and activates the critical low-health heartbeat pulse (**UNVERIFIED** host tuning).
pub const LOW_HEALTH_WARNING_ENTER_RATIO: f32 = 0.25;

/// Health ratio hysteresis reset threshold (`>= 35%`) that re-arms [`PlayAudioCue::LowHealthWarning`]
/// so minor regeneration ticks never spam the sting (**UNVERIFIED** host tuning).
pub const LOW_HEALTH_WARNING_RESET_RATIO: f32 = 0.35;

/// Health ratio threshold (`>= 30%`) at which the critical low-health heartbeat pulse stops immediately
/// (**UNVERIFIED** host tuning).
pub const LOW_HEALTH_HEARTBEAT_STOP_RATIO: f32 = 0.30;

/// Cadence (seconds) of the softer critical low-health heartbeat pulse while alive with `< 25%` HP
/// (**UNVERIFIED** host tuning).
pub const LOW_HEALTH_HEARTBEAT_CADENCE_SEC: f32 = 1.15;

/// Linear gain scale applied to [`PlayAudioCue::FfylHeartbeat`] during critical low-health non-FFYL
/// pulses so it sits softer than full FFYL bleed-out (**UNVERIFIED** host tuning).
pub const LOW_HEALTH_HEARTBEAT_GAIN_SCALE: f32 = 0.65;

/// Slowest FFYL heartbeat interval (seconds) at full bleed-out timer (`ffyl_remaining_ratio == 1.0`;
/// **UNVERIFIED** host tuning).
pub const FFYL_HEARTBEAT_MAX_CADENCE_SEC: f32 = 1.00;

/// Fastest FFYL heartbeat interval (seconds) as bleed-out timer approaches `0.0`
/// (**UNVERIFIED** host tuning).
pub const FFYL_HEARTBEAT_MIN_CADENCE_SEC: f32 = 0.42;

/// Computes the accelerating FFYL heartbeat interval (seconds) from `ffyl_remaining_ratio` in `0.0..=1.0`,
/// interpolating linearly from [`FFYL_HEARTBEAT_MAX_CADENCE_SEC`] (`1.00 s` at `1.0`) down to
/// [`FFYL_HEARTBEAT_MIN_CADENCE_SEC`] (`0.42 s` at `0.0`; **UNVERIFIED** host tuning).
pub fn ffyl_heartbeat_interval_sec(ffyl_remaining_ratio: f32) -> f32 {
    let r = if ffyl_remaining_ratio.is_finite() {
        ffyl_remaining_ratio.clamp(0.0, 1.0)
    } else {
        1.0
    };
    FFYL_HEARTBEAT_MIN_CADENCE_SEC
        + (FFYL_HEARTBEAT_MAX_CADENCE_SEC - FFYL_HEARTBEAT_MIN_CADENCE_SEC) * r
}

/// High-level gameplay audio cues routed by [`PlayAudioBridge`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PlayAudioCue {
    WeaponFirePistol,
    WeaponFireSmg,
    WeaponFireAssaultRifle,
    WeaponFireShotgun,
    WeaponFireSniper,
    WeaponFireLauncher,
    WeaponReload,
    WeaponEquip,
    PhaselockCast,
    PhaselockLoop,
    PhaselockMiss,
    PhaselockEnd,
    Footstep,
    Jump,
    Land,
    DoorOpen,
    DoorClose,
    ChestOpen,
    PickupCash,
    PickupAmmo,
    PickupHealth,
    PickupWeapon,
    VendorOpen,
    VendorBuy,
    VendorSell,
    VendorDenied,
    VendorClose,
    InventoryOpen,
    InventoryClose,
    InventoryEquip,
    InventoryDrop,
    UiClick,
    SanctuaryAmbience,
    ShieldDepleted,
    ShieldRechargeStart,
    ShieldFull,
    CritHit,
    EnemyHit,
    EnemyDeath,
    FfylEnter,
    SecondWind,
    RespawnWarp,
    MissionAccept,
    MissionObjective,
    MissionComplete,
    LevelUp,
    SkillSpend,
    FastTravelOpen,
    PauseOpen,
    PauseClose,
    GrenadeThrow,
    GrenadeBounce,
    GrenadeExplosion,
    MeleeSwing,
    MeleeImpact,
    HitmarkerNormal,
    HitmarkerCrit,
    ActionSkillTurretDeploy,
    ActionSkillCloak,
    FootstepSnow,
    FootstepMetal,
    FootstepDirt,
    MenumapMusic,
    SanctuaryMusic,
    GlacialMusic,
    SouthernShelfMusic,
    GlacialAmbience,
    CombatMusic,
    NpcVoiceMarcus,
    NpcVoiceMoxxi,
    NpcVoiceScooter,
    NpcVoiceClaptrap,
    NpcVoiceRoland,
    NpcVoiceLilith,
    ScopeZoomIn,
    ScopeZoomOut,
    MenuHover,
    MenuSelect,
    MenuBack,
    MenuError,
    WeaponDryFire,
    ReloadMagOut,
    ReloadMagIn,
    ReloadBoltRack,
    FootstepWood,
    FootstepIce,
    FootstepWater,
    EyeRipCinematic,
    BullymongRoar,
    BullymongIceSmash,
    BullymongGrabTear,
    ClaptrapPanicSparks,
    BossIntroFreezeStinger,
    LootCrateOpen,
    LootLockerOpen,
    LootIcePileBreak,
    PickupEridium,
    XpGain,
    EchoOpen,
    EchoClose,
    EchoChirp,
    FastTravelWarp,
    ShieldHit,
    BulletImpactFlesh,
    BulletImpactMetal,
    BulletImpactSnow,
    BulletImpactIce,
    FfylHeartbeat,
    LowHealthWarning,
    // Wave 14 combat, shield, hitmarker, progression & hub cues.
    HitmarkerShield,
    HitmarkerBlocked,
    ShieldAbsorb,
    ShieldSpikeZap,
    ShieldBoosterDrop,
    RiotShieldRicochet,
    FlyntFlameGrateWhoosh,
    LevelUpFanfare,
    BadassRankUp,
    ChallengeCompleted,
    SlotMachineSpin,
    SlotMachineJackpot,
    GoldenChestOpen,
    MoxxiTipChime,
    // Wave 20 combat, elemental barrel, Phaselock skill, badass/psycho & Quick-Change hub cues.
    BarrelLeakHiss,
    BarrelDetonateElemental,
    PileSmash,
    PhaselockConvergePull,
    PhaselockRuinBurst,
    SweetReleaseHealOrb,
    CloudKillAcid,
    QuickChangeChime,
    SkillRespecWhoosh,
    BadassEnemySpawnHorn,
    SuicidePsychoBeep,
    // Wave 24 first-hour combat feedback stereo cues (LevelUpFanfare already exists in Wave 14).
    CritHitDing,
    ShieldBreakShatter,
    ShieldRechargeHum,
    LowHealthHeartbeat,
    BadassRankChime,
    SecondWindSurge,
    KillSkillProc,
    VendorBuybackChime,
    BoulderMidairShatter,
}

impl PlayAudioCue {
    /// Every baseline/Ch.1 [`PlayAudioCue`] variant in deterministic order (75 variants; retained at 75 for
    /// backwards compatibility with `audio/tests.rs` while Ch.2+ variants are added via [`Self::ALL_CH2`]).
    pub const ALL: &'static [PlayAudioCue] = &[
        PlayAudioCue::WeaponFirePistol,
        PlayAudioCue::WeaponFireSmg,
        PlayAudioCue::WeaponFireAssaultRifle,
        PlayAudioCue::WeaponFireShotgun,
        PlayAudioCue::WeaponFireSniper,
        PlayAudioCue::WeaponFireLauncher,
        PlayAudioCue::WeaponReload,
        PlayAudioCue::WeaponEquip,
        PlayAudioCue::PhaselockCast,
        PlayAudioCue::PhaselockLoop,
        PlayAudioCue::PhaselockMiss,
        PlayAudioCue::PhaselockEnd,
        PlayAudioCue::Footstep,
        PlayAudioCue::Jump,
        PlayAudioCue::Land,
        PlayAudioCue::DoorOpen,
        PlayAudioCue::DoorClose,
        PlayAudioCue::ChestOpen,
        PlayAudioCue::PickupCash,
        PlayAudioCue::PickupAmmo,
        PlayAudioCue::PickupHealth,
        PlayAudioCue::PickupWeapon,
        PlayAudioCue::VendorOpen,
        PlayAudioCue::VendorBuy,
        PlayAudioCue::VendorSell,
        PlayAudioCue::VendorDenied,
        PlayAudioCue::VendorClose,
        PlayAudioCue::InventoryOpen,
        PlayAudioCue::InventoryClose,
        PlayAudioCue::InventoryEquip,
        PlayAudioCue::InventoryDrop,
        PlayAudioCue::UiClick,
        PlayAudioCue::SanctuaryAmbience,
        PlayAudioCue::ShieldDepleted,
        PlayAudioCue::ShieldRechargeStart,
        PlayAudioCue::ShieldFull,
        PlayAudioCue::CritHit,
        PlayAudioCue::EnemyHit,
        PlayAudioCue::EnemyDeath,
        PlayAudioCue::FfylEnter,
        PlayAudioCue::SecondWind,
        PlayAudioCue::RespawnWarp,
        PlayAudioCue::MissionAccept,
        PlayAudioCue::MissionObjective,
        PlayAudioCue::MissionComplete,
        PlayAudioCue::LevelUp,
        PlayAudioCue::SkillSpend,
        PlayAudioCue::FastTravelOpen,
        PlayAudioCue::PauseOpen,
        PlayAudioCue::PauseClose,
        PlayAudioCue::GrenadeThrow,
        PlayAudioCue::GrenadeBounce,
        PlayAudioCue::GrenadeExplosion,
        PlayAudioCue::MeleeSwing,
        PlayAudioCue::MeleeImpact,
        PlayAudioCue::HitmarkerNormal,
        PlayAudioCue::HitmarkerCrit,
        PlayAudioCue::ActionSkillTurretDeploy,
        PlayAudioCue::ActionSkillCloak,
        PlayAudioCue::FootstepSnow,
        PlayAudioCue::FootstepMetal,
        PlayAudioCue::FootstepDirt,
        PlayAudioCue::MenumapMusic,
        PlayAudioCue::SanctuaryMusic,
        PlayAudioCue::GlacialMusic,
        PlayAudioCue::GlacialAmbience,
        PlayAudioCue::CombatMusic,
        PlayAudioCue::NpcVoiceMarcus,
        PlayAudioCue::NpcVoiceMoxxi,
        PlayAudioCue::NpcVoiceScooter,
        PlayAudioCue::NpcVoiceClaptrap,
        PlayAudioCue::NpcVoiceRoland,
        PlayAudioCue::NpcVoiceLilith,
        PlayAudioCue::ScopeZoomIn,
        PlayAudioCue::ScopeZoomOut,
    ];

    /// Chapter 2+ [`PlayAudioCue`] variants added beyond the 75-entry [`Self::ALL`] baseline.
    pub const ALL_CH2: &'static [PlayAudioCue] = &[PlayAudioCue::SouthernShelfMusic];

    /// Alias for [`PlayAudioCue::MenuSelect`] so UI callers referring to `MENU_CLICK` share the same cue.
    pub const MENU_CLICK: PlayAudioCue = PlayAudioCue::MenuSelect;

    /// Wave D Lane WD-6 [`PlayAudioCue`] variants (Menu/UI SFX, weapon dry-fire, reload phases, and expanded
    /// Wood/Ice/Water footstep surfaces) added beyond [`Self::ALL`] and [`Self::ALL_CH2`].
    pub const ALL_WD6: &'static [PlayAudioCue] = &[
        PlayAudioCue::MenuHover,
        PlayAudioCue::MenuSelect,
        PlayAudioCue::MenuBack,
        PlayAudioCue::MenuError,
        PlayAudioCue::WeaponDryFire,
        PlayAudioCue::ReloadMagOut,
        PlayAudioCue::ReloadMagIn,
        PlayAudioCue::ReloadBoltRack,
        PlayAudioCue::FootstepWood,
        PlayAudioCue::FootstepIce,
        PlayAudioCue::FootstepWater,
    ];

    /// Wave 5B Lane P5-13 [`PlayAudioCue`] variants covering Glacial Eye-Rip / Bullymong / Knuckle Dragger
    /// cinematic & combat SFX, loot containers/ice-piles/Eridium/XP/ECHO/Fast-Travel UI cues, and per-surface
    /// bullet impacts, shield impact, and FFYL heartbeat added beyond [`Self::ALL`], [`Self::ALL_CH2`], and
    /// [`Self::ALL_WD6`].
    pub const ALL_P5_13: &'static [PlayAudioCue] = &[
        PlayAudioCue::EyeRipCinematic,
        PlayAudioCue::BullymongRoar,
        PlayAudioCue::BullymongIceSmash,
        PlayAudioCue::BullymongGrabTear,
        PlayAudioCue::ClaptrapPanicSparks,
        PlayAudioCue::BossIntroFreezeStinger,
        PlayAudioCue::LootCrateOpen,
        PlayAudioCue::LootLockerOpen,
        PlayAudioCue::LootIcePileBreak,
        PlayAudioCue::PickupEridium,
        PlayAudioCue::XpGain,
        PlayAudioCue::EchoOpen,
        PlayAudioCue::EchoClose,
        PlayAudioCue::EchoChirp,
        PlayAudioCue::FastTravelWarp,
        PlayAudioCue::ShieldHit,
        PlayAudioCue::BulletImpactFlesh,
        PlayAudioCue::BulletImpactMetal,
        PlayAudioCue::BulletImpactSnow,
        PlayAudioCue::BulletImpactIce,
        PlayAudioCue::FfylHeartbeat,
    ];

    /// Wave 10 [`PlayAudioCue`] variants added beyond [`Self::ALL`], [`Self::ALL_CH2`], [`Self::ALL_WD6`],
    /// and [`Self::ALL_P5_13`].
    pub const ALL_W10: &'static [PlayAudioCue] = &[PlayAudioCue::LowHealthWarning];

    /// Wave 14 [`PlayAudioCue`] variants (shield/blocked hitmarkers, shield traits, Bad Maw ricochet,
    /// Captain Flynt flame grate, progression fanfares, and Sanctuary hub interactions).
    pub const ALL_W14: &'static [PlayAudioCue] = &[
        PlayAudioCue::HitmarkerShield,
        PlayAudioCue::HitmarkerBlocked,
        PlayAudioCue::ShieldAbsorb,
        PlayAudioCue::ShieldSpikeZap,
        PlayAudioCue::ShieldBoosterDrop,
        PlayAudioCue::RiotShieldRicochet,
        PlayAudioCue::FlyntFlameGrateWhoosh,
        PlayAudioCue::LevelUpFanfare,
        PlayAudioCue::BadassRankUp,
        PlayAudioCue::ChallengeCompleted,
        PlayAudioCue::SlotMachineSpin,
        PlayAudioCue::SlotMachineJackpot,
        PlayAudioCue::GoldenChestOpen,
        PlayAudioCue::MoxxiTipChime,
    ];

    /// All 15 Wave 12-14 combat, shield, hitmarker, progression, and hub cues that provide dedicated
    /// procedural stereo synth fallbacks via [`synthesize_cue_fallback_clip`] when Wwise banks are absent
    /// or lack a matching event (**UNVERIFIED** host synth stand-in).
    pub const WAVE14_SYNTH_CUES: &'static [PlayAudioCue] = &[
        PlayAudioCue::HitmarkerCrit,
        PlayAudioCue::HitmarkerShield,
        PlayAudioCue::HitmarkerBlocked,
        PlayAudioCue::ShieldAbsorb,
        PlayAudioCue::ShieldSpikeZap,
        PlayAudioCue::ShieldBoosterDrop,
        PlayAudioCue::RiotShieldRicochet,
        PlayAudioCue::FlyntFlameGrateWhoosh,
        PlayAudioCue::LevelUpFanfare,
        PlayAudioCue::BadassRankUp,
        PlayAudioCue::ChallengeCompleted,
        PlayAudioCue::SlotMachineSpin,
        PlayAudioCue::SlotMachineJackpot,
        PlayAudioCue::GoldenChestOpen,
        PlayAudioCue::MoxxiTipChime,
    ];

    /// Wave 20 new [`PlayAudioCue`] variants (11 variants added beyond Wave 14; [`PlayAudioCue::PhaselockCast`]
    /// already resides in [`Self::ALL`] and joins them in [`Self::WAVE20_SYNTH_CUES`]).
    pub const ALL_W20: &'static [PlayAudioCue] = &[
        PlayAudioCue::BarrelLeakHiss,
        PlayAudioCue::BarrelDetonateElemental,
        PlayAudioCue::PileSmash,
        PlayAudioCue::PhaselockConvergePull,
        PlayAudioCue::PhaselockRuinBurst,
        PlayAudioCue::SweetReleaseHealOrb,
        PlayAudioCue::CloudKillAcid,
        PlayAudioCue::QuickChangeChime,
        PlayAudioCue::SkillRespecWhoosh,
        PlayAudioCue::BadassEnemySpawnHorn,
        PlayAudioCue::SuicidePsychoBeep,
    ];

    /// All 12 Wave 17-19 combat, Phaselock, barrel, and hub cues that provide dedicated procedural
    /// stereo synth fallbacks via [`synthesize_cue_fallback_clip`] (**UNVERIFIED** host synth stand-in).
    pub const WAVE20_SYNTH_CUES: &'static [PlayAudioCue] = &[
        PlayAudioCue::BarrelLeakHiss,
        PlayAudioCue::BarrelDetonateElemental,
        PlayAudioCue::PileSmash,
        PlayAudioCue::PhaselockCast,
        PlayAudioCue::PhaselockConvergePull,
        PlayAudioCue::PhaselockRuinBurst,
        PlayAudioCue::SweetReleaseHealOrb,
        PlayAudioCue::CloudKillAcid,
        PlayAudioCue::QuickChangeChime,
        PlayAudioCue::SkillRespecWhoosh,
        PlayAudioCue::BadassEnemySpawnHorn,
        PlayAudioCue::SuicidePsychoBeep,
    ];

    /// Wave 24 new [`PlayAudioCue`] variants (9 variants added beyond Wave 20;
    /// [`PlayAudioCue::LevelUpFanfare`] already resides in [`Self::ALL_W14`] and joins them in
    /// [`Self::WAVE24_SYNTH_CUES`]).
    pub const ALL_W24: &'static [PlayAudioCue] = &[
        PlayAudioCue::CritHitDing,
        PlayAudioCue::ShieldBreakShatter,
        PlayAudioCue::ShieldRechargeHum,
        PlayAudioCue::LowHealthHeartbeat,
        PlayAudioCue::BadassRankChime,
        PlayAudioCue::SecondWindSurge,
        PlayAudioCue::KillSkillProc,
        PlayAudioCue::VendorBuybackChime,
        PlayAudioCue::BoulderMidairShatter,
    ];

    /// All 10 Wave 24 combat feedback stereo cues that provide cached procedural stereo synth
    /// fallbacks via [`synthesize_cue_fallback_clip`] (**UNVERIFIED** host synth stand-in).
    pub const WAVE24_SYNTH_CUES: &'static [PlayAudioCue] = &[
        PlayAudioCue::CritHitDing,
        PlayAudioCue::ShieldBreakShatter,
        PlayAudioCue::ShieldRechargeHum,
        PlayAudioCue::LowHealthHeartbeat,
        PlayAudioCue::LevelUpFanfare,
        PlayAudioCue::BadassRankChime,
        PlayAudioCue::SecondWindSurge,
        PlayAudioCue::KillSkillProc,
        PlayAudioCue::VendorBuybackChime,
        PlayAudioCue::BoulderMidairShatter,
    ];

    /// Maps this cue to its [`VoicePriority`] tier for [`crate::audio::AudioMixer`] polyphony capping
    /// (**UNVERIFIED** host policy).
    pub const fn voice_priority(self) -> VoicePriority {
        match self {
            PlayAudioCue::SecondWind
            | PlayAudioCue::FfylEnter
            | PlayAudioCue::ShieldDepleted
            | PlayAudioCue::LevelUp
            | PlayAudioCue::LevelUpFanfare
            | PlayAudioCue::BadassRankUp
            | PlayAudioCue::ChallengeCompleted
            | PlayAudioCue::MissionAccept
            | PlayAudioCue::MissionObjective
            | PlayAudioCue::MissionComplete
            | PlayAudioCue::LowHealthWarning
            | PlayAudioCue::SlotMachineSpin
            | PlayAudioCue::SlotMachineJackpot
            | PlayAudioCue::GoldenChestOpen
            | PlayAudioCue::MoxxiTipChime
            | PlayAudioCue::QuickChangeChime
            | PlayAudioCue::SkillRespecWhoosh
            | PlayAudioCue::ShieldBreakShatter
            | PlayAudioCue::LowHealthHeartbeat
            | PlayAudioCue::BadassRankChime
            | PlayAudioCue::SecondWindSurge
            | PlayAudioCue::VendorBuybackChime
            | PlayAudioCue::RespawnWarp
            | PlayAudioCue::SkillSpend
            | PlayAudioCue::FastTravelWarp => VoicePriority::CriticalUi,
            c if c.is_ui_menu() => VoicePriority::CriticalUi,
            c if c.is_npc_voice() => VoicePriority::Dialogue,
            PlayAudioCue::EyeRipCinematic | PlayAudioCue::BossIntroFreezeStinger => VoicePriority::Dialogue,
            PlayAudioCue::BullymongRoar
            | PlayAudioCue::BullymongIceSmash
            | PlayAudioCue::BullymongGrabTear
            | PlayAudioCue::ClaptrapPanicSparks
            | PlayAudioCue::FlyntFlameGrateWhoosh
            | PlayAudioCue::BarrelDetonateElemental
            | PlayAudioCue::BadassEnemySpawnHorn
            | PlayAudioCue::SuicidePsychoBeep
            | PlayAudioCue::BoulderMidairShatter => VoicePriority::BossAndThreat,
            c if c.is_footstep() => VoicePriority::FootstepFoley,
            PlayAudioCue::Jump | PlayAudioCue::Land => VoicePriority::FootstepFoley,
            PlayAudioCue::DoorOpen
            | PlayAudioCue::DoorClose
            | PlayAudioCue::ChestOpen
            | PlayAudioCue::LootCrateOpen
            | PlayAudioCue::LootLockerOpen
            | PlayAudioCue::LootIcePileBreak
            | PlayAudioCue::BarrelLeakHiss
            | PlayAudioCue::PileSmash
            | PlayAudioCue::PickupCash
            | PlayAudioCue::PickupAmmo
            | PlayAudioCue::PickupHealth
            | PlayAudioCue::PickupWeapon
            | PlayAudioCue::PickupEridium
            | PlayAudioCue::XpGain
            | PlayAudioCue::SanctuaryAmbience
            | PlayAudioCue::GlacialAmbience
            | PlayAudioCue::MenumapMusic
            | PlayAudioCue::SanctuaryMusic
            | PlayAudioCue::GlacialMusic
            | PlayAudioCue::SouthernShelfMusic
            | PlayAudioCue::CombatMusic => VoicePriority::WorldAmbient,
            c if c.is_bullet_impact() => VoicePriority::WorldAmbient,
            _ => VoicePriority::PlayerCombat,
        }
    }

    /// Returns `true` if this cue is a menu / UI feedback cue (`MenuHover`, `MenuSelect`, `MenuBack`, `MenuError`,
    /// `UiClick`, `PauseOpen`, `PauseClose`, `Vendor*`, `Inventory*`, `Echo*`, `FastTravelOpen`).
    pub const fn is_ui_menu(self) -> bool {
        matches!(
            self,
            PlayAudioCue::MenuHover
                | PlayAudioCue::MenuSelect
                | PlayAudioCue::MenuBack
                | PlayAudioCue::MenuError
                | PlayAudioCue::UiClick
                | PlayAudioCue::PauseOpen
                | PlayAudioCue::PauseClose
                | PlayAudioCue::VendorOpen
                | PlayAudioCue::VendorBuy
                | PlayAudioCue::VendorSell
                | PlayAudioCue::VendorDenied
                | PlayAudioCue::VendorClose
                | PlayAudioCue::InventoryOpen
                | PlayAudioCue::InventoryClose
                | PlayAudioCue::InventoryEquip
                | PlayAudioCue::InventoryDrop
                | PlayAudioCue::EchoOpen
                | PlayAudioCue::EchoClose
                | PlayAudioCue::EchoChirp
                | PlayAudioCue::FastTravelOpen
        )
    }

    /// Returns `true` if this cue belongs to the Glacial Bullymong Eye-Rip / Knuckle Dragger sequence.
    pub const fn is_eye_rip(self) -> bool {
        matches!(
            self,
            PlayAudioCue::EyeRipCinematic
                | PlayAudioCue::BullymongRoar
                | PlayAudioCue::BullymongIceSmash
                | PlayAudioCue::BullymongGrabTear
                | PlayAudioCue::ClaptrapPanicSparks
                | PlayAudioCue::BossIntroFreezeStinger
        )
    }

    /// Returns `true` if this cue is a surface-switched bullet impact cue (`BulletImpact*`).
    pub const fn is_bullet_impact(self) -> bool {
        matches!(
            self,
            PlayAudioCue::BulletImpactFlesh
                | PlayAudioCue::BulletImpactMetal
                | PlayAudioCue::BulletImpactSnow
                | PlayAudioCue::BulletImpactIce
        )
    }

    /// Maps this cue to its independent [`AudioBus`] (`Music`, `Dialogue`, or `Sfx`; **UNVERIFIED** host routing).
    pub const fn audio_bus(self) -> AudioBus {
        if self.is_zone_music() {
            AudioBus::Music
        } else if self.is_npc_voice() {
            AudioBus::Dialogue
        } else {
            AudioBus::Sfx
        }
    }

    /// Returns `true` if this cue is a surface footstep cue (`Footstep*`).
    pub const fn is_footstep(self) -> bool {
        matches!(
            self,
            PlayAudioCue::Footstep
                | PlayAudioCue::FootstepSnow
                | PlayAudioCue::FootstepIce
                | PlayAudioCue::FootstepMetal
                | PlayAudioCue::FootstepDirt
                | PlayAudioCue::FootstepWood
                | PlayAudioCue::FootstepWater
        )
    }

    /// Returns `true` if this cue is a Sanctuary NPC voice bark cue (`NpcVoice*`).
    pub const fn is_npc_voice(self) -> bool {
        matches!(
            self,
            PlayAudioCue::NpcVoiceMarcus
                | PlayAudioCue::NpcVoiceMoxxi
                | PlayAudioCue::NpcVoiceScooter
                | PlayAudioCue::NpcVoiceClaptrap
                | PlayAudioCue::NpcVoiceRoland
                | PlayAudioCue::NpcVoiceLilith
        )
    }

    /// Returns `true` if this cue is a zone music track cue (`MenumapMusic`, `SanctuaryMusic`, `GlacialMusic`,
    /// `SouthernShelfMusic`, `CombatMusic`).
    pub const fn is_zone_music(self) -> bool {
        matches!(
            self,
            PlayAudioCue::MenumapMusic
                | PlayAudioCue::SanctuaryMusic
                | PlayAudioCue::GlacialMusic
                | PlayAudioCue::SouthernShelfMusic
                | PlayAudioCue::CombatMusic
        )
    }

    /// Maps a [`WeaponFamily`] to its corresponding weapon-fire cue.
    pub const fn weapon_fire(family: WeaponFamily) -> Self {
        match family {
            WeaponFamily::Pistol => PlayAudioCue::WeaponFirePistol,
            WeaponFamily::Smg => PlayAudioCue::WeaponFireSmg,
            WeaponFamily::AssaultRifle => PlayAudioCue::WeaponFireAssaultRifle,
            WeaponFamily::Shotgun => PlayAudioCue::WeaponFireShotgun,
            WeaponFamily::SniperRifle => PlayAudioCue::WeaponFireSniper,
            WeaponFamily::Launcher => PlayAudioCue::WeaponFireLauncher,
        }
    }

    /// Concise diagnostic label for this cue.
    pub const fn label(self) -> &'static str {
        match self {
            PlayAudioCue::WeaponFirePistol => "weapon_fire_pistol",
            PlayAudioCue::WeaponFireSmg => "weapon_fire_smg",
            PlayAudioCue::WeaponFireAssaultRifle => "weapon_fire_assault_rifle",
            PlayAudioCue::WeaponFireShotgun => "weapon_fire_shotgun",
            PlayAudioCue::WeaponFireSniper => "weapon_fire_sniper",
            PlayAudioCue::WeaponFireLauncher => "weapon_fire_launcher",
            PlayAudioCue::WeaponReload => "weapon_reload",
            PlayAudioCue::WeaponEquip => "weapon_equip",
            PlayAudioCue::PhaselockCast => "phaselock_cast",
            PlayAudioCue::PhaselockLoop => "phaselock_loop",
            PlayAudioCue::PhaselockMiss => "phaselock_miss",
            PlayAudioCue::PhaselockEnd => "phaselock_end",
            PlayAudioCue::Footstep => "footstep",
            PlayAudioCue::Jump => "jump",
            PlayAudioCue::Land => "land",
            PlayAudioCue::DoorOpen => "door_open",
            PlayAudioCue::DoorClose => "door_close",
            PlayAudioCue::ChestOpen => "chest_open",
            PlayAudioCue::PickupCash => "pickup_cash",
            PlayAudioCue::PickupAmmo => "pickup_ammo",
            PlayAudioCue::PickupHealth => "pickup_health",
            PlayAudioCue::PickupWeapon => "pickup_weapon",
            PlayAudioCue::VendorOpen => "vendor_open",
            PlayAudioCue::VendorBuy => "vendor_buy",
            PlayAudioCue::VendorSell => "vendor_sell",
            PlayAudioCue::VendorDenied => "vendor_denied",
            PlayAudioCue::VendorClose => "vendor_close",
            PlayAudioCue::InventoryOpen => "inventory_open",
            PlayAudioCue::InventoryClose => "inventory_close",
            PlayAudioCue::InventoryEquip => "inventory_equip",
            PlayAudioCue::InventoryDrop => "inventory_drop",
            PlayAudioCue::UiClick => "ui_click",
            PlayAudioCue::SanctuaryAmbience => "sanctuary_ambience",
            PlayAudioCue::ShieldDepleted => "shield_depleted",
            PlayAudioCue::ShieldRechargeStart => "shield_recharge_start",
            PlayAudioCue::ShieldFull => "shield_full",
            PlayAudioCue::CritHit => "crit_hit",
            PlayAudioCue::EnemyHit => "enemy_hit",
            PlayAudioCue::EnemyDeath => "enemy_death",
            PlayAudioCue::FfylEnter => "ffyl_enter",
            PlayAudioCue::SecondWind => "second_wind",
            PlayAudioCue::RespawnWarp => "respawn_warp",
            PlayAudioCue::MissionAccept => "mission_accept",
            PlayAudioCue::MissionObjective => "mission_objective",
            PlayAudioCue::MissionComplete => "mission_complete",
            PlayAudioCue::LevelUp => "level_up",
            PlayAudioCue::SkillSpend => "skill_spend",
            PlayAudioCue::FastTravelOpen => "fast_travel_open",
            PlayAudioCue::PauseOpen => "pause_open",
            PlayAudioCue::PauseClose => "pause_close",
            PlayAudioCue::GrenadeThrow => "grenade_throw",
            PlayAudioCue::GrenadeBounce => "grenade_bounce",
            PlayAudioCue::GrenadeExplosion => "grenade_explosion",
            PlayAudioCue::MeleeSwing => "melee_swing",
            PlayAudioCue::MeleeImpact => "melee_impact",
            PlayAudioCue::HitmarkerNormal => "hitmarker_normal",
            PlayAudioCue::HitmarkerCrit => "hitmarker_crit",
            PlayAudioCue::ActionSkillTurretDeploy => "action_skill_turret_deploy",
            PlayAudioCue::ActionSkillCloak => "action_skill_cloak",
            PlayAudioCue::FootstepSnow => "footstep_snow",
            PlayAudioCue::FootstepMetal => "footstep_metal",
            PlayAudioCue::FootstepDirt => "footstep_dirt",
            PlayAudioCue::MenumapMusic => "menumap_music",
            PlayAudioCue::SanctuaryMusic => "sanctuary_music",
            PlayAudioCue::GlacialMusic => "glacial_music",
            PlayAudioCue::SouthernShelfMusic => "southern_shelf_music",
            PlayAudioCue::GlacialAmbience => "glacial_ambience",
            PlayAudioCue::CombatMusic => "combat_music",
            PlayAudioCue::NpcVoiceMarcus => "npc_voice_marcus",
            PlayAudioCue::NpcVoiceMoxxi => "npc_voice_moxxi",
            PlayAudioCue::NpcVoiceScooter => "npc_voice_scooter",
            PlayAudioCue::NpcVoiceClaptrap => "npc_voice_claptrap",
            PlayAudioCue::NpcVoiceRoland => "npc_voice_roland",
            PlayAudioCue::NpcVoiceLilith => "npc_voice_lilith",
            PlayAudioCue::ScopeZoomIn => "scope_zoom_in",
            PlayAudioCue::ScopeZoomOut => "scope_zoom_out",
            PlayAudioCue::MenuHover => "menu_hover",
            PlayAudioCue::MenuSelect => "menu_select",
            PlayAudioCue::MenuBack => "menu_back",
            PlayAudioCue::MenuError => "menu_error",
            PlayAudioCue::WeaponDryFire => "weapon_dry_fire",
            PlayAudioCue::ReloadMagOut => "reload_mag_out",
            PlayAudioCue::ReloadMagIn => "reload_mag_in",
            PlayAudioCue::ReloadBoltRack => "reload_bolt_rack",
            PlayAudioCue::FootstepWood => "footstep_wood",
            PlayAudioCue::FootstepIce => "footstep_ice",
            PlayAudioCue::FootstepWater => "footstep_water",
            PlayAudioCue::EyeRipCinematic => "eye_rip_cinematic",
            PlayAudioCue::BullymongRoar => "bullymong_roar",
            PlayAudioCue::BullymongIceSmash => "bullymong_ice_smash",
            PlayAudioCue::BullymongGrabTear => "bullymong_grab_tear",
            PlayAudioCue::ClaptrapPanicSparks => "claptrap_panic_sparks",
            PlayAudioCue::BossIntroFreezeStinger => "boss_intro_freeze_stinger",
            PlayAudioCue::LootCrateOpen => "loot_crate_open",
            PlayAudioCue::LootLockerOpen => "loot_locker_open",
            PlayAudioCue::LootIcePileBreak => "loot_ice_pile_break",
            PlayAudioCue::PickupEridium => "pickup_eridium",
            PlayAudioCue::XpGain => "xp_gain",
            PlayAudioCue::EchoOpen => "echo_open",
            PlayAudioCue::EchoClose => "echo_close",
            PlayAudioCue::EchoChirp => "echo_chirp",
            PlayAudioCue::FastTravelWarp => "fast_travel_warp",
            PlayAudioCue::ShieldHit => "shield_hit",
            PlayAudioCue::BulletImpactFlesh => "bullet_impact_flesh",
            PlayAudioCue::BulletImpactMetal => "bullet_impact_metal",
            PlayAudioCue::BulletImpactSnow => "bullet_impact_snow",
            PlayAudioCue::BulletImpactIce => "bullet_impact_ice",
            PlayAudioCue::FfylHeartbeat => "ffyl_heartbeat",
            PlayAudioCue::LowHealthWarning => "low_health_warning",
            PlayAudioCue::HitmarkerShield => "hitmarker_shield",
            PlayAudioCue::HitmarkerBlocked => "hitmarker_blocked",
            PlayAudioCue::ShieldAbsorb => "shield_absorb",
            PlayAudioCue::ShieldSpikeZap => "shield_spike_zap",
            PlayAudioCue::ShieldBoosterDrop => "shield_booster_drop",
            PlayAudioCue::RiotShieldRicochet => "riot_shield_ricochet",
            PlayAudioCue::FlyntFlameGrateWhoosh => "flynt_flame_grate_whoosh",
            PlayAudioCue::LevelUpFanfare => "level_up_fanfare",
            PlayAudioCue::BadassRankUp => "badass_rank_up",
            PlayAudioCue::ChallengeCompleted => "challenge_completed",
            PlayAudioCue::SlotMachineSpin => "slot_machine_spin",
            PlayAudioCue::SlotMachineJackpot => "slot_machine_jackpot",
            PlayAudioCue::GoldenChestOpen => "golden_chest_open",
            PlayAudioCue::MoxxiTipChime => "moxxi_tip_chime",
            PlayAudioCue::BarrelLeakHiss => "barrel_leak_hiss",
            PlayAudioCue::BarrelDetonateElemental => "barrel_detonate_elemental",
            PlayAudioCue::PileSmash => "pile_smash",
            PlayAudioCue::PhaselockConvergePull => "phaselock_converge_pull",
            PlayAudioCue::PhaselockRuinBurst => "phaselock_ruin_burst",
            PlayAudioCue::SweetReleaseHealOrb => "sweet_release_heal_orb",
            PlayAudioCue::CloudKillAcid => "cloud_kill_acid",
            PlayAudioCue::QuickChangeChime => "quick_change_chime",
            PlayAudioCue::SkillRespecWhoosh => "skill_respec_whoosh",
            PlayAudioCue::BadassEnemySpawnHorn => "badass_enemy_spawn_horn",
            PlayAudioCue::SuicidePsychoBeep => "suicide_psycho_beep",
            PlayAudioCue::CritHitDing => "crit_hit_ding",
            PlayAudioCue::ShieldBreakShatter => "shield_break_shatter",
            PlayAudioCue::ShieldRechargeHum => "shield_recharge_hum",
            PlayAudioCue::LowHealthHeartbeat => "low_health_heartbeat",
            PlayAudioCue::BadassRankChime => "badass_rank_chime",
            PlayAudioCue::SecondWindSurge => "second_wind_surge",
            PlayAudioCue::KillSkillProc => "kill_skill_proc",
            PlayAudioCue::VendorBuybackChime => "vendor_buyback_chime",
            PlayAudioCue::BoulderMidairShatter => "boulder_midair_shatter",
        }
    }
}

/// Ordered candidate BL2 Wwise `AkEvent` names for `cue`.
///
/// Pre-WF3 candidates below were verified against an installed Borderlands 2 base-game `.pck` archive set
/// (`Startup_SFX`, `Sanctuary_P_SFX`, and shared player/UI banks). WF3 zone-music, Sanctuary NPC voice, and scope
/// zoom candidates are **UNVERIFIED** host stand-ins until checked against installed Wwise banks. [`PlayAudioBridge`]
/// tries candidates in order and caches the first event that resolves and decodes cleanly.
pub const fn cue_candidates(cue: PlayAudioCue) -> &'static [&'static str] {
    match cue {
        PlayAudioCue::WeaponFirePistol => &[
            "Ak_Play_Wep_Pistol_Maliwan_Shot",
            "Ak_Play_Wep_Pistol_Vladof_Shot",
            "Ak_Play_Wep_Pistol_Hyperion_Shot",
            "Ak_Play_Wep_Pistol_Dahl_Shot",
            "Ak_Play_Wep_Pistol_Jakobs_Shot",
        ],
        PlayAudioCue::WeaponFireSmg => &[
            "Ak_Play_Wep_SMG_Dahl_Shot_Short",
            "Ak_Play_Wep_SMG_Hyperion_Shot_Short",
            "Ak_Play_Wep_SMG_BT_Shot_Short",
            "Ak_Play_Wep_SMG_Alien_Shot_Short",
        ],
        PlayAudioCue::WeaponFireAssaultRifle => &[
            "Ak_Play_Wep_Rifle_Dahl_Shot",
            "Ak_Play_Wep_Rifle_Vladof_Shot_Short",
            "Ak_Play_Wep_Rifle_Jakobs_Shot",
            "Ak_Play_Wep_Rifle_Bandit_Shot_Short",
        ],
        PlayAudioCue::WeaponFireShotgun => &[
            "Ak_Play_Wep_Shotgun_Tediore_Shot",
            "Ak_Play_Wep_Shotgun_Jakobs_Shot",
            "Ak_Play_Wep_Shotgun_Hyperion_Shot",
            "Ak_Play_Wep_Shotgun_Torgue_Shot",
        ],
        PlayAudioCue::WeaponFireSniper => &[
            "Ak_Play_wep_Sniper_Jakobs_shot",
            "Ak_Play_wep_Sniper_Dahl_shot",
            "Ak_Play_wep_Sniper_Maliwan_shot",
            "Ak_Play_wep_Sniper_Hyperion_shot",
        ],
        PlayAudioCue::WeaponFireLauncher => &[
            "Ak_Play_Wep_Rocket_Launcher_Torgue_Shot",
            "Ak_Play_Wep_Rocket_Launcher_Vladof_Shot",
            "Ak_Play_Wep_Rocket_Launcher_Maliwan_Shot",
            "Ak_Play_Wep_Rocket_Launcher_BT_Shot",
        ],
        PlayAudioCue::WeaponReload => &[
            "Ak_Play_Wep_Pistol_Maliwan_Clip_Out",
            "Ak_Play_Wep_Pistol_Maliwan_Clip_In",
            "Ak_Play_Wep_SMG_Dahl_Reload_Insert",
            "Ak_Play_Wep_Rifle_Dahl_Reload_Clip_In",
        ],
        PlayAudioCue::WeaponEquip => &[
            "Ak_Play_Obj_Pickup_Equip_Pistol",
            "Ak_Play_Obj_Pickup_Equip_SMG",
            "Ak_Play_Obj_Pickup_Equip_Rifle",
            "Ak_Play_Obj_Pickup_Equip_Shotgun",
            "Ak_Play_Fol_Player_Weapon_Up",
        ],
        PlayAudioCue::PhaselockCast => &[
            "Ak_Play_FX_Player_Phaselock_Activate",
            "Ak_Play_FX_GameContentOnly_Phaselock_Activate",
        ],
        PlayAudioCue::PhaselockLoop => &[
            "Ak_Play_FX_Player_Phaselock_Loop",
        ],
        PlayAudioCue::PhaselockMiss => &[
            "Ak_Play_FX_Maya_Phaselock_False_Start",
            "Ak_Play_FX_Player_Phaselock_Miss",
        ],
        PlayAudioCue::PhaselockEnd => &[
            "Ak_Play_FX_Player_Phaselock_Collapse",
            "Ak_Play_FX_GameContentOnly_Phaselock_Collapse",
        ],
        PlayAudioCue::Footstep => &[
            "Ak_Play_Fs_Walk",
            "Ak_Play_Fs_Run",
            "Ak_Play_Fs_Ladder",
        ],
        PlayAudioCue::Jump => &[
            "Ak_Play_Fs_Jump",
            "Ak_Play_Foley_Armor_Jump",
        ],
        PlayAudioCue::Land => &[
            "Ak_Play_Fs_Land",
            "Ak_Play_Foley_Armor_Land",
        ],
        PlayAudioCue::DoorOpen => &[
            "Ak_Play_Door_Wood_Open",
            "Ak_Play_Obj_Door_BlackMarket_Slider_Open",
            "Ak_Play_Seq_Ep04_anim_GenericDoor_open",
        ],
        PlayAudioCue::DoorClose => &[
            "Ak_Play_Door_Wood_Close",
            "Ak_Play_Obj_Door_BlackMarket_Slider_Close",
            "Ak_Play_Seq_Ep04_anim_GenericDoor_close",
        ],
        PlayAudioCue::ChestOpen => &[
            "Ak_Play_Chest_Open_01",
            "Ak_Play_Metal_Crate_Open",
            "Ak_Play_Locker_Open",
            "Ak_Play_obj_Chest_Ammo_Open",
        ],
        PlayAudioCue::PickupCash => &[
            "Ak_Play_Obj_Pickup_Cash",
            "Ak_Play_Obj_Pickup_Eridium",
        ],
        PlayAudioCue::PickupAmmo => &[
            "Ak_Play_Obj_Pickup_Ammo",
            "Ak_Play_Obj_Drop_Ammo",
        ],
        PlayAudioCue::PickupHealth => &[
            "Ak_Play_Obj_Pickup_Health",
            "Ak_Play_Obj_Drop_Health",
        ],
        PlayAudioCue::PickupWeapon => &[
            "Ak_Play_Obj_Pickup_Pistol",
            "Ak_Play_Obj_Pickup_SMG",
            "Ak_Play_Obj_Pickup_Rifle",
            "Ak_Play_Obj_Pickup_Shotgun",
        ],
        PlayAudioCue::VendorOpen => &[
            "Ak_Play_UI_Vending_Open",
            "Ak_Play_UI_BackMenu_Open_Main",
        ],
        PlayAudioCue::VendorBuy => &[
            "Ak_Play_UI_Vending_Buy",
            "Ak_Play_UI_Generic_Confirm",
        ],
        PlayAudioCue::VendorSell => &[
            "Ak_Play_UI_Vending_Sell",
            "Ak_Play_UI_Generic_Confirm",
        ],
        PlayAudioCue::VendorDenied => &[
            "Ak_Play_UI_Vending_No_Money",
            "Ak_Play_Obj_Button_Fail",
            "Ak_Play_UI_Fast_Travel_Invalid_Location",
        ],
        PlayAudioCue::VendorClose => &[
            "Ak_Play_UI_Generic_InGame_Close",
            "Ak_Play_UI_BackMenu_Close_Main",
            "Ak_Play_UI_Generic_Back",
        ],
        PlayAudioCue::InventoryOpen => &[
            "Ak_Play_UI_BackMenu_Open_Main",
            "Ak_Play_UI_Vending_Open",
        ],
        PlayAudioCue::InventoryClose => &[
            "Ak_Play_UI_BackMenu_Close_Main",
            "Ak_Play_UI_Generic_InGame_Close",
            "Ak_Play_UI_Generic_Back",
        ],
        PlayAudioCue::InventoryEquip => &[
            "Ak_Play_UI_Inventory_Equip",
            "Ak_Play_Obj_Pickup_Equip_Pistol",
            "Ak_Play_Fol_Player_Weapon_Up",
        ],
        PlayAudioCue::InventoryDrop => &[
            "Ak_Play_UI_Inventory_Drop_Item",
            "Ak_Play_Obj_Drop_Ammo",
            "Ak_Play_Obj_Pickup_Pistol",
            "Ak_Play_UI_Generic_Back",
        ],
        PlayAudioCue::UiClick => &[
            "Ak_Play_UI_Generic_InGame_Select",
            "Ak_Play_UI_Generic_Confirm",
            "Ak_Play_UI_Generic_InGame_Movement",
        ],
        PlayAudioCue::SanctuaryAmbience => &[
            "Ak_Play_map_Sanctuary_Wind_Soft_01_lp",
            "Ak_Play_map_Sanctuary_amb_Gun_Stairs",
            "Ak_Play_map_Sanct_amb_Roland_entrance_01_lp",
            "Ak_Play_map_Sanctuary_amb_Roland_WaitRm",
        ],
        PlayAudioCue::ShieldDepleted => &[
            "Ak_Play_UI_Shield_Power_Down",
            "Ak_Play_UI_Shield_Impact",
        ],
        PlayAudioCue::ShieldRechargeStart => &[
            "Ak_Play_UI_Shield_Power_Up",
            "Ak_Play_FX_Player_Shield_Nova_Power_On",
        ],
        PlayAudioCue::ShieldFull => &[
            "Ak_Play_UI_Shield_Confirm",
            "Ak_Play_UI_Shield_Booster",
        ],
        PlayAudioCue::CritHit => &[
            "Ak_Play_FX_Assassin_Bore_Impact",
            "Ak_Play_Mon_Loader_Damage_Critical",
            "Ak_Play_UI_Shield_Roid_Buff_Hit",
        ],
        PlayAudioCue::EnemyHit => &[
            "Ak_Play_Imp_Bullets",
            "Ak_Play_Imp_Axe_Flesh",
            "Ak_Play_wep_melee_BladedWeap_hit",
        ],
        PlayAudioCue::EnemyDeath => &[
            "Ak_Play_Gib_Explosion",
            "Ak_Play_Imp_BodyFall",
            "Ak_Play_Mon_Loader_Death_Impact",
        ],
        PlayAudioCue::FfylEnter => &[
            "Ak_Play_UI_Alert_CoOp_Buddy_Down",
            "Ak_Play_FX_Player_Down_State",
        ],
        PlayAudioCue::SecondWind => &[
            "Ak_Play_UI_HUD_Second_Wind",
            "Ak_Play_UI_HUD_Active_Ready",
        ],
        PlayAudioCue::RespawnWarp => &[
            "Ak_Play_Portal_Enter",
            "Ak_Play_FX_Death_and_Dying_Materialization_3D",
            "Ak_Play_UI_Inventory_FX_Player_Rez",
        ],
        PlayAudioCue::MissionAccept => &[
            "Ak_Play_UI_HUD_New_MIssion",
            "Ak_Play_UI_Accept_Mission_03",
        ],
        PlayAudioCue::MissionObjective => &[
            "Ak_Play_UI_HUD_Objective_Increment",
            "Ak_Play_UI_HUD_Objective_Success",
            "Ak_Play_UI_HUD_New_Objective",
        ],
        PlayAudioCue::MissionComplete => &[
            "Ak_Play_UI_HUD_Mission_Complete",
            "Ak_Play_UI_Mission_Reward",
        ],
        PlayAudioCue::LevelUp => &[
            "Ak_Play_UI_Alert_Level_Up",
            "Ak_Play_UI_Badass_Rank_Up",
        ],
        PlayAudioCue::SkillSpend => &[
            "Ak_Play_UI_Skills_Buy_Point_1",
            "Ak_Play_UI_Skills_Buy_Action_Ability",
            "Ak_Play_UI_Skills_Buy_Point_2",
        ],
        PlayAudioCue::FastTravelOpen => &[
            "Ak_Play_UI_FastTravel_Open",
            "Ak_Play_Fast_Travel_Open",
            "Ak_Play_UI_HUD_FastTravel_Request",
        ],
        PlayAudioCue::PauseOpen => &[
            "Ak_Play_UI_Generic_InGame_SubMenu_Open",
            "Ak_Play_UI_BackMenu_Open_Main",
        ],
        PlayAudioCue::PauseClose => &[
            "Ak_Play_UI_Generic_InGame_Close",
            "Ak_Play_UI_BackMenu_Close_Main",
            "Ak_Play_UI_Generic_Back",
        ],
        PlayAudioCue::GrenadeThrow => &[
            "Ak_Play_Wep_Shotgun_Tediore_Reload_Throw",
            "Ak_Play_Wep_Rifle_Tediore_Reload_Throw",
            "Ak_Play_Mon_Loader_Grenade_Throw",
        ],
        PlayAudioCue::GrenadeBounce => &[
            "Ak_Play_Imp_Grenade_Rubber",
            "Ak_Play_Imp_Grenade_Roll",
        ],
        PlayAudioCue::GrenadeExplosion => &[
            "Ak_Play_Grenade_Explosion",
            "Ak_Play_Exp_Elemental_Explosive_LG",
            "Ak_Play_Exp_Elemental_Explosive_MED",
            "Ak_Play_Explosive_Blast_Large",
        ],
        PlayAudioCue::MeleeSwing => &[
            "Ak_Play_wep_melee_Maya_swing",
            "Ak_Play_Wep_Melee_Generic_Attack",
            "Ak_Play_wep_melee_Axton_swing",
            "Ak_Play_wep_melee_Zero_swing",
        ],
        PlayAudioCue::MeleeImpact => &[
            "Ak_Play_wep_melee_Maya_hit",
            "Ak_Play_wep_melee_BladedWeap_hit",
            "Ak_Play_wep_melee_Merc_impact",
            "Ak_Play_wep_melee_Axton_hit",
            "Ak_Play_wep_melee_Zero_hit",
        ],
        PlayAudioCue::HitmarkerNormal => &[
            "Ak_Play_Imp_Bullets",
            "Ak_Play_UI_Shield_Impact",
            "Ak_Play_UI_Generic_InGame_Select",
        ],
        PlayAudioCue::HitmarkerCrit => &[
            "Ak_Play_FX_Assassin_Bore_Impact",
            "Ak_Play_Mon_Loader_Damage_Critical",
            "Ak_Play_UI_Shield_Roid_Buff_Hit",
        ],
        PlayAudioCue::ActionSkillTurretDeploy => &[
            "Ak_Play_Wep_Soldier_Turret_Deploy",
            "Ak_Play_Wep_Soldier_Turret_Charge",
            "Ak_Play_Wep_Soldier_Turret_Release",
        ],
        PlayAudioCue::ActionSkillCloak => &[
            "Ak_Play_FX_Assassin_ActionSkill_Start",
            "Ak_Play_FX_Assassin_Deception_Ending",
        ],
        PlayAudioCue::FootstepSnow => &[
            "Ak_Play_Fs_Walk",
            "Ak_Play_Fs_Run",
        ],
        PlayAudioCue::FootstepMetal => &[
            "Ak_Play_Fs_Walk",
            "Ak_Play_Fs_Run",
        ],
        PlayAudioCue::FootstepDirt => &[
            "Ak_Play_Fs_Walk",
            "Ak_Play_Fs_Run",
        ],
        // Bank-verified menu & combat music stems (`Audio_Banks.pck`: `Menumap_SFX`, `BanditSlaughter_P_SFX`,
        // `CreatureSlaughter_P_SFX`, `RobotSlaughter_P_SFX`, `VOGChamber_P_SFX`), plus WF3 zone-music, NPC voice,
        // and scope-zoom cues.
        PlayAudioCue::MenumapMusic => &[
            "Ak_Play_Mus_MainMenu_100",
            "Ak_Play_Mus_Credits",
        ],
        PlayAudioCue::SanctuaryMusic => &[
            "Ak_Play_Music_Act1_Sanctuary",
            "Ak_Play_map_Sanctuary_Wind_Soft_01_lp",
        ],
        PlayAudioCue::GlacialMusic => &[
            "Ak_Play_Music_Act1_Glacial",
        ],
        // Bank-verified in `SouthernShelf_P_SFX` (`SouthernShelf_Audio.upk` `WillowSeqAct_ConfigureLevelMusic_1`);
        // Glacial music and Southern Shelf / Glacial wind-ocean ambience provide graceful fallbacks when absent
        // in synthetic packs or until interactive `MusicSwitchCntr` (HIRC kind 12) decoding lands (**UNVERIFIED**).
        PlayAudioCue::SouthernShelfMusic => &[
            "Ak_Play_Music_Act1_Southern_Shelf",
            "Ak_Play_Music_Act1_Glacial",
            "Ak_Play_Map_Southern_Shelf_Oceanic_02",
            "Ak_Play_Amb_Wind_Med_01",
            "Ak_Play_Amb_Map_Glacial_Wind_Blizzard",
        ],
        PlayAudioCue::GlacialAmbience => &[
            "Ak_Play_Amb_Map_Glacial_Wind_Blizzard",
            "Ak_Play_Amb_Wind_Blizzard_01",
            "Ak_Play_Amb_Wind_Blizzard_02",
            "Ak_Play_Map_Glacial_Wind_Blizzard_Start",
        ],
        PlayAudioCue::CombatMusic => &[
            "Ak_Play_Mus_Slaughter_Bandit_126",
            "Ak_Play_Mus_Slaughter_Creature",
            "Ak_Play_Mus_Slaughter_Hyperion",
            "Ak_Play_Mus_VoG_Chamber_Com_130",
        ],
        PlayAudioCue::NpcVoiceMarcus => &[
            "Ak_Play_VOCT_Marcus_Quest_New",
            "Ak_Play_VOCT_Marcus_Quest_During",
            "Ak_Play_VOCT_Marcus_Quest_No_New",
            "Ak_Play_VOCT_Marcus_Quest_UI_Idle",
            "Ak_Play_VOSQ_RockPaperGeno_01_EchoX_Marcus",
        ],
        PlayAudioCue::NpcVoiceMoxxi => &[
            "Ak_Play_VOCT_Moxxi_Quest_New",
            "Ak_Play_VOCT_Moxxi_Quest_During",
            "Ak_Play_VOCT_Moxxi_Quest_No_New",
            "Ak_Play_VOCT_Moxxi_Idle",
        ],
        PlayAudioCue::NpcVoiceScooter => &[
            "Ak_Play_VOCT_Scooter_Quest_During",
            "Ak_Play_VOCT_Scooter_Quest_New",
            "Ak_Play_VOCT_Scooter_Quest_No_New",
            "Ak_Play_VOCT_Scooter_Idle",
        ],
        PlayAudioCue::NpcVoiceClaptrap => &[
            "Ak_Play_VOCT_Claptrap_Quest_New",
            "Ak_Play_VOCT_Claptrap_Quest_During",
            "Ak_Play_VOCT_Claptrap_Quest_No_New",
            "Ak_Play_VOCT_Claptrap_Quest_UI_Idle",
            "Ak_Play_VOCT_Claptrap_Idle",
        ],
        PlayAudioCue::NpcVoiceRoland => &[
            "Ak_Play_VOCT_Roland_Quest_New",
            "Ak_Play_VOCT_Roland_Quest_During",
            "Ak_Play_VOCT_Roland_Quest_No_New",
            "Ak_Play_VOCT_Roland_Idle",
        ],
        PlayAudioCue::NpcVoiceLilith => &[
            "Ak_Play_VOCT_Lilith_Quest_New",
            "Ak_Play_VOCT_Lilith_Quest_During",
            "Ak_Play_VOCT_Lilith_Quest_No_New",
            "Ak_Play_VOCT_Lilith_Idle",
        ],
        PlayAudioCue::ScopeZoomIn => &[
            "Ak_Play_Fol_Player_Weapon_Up",
            "Ak_Play_Wep_Scope_Zoom_In",
            "Ak_Play_Fol_Player_Zoom_In",
        ],
        PlayAudioCue::ScopeZoomOut => &[
            "Ak_Play_Fol_Player_Weapon_Down",
            "Ak_Play_Wep_Scope_Zoom_Out",
            "Ak_Play_Fol_Player_Zoom_Out",
            "Ak_Play_UI_Generic_InGame_Movement",
        ],
        // WD-6 UX/menu, weapon feel, reload-phase, and surface footstep cues (primary Wwise UI/weapon patterns +
        // bank-verified fallbacks; exact BL2 dry-fire/hover bindings remain UNVERIFIED against running game).
        PlayAudioCue::MenuHover => &[
            "Ak_Play_UI_Generic_InGame_Movement",
            "Ak_Play_UI_Generic_Movement",
            "Ak_Play_UI_BackMenu_Movement",
            "Ak_Play_UI_Volume_Tick",
        ],
        PlayAudioCue::MenuSelect => &[
            "Ak_Play_UI_Generic_InGame_Select",
            "Ak_Play_UI_Generic_Confirm",
            "Ak_Play_UI_BackMenu_Select",
        ],
        PlayAudioCue::MenuBack => &[
            "Ak_Play_UI_Generic_Back",
            "Ak_Play_UI_Generic_InGame_Close",
            "Ak_Play_UI_BackMenu_Close_Main",
        ],
        PlayAudioCue::MenuError => &[
            "Ak_Play_Obj_Button_Fail",
            "Ak_Play_UI_Vending_No_Money",
            "Ak_Play_UI_Fast_Travel_Invalid_Location",
            "Ak_Play_UI_Generic_Error",
        ],
        PlayAudioCue::WeaponDryFire => &[
            "Ak_Play_Wep_Pistol_Dahl_Action",
            "Ak_Play_Wep_Pistol_Vladof_Action",
            "Ak_Play_Obj_Button_Fail",
            "Ak_Play_Wep_Dry_Fire",
            "Ak_Play_Wep_Generic_Dry_Fire",
            "Ak_Play_Wep_Pistol_Dry_Fire",
            "Ak_Play_Wep_DryFire",
            "Ak_Play_UI_Generic_InGame_Movement",
        ],
        PlayAudioCue::ReloadMagOut => &[
            "Ak_Play_Wep_Pistol_Maliwan_Clip_Out",
            "Ak_Play_Wep_SMG_Dahl_Reload_Eject",
            "Ak_Play_Wep_Rifle_Dahl_Reload_Clip_Out",
        ],
        PlayAudioCue::ReloadMagIn => &[
            "Ak_Play_Wep_Pistol_Maliwan_Clip_In",
            "Ak_Play_Wep_SMG_Dahl_Reload_Insert",
            "Ak_Play_Wep_Rifle_Dahl_Reload_Clip_In",
        ],
        PlayAudioCue::ReloadBoltRack => &[
            "Ak_Play_Wep_Sniper_Jakobs_Reload_Bolt_Back",
            "Ak_Play_Wep_Sniper_Vladof_Reload_Bolt",
            "Ak_Play_Wep_Shotgun_Jakobs_Reload_Open",
            "Ak_Play_Fol_Player_Weapon_Up",
        ],
        PlayAudioCue::FootstepWood => &[
            "Ak_Play_Fs_Walk",
            "Ak_Play_Fs_Run",
        ],
        PlayAudioCue::FootstepIce => &[
            "Ak_Play_Fs_Walk",
            "Ak_Play_Fs_Run",
        ],
        PlayAudioCue::FootstepWater => &[
            "Ak_Play_Fs_Walk",
            "Ak_Play_Fs_Run",
        ],
        // P5-13 Glacial Eye-Rip / Bullymong / KD boss intro events verified in `Glacial_Dynamic.upk`
        // (`InterpData_11`, `InterpData_1`, `Anim_Glacial`, `Anim_Claptrap`), `Glacial_P_SFX`, and
        // `glacial_story_truth.json` (`kd_audio_events`: `Ak_Play_Mon_BMong_Rock_Impact`).
        PlayAudioCue::EyeRipCinematic => &[
            EYE_RIP_STOLEN_SFX,
            BULLYMONG_ICE_BREAK_SFX,
        ],
        PlayAudioCue::BullymongRoar => &[
            BULLYMONG_ROAR_SFX,
            "Ak_Play_Mon_BMong_Roar_Pound",
            "Ak_Play_Mon_BMong_Vox_Aggro_01",
        ],
        PlayAudioCue::BullymongIceSmash => &[
            BULLYMONG_ICE_BREAK_SFX,
            BULLYMONG_GROUND_POUND_SFX,
            "Ak_Play_Mon_BMong_Double_Pound_01",
            BULLYMONG_ROCK_IMPACT_SFX,
        ],
        PlayAudioCue::BullymongGrabTear => &[
            "Ak_Play_Mon_BMong_Grab_IcePick",
            "Ak_Play_Mon_BMong_Rock_Grab",
            "Ak_Play_Mon_BMong_Charge_Arms",
            "Ak_Play_Claptrap_Hit",
        ],
        PlayAudioCue::ClaptrapPanicSparks => &[
            "Ak_Play_CT_ServoShort_HighPerc",
            "Ak_Play_Claptrap_Hit",
            "Ak_Play_Claptrap_pneumatic",
            "Ak_Play_CT_ServoHeavy_Single_01",
            "Ak_Play_Fol_Claptrap_Impact_Ground",
        ],
        PlayAudioCue::BossIntroFreezeStinger => &[
            TITLECARD_SFX_KNUCKLE_DRAGGER,
            TITLECARD_FLAVORTEXT_SFX_KNUCKLE_DRAGGER,
            "Ak_Play_UI_HUD_Chapter_Stinger",
        ],
        // P5-13 Loot containers, ice piles, Eridium, XP, ECHO UI, and Fast Travel warp events verified in
        // `Glacial_P_SFX` / `Startup_SFX` (`Audio_Banks.pck`); exact UI/XP pairing stays UNVERIFIED in live game.
        PlayAudioCue::LootCrateOpen => &[
            "Ak_Play_Metal_Crate_Open",
            "Ak_Play_Cardboard_Open",
            "Ak_Play_Chest_Open_01",
            "Ak_Play_obj_Chest_Ammo_Open",
        ],
        PlayAudioCue::LootLockerOpen => &[
            "Ak_Play_Locker_Open",
            "Ak_Play_Hyperion_WeaponsLocker_open",
            "Ak_Play_Hyperion_AmmoLocker_open",
            "Ak_Play_Hyperion_Misc_Locker_Open",
        ],
        PlayAudioCue::LootIcePileBreak => &[
            "Ak_Play_Obj_BullyMong_Pile_Open",
            BULLYMONG_ICE_BREAK_SFX,
            "Ak_Play_Imp_Debris_Light",
        ],
        PlayAudioCue::PickupEridium => &[
            "Ak_Play_Obj_Pickup_Eridium",
            "Ak_Play_Obj_Pickup_Crystal",
            "Ak_Play_Obj_Pickup_Cash",
        ],
        PlayAudioCue::XpGain => &[
            "Ak_Play_UI_HUD_Token_Unlocked",
            "Ak_Play_UI_HUD_Challenge_Completed",
            "Ak_Play_UI_HUD_Objective_Increment",
            "Ak_Play_UI_Alert_CoOp_Ding",
        ],
        PlayAudioCue::EchoOpen => &[
            "Ak_Play_UI_BackMenu_Open_Main",
            "Ak_Play_UI_HUD_Initialize_Sequence",
            "Ak_Play_UI_Generic_InGame_SubMenu_Open",
        ],
        PlayAudioCue::EchoClose => &[
            "Ak_Play_UI_BackMenu_Close_Main",
            "Ak_Play_UI_Generic_InGame_Close",
            "Ak_Play_UI_Generic_Back",
        ],
        PlayAudioCue::EchoChirp => &[
            "Ak_Play_UI_Alert_CoOp_Ding",
            "Ak_Play_UI_BackMenu_Tab_Movement",
            "Ak_Play_UI_Generic_InGame_Select",
        ],
        PlayAudioCue::FastTravelWarp => &[
            "Ak_Play_Portal_Enter",
            "Ak_Play_UI_HUD_FastTravel_Request",
            "Ak_Play_UI_FastTravel_Open",
        ],
        // P5-13 Combat: shield impact (`Startup_SFX`), surface-switched `Play_Imp_Bullets` (`WillowGame_SFX`
        // `Ground_Textures` `SwitchCntr`: `PM_Flesh`, `PM_Metal_Solid`, `PM_Snow`, `PM_Ice`), and FFYL heartbeat
        // (`Startup_SFX` `Play_FX_Player_Down_State`).
        PlayAudioCue::ShieldHit => &[
            "Ak_Play_UI_Shield_Impact",
            "Ak_Play_UI_Player_Shield_Absorption",
            "Ak_Play_UI_Shield_Power_Down",
        ],
        PlayAudioCue::BulletImpactFlesh => &[
            "Ak_Play_Imp_Bullets",
            "Ak_Play_Imp_Axe_Flesh",
        ],
        PlayAudioCue::BulletImpactMetal => &[
            "Ak_Play_Imp_Bullets",
            "Ak_Play_Imp_Debris_Metal_Med",
        ],
        PlayAudioCue::BulletImpactSnow => &[
            "Ak_Play_Imp_Bullets",
        ],
        PlayAudioCue::BulletImpactIce => &[
            "Ak_Play_Imp_Bullets",
        ],
        PlayAudioCue::FfylHeartbeat => &[
            "Ak_Play_FX_Player_Down_State",
            "Ak_Play_UI_Alert_CoOp_Buddy_Down",
        ],
        // Wave 10 critical low-health warning sting candidates (bank-verified stand-in; exact pairing UNVERIFIED).
        PlayAudioCue::LowHealthWarning => &[
            "Ak_Play_UI_Alert_CoOp_Buddy_Down",
            "Ak_Play_UI_Shield_Power_Down",
        ],
        // Wave 14 combat, shield, hitmarker, progression & hub cues (bank-verified Wwise events observed across
        // core + first-hour packages; pairs with procedural synth fallbacks; exact gameplay pairing UNVERIFIED).
        PlayAudioCue::HitmarkerShield => &[
            "Ak_Play_UI_Shield_Impact",
            "Ak_Play_Imp_Bullets",
        ],
        PlayAudioCue::HitmarkerBlocked => &[
            "Ak_Play_Imp_Debris_Metal_Med",
            "Ak_Play_Imp_Bullets",
        ],
        PlayAudioCue::ShieldAbsorb => &[
            "Ak_Play_UI_Player_Shield_Absorption",
            "Ak_Play_UI_Shield_Confirm",
        ],
        PlayAudioCue::ShieldSpikeZap => &[
            "Ak_Play_FX_Player_Shield_Spike_Shock",
            "Ak_Play_FX_Player_Shield_Spike_Fire",
            "Ak_Play_FX_Player_Shield_Spike_Corrosive",
            "Ak_Play_FX_Player_Shield_Spike_Explosive",
            "Ak_Play_FX_Player_Shield_Nova_Power_On",
        ],
        PlayAudioCue::ShieldBoosterDrop => &[
            "Ak_Play_UI_Shield_Booster",
            "Ak_Play_Obj_Drop_Ammo",
        ],
        PlayAudioCue::RiotShieldRicochet => &[
            "Ak_Play_Imp_Debris_Metal_Med",
            "Ak_Play_veh_BT_wep_Saw_blade_deflect",
            "Ak_Play_Imp_Bullets",
        ],
        PlayAudioCue::FlyntFlameGrateWhoosh => &[
            "Ak_Play_Amb_Fire_Medium_04",
            "Ak_Play_Exp_Elemental_Explosive_MED",
        ],
        PlayAudioCue::LevelUpFanfare => &[
            "Ak_Play_UI_Alert_Level_Up",
            "Ak_Play_UI_Badass_Rank_Up",
        ],
        PlayAudioCue::BadassRankUp => &[
            "Ak_Play_UI_Badass_Rank_Up",
            "Ak_Play_UI_HUD_Token_Unlocked",
            "Ak_Play_UI_Alert_Level_Up",
        ],
        PlayAudioCue::ChallengeCompleted => &[
            "Ak_Play_UI_HUD_Challenge_Completed",
            "Ak_Play_UI_HUD_Objective_Success",
            "Ak_Play_UI_HUD_Token_Unlocked",
        ],
        PlayAudioCue::SlotMachineSpin => &[
            "Ak_Play_Obj_SlotMachine_Pull_Lever",
            "Ak_Play_Obj_SlotMachine_Spin_End",
            "Ak_Play_UI_Generic_InGame_Movement",
        ],
        PlayAudioCue::SlotMachineJackpot => &[
            "Ak_Play_Obj_SlotMachine_Jackpot_Fanfare",
            "Ak_Play_Obj_SlotMachine_Jackpot_Gunshots",
            "Ak_Play_UI_Mission_Reward",
        ],
        PlayAudioCue::GoldenChestOpen => &[
            "Ak_Play_Chest_Open_01",
            "Ak_Play_HyperionChest_Open",
            "Ak_Play_UI_Mission_Reward",
        ],
        PlayAudioCue::MoxxiTipChime => &[
            "Ak_Play_Ep5_Moxxi_Tip_Jar",
            "Ak_Play_Obj_Pickup_Cash",
            "Ak_Play_UI_Vending_Buy",
        ],
        // Wave 20 combat, elemental barrel, Phaselock skill, badass/psycho & Quick-Change hub cues
        // (bank-verified Wwise events observed across core + first-hour packages; pairs with procedural
        // synth fallbacks; exact gameplay pairing UNVERIFIED).
        PlayAudioCue::BarrelLeakHiss => &[
            "Ak_Play_Mon_Loader_Hot_Tank_Leak",
            "Ak_Play_Amb_Obj_Pipe_Steam_01",
            "Ak_Play_Amb_Obj_Pipe_Steam_02",
        ],
        PlayAudioCue::BarrelDetonateElemental => &[
            "Ak_Play_Exp_Elemental_Explosive_MED",
            "Ak_Play_Exp_Elemental_Incendiary_MED",
            "Ak_Play_Exp_Grenade_Explosive",
        ],
        PlayAudioCue::PileSmash => &[
            "Ak_Play_Obj_BullyMong_Pile_Open",
            "Ak_Play_Imp_Debris_Barrel",
        ],
        PlayAudioCue::PhaselockConvergePull => &[
            "Ak_Play_FX_Player_Phaselock_Loop",
            "Ak_Play_FX_Player_Phaselock_Activate",
        ],
        PlayAudioCue::PhaselockRuinBurst => &[
            "Ak_Play_FX_Maya_Ruin",
            "Ak_Play_Exp_Elemental_Slag_MED",
        ],
        PlayAudioCue::SweetReleaseHealOrb => &[
            "Ak_Play_Obj_Pickup_Health",
            "Ak_Play_UI_Shield_Confirm",
        ],
        PlayAudioCue::CloudKillAcid => &[
            "Ak_Play_FX_Siren_CloudKill",
            "Ak_Play_Exp_Elemental_Corrosive_SM",
            "Ak_Play_FX_Elemental_Corrosive_StatusEffect_lp",
        ],
        PlayAudioCue::QuickChangeChime => &[
            "Ak_Play_UI_Customization_Open",
            "Ak_Play_UI_Generic_InGame_Select",
            "Ak_Play_UI_HUD_Token_Unlocked",
        ],
        PlayAudioCue::SkillRespecWhoosh => &[
            "Ak_Play_UI_Customization_Reset_Skills",
            "Ak_Play_UI_Alert_Level_Up",
        ],
        PlayAudioCue::BadassEnemySpawnHorn => &[
            "Ak_Play_UI_Badass_Rank_Up",
            "Ak_Play_Mon_BMong_Vox_Roar",
        ],
        PlayAudioCue::SuicidePsychoBeep => &[
            "Ak_Play_Wep_Grenade_Suicide_Timer",
            "Ak_Play_Seq_Ep07_bomb_beep",
            "Ak_Play_UI_Alert_CoOp_Ding",
        ],
        // Wave 24 combat feedback candidate events (bank-verified stand-ins; exact pairing UNVERIFIED).
        PlayAudioCue::CritHitDing => &[
            "Ak_Play_Mon_Loader_Damage_Critical",
            "Ak_Play_UI_Alert_CoOp_Ding",
        ],
        PlayAudioCue::ShieldBreakShatter => &[
            "Ak_Play_UI_Shield_Power_Down",
            "Ak_Play_Seq_Ep01_Bullymong_Ice_Break",
        ],
        PlayAudioCue::ShieldRechargeHum => &[
            "Ak_Play_UI_Shield_Power_Up",
            "Ak_Play_UI_Shield_Confirm",
        ],
        PlayAudioCue::LowHealthHeartbeat => &[
            "Ak_Play_FX_Player_Down_State",
            "Ak_Play_UI_Alert_CoOp_Buddy_Down",
        ],
        PlayAudioCue::BadassRankChime => &[
            "Ak_Play_UI_Badass_Rank_Up",
            "Ak_Play_UI_HUD_Token_Unlocked",
        ],
        PlayAudioCue::SecondWindSurge => &[
            "Ak_Play_UI_HUD_Second_Wind",
            "Ak_Play_UI_Alert_Level_Up",
        ],
        PlayAudioCue::KillSkillProc => &[
            "Ak_Play_UI_HUD_Token_Unlocked",
        ],
        PlayAudioCue::VendorBuybackChime => &[
            "Ak_Play_UI_Vending_Buy",
            "Ak_Play_UI_Generic_InGame_Select",
        ],
        PlayAudioCue::BoulderMidairShatter => &[
            "Ak_Play_Mon_BMong_Rock_Impact",
            "Ak_Play_Imp_Debris_Rock_Med",
        ],
    }
}

/// Default relative linear playback gain for `cue` (**UNVERIFIED** host stand-in mix levels).
///
/// Borderlands 2 mixes audio through Wwise buses, RTPC curves, distance attenuation, and voice ducking that are
/// not yet modelled; these linear gains prevent full-scale Vorbis SFX from clipping harshly on first listen.
pub const fn cue_default_gain(cue: PlayAudioCue) -> f32 {
    match cue {
        PlayAudioCue::WeaponFirePistol => 0.54,
        PlayAudioCue::WeaponFireSmg => 0.50,
        PlayAudioCue::WeaponFireAssaultRifle => 0.55,
        PlayAudioCue::WeaponFireShotgun => 0.58,
        PlayAudioCue::WeaponFireSniper => 0.58,
        PlayAudioCue::WeaponFireLauncher => 0.62,
        PlayAudioCue::WeaponReload => 0.46,
        PlayAudioCue::WeaponEquip => 0.45,
        PlayAudioCue::PhaselockCast => 0.60,
        PlayAudioCue::PhaselockLoop => 0.42,
        PlayAudioCue::PhaselockMiss => 0.56,
        PlayAudioCue::PhaselockEnd => 0.56,
        PlayAudioCue::Footstep => 0.22,
        PlayAudioCue::Jump => 0.28,
        PlayAudioCue::Land => 0.34,
        PlayAudioCue::DoorOpen => 0.48,
        PlayAudioCue::DoorClose => 0.48,
        PlayAudioCue::ChestOpen => 0.50,
        PlayAudioCue::PickupCash => 0.46,
        PlayAudioCue::PickupAmmo => 0.45,
        PlayAudioCue::PickupHealth => 0.46,
        PlayAudioCue::PickupWeapon => 0.46,
        PlayAudioCue::VendorOpen => 0.44,
        PlayAudioCue::VendorBuy => 0.45,
        PlayAudioCue::VendorSell => 0.45,
        PlayAudioCue::VendorDenied => 0.45,
        PlayAudioCue::VendorClose => 0.42,
        PlayAudioCue::InventoryOpen => 0.44,
        PlayAudioCue::InventoryClose => 0.42,
        PlayAudioCue::InventoryEquip => 0.45,
        PlayAudioCue::InventoryDrop => 0.44,
        PlayAudioCue::UiClick => 0.40,
        PlayAudioCue::SanctuaryAmbience => 0.18,
        PlayAudioCue::ShieldDepleted => 0.56,
        PlayAudioCue::ShieldRechargeStart => 0.46,
        PlayAudioCue::ShieldFull => 0.48,
        PlayAudioCue::CritHit => 0.54,
        PlayAudioCue::EnemyHit => 0.44,
        PlayAudioCue::EnemyDeath => 0.52,
        PlayAudioCue::FfylEnter => 0.62,
        PlayAudioCue::SecondWind => 0.62,
        PlayAudioCue::RespawnWarp => 0.58,
        PlayAudioCue::MissionAccept => 0.50,
        PlayAudioCue::MissionObjective => 0.48,
        PlayAudioCue::MissionComplete => 0.56,
        PlayAudioCue::LevelUp => 0.62,
        PlayAudioCue::SkillSpend => 0.48,
        PlayAudioCue::FastTravelOpen => 0.48,
        PlayAudioCue::PauseOpen => 0.44,
        PlayAudioCue::PauseClose => 0.42,
        PlayAudioCue::GrenadeThrow => 0.48,
        PlayAudioCue::GrenadeBounce => 0.42,
        PlayAudioCue::GrenadeExplosion => 0.64,
        PlayAudioCue::MeleeSwing => 0.48,
        PlayAudioCue::MeleeImpact => 0.54,
        PlayAudioCue::HitmarkerNormal => 0.42,
        PlayAudioCue::HitmarkerCrit => 0.56,
        PlayAudioCue::ActionSkillTurretDeploy => 0.60,
        PlayAudioCue::ActionSkillCloak => 0.58,
        PlayAudioCue::FootstepSnow => 0.24,
        PlayAudioCue::FootstepMetal => 0.24,
        PlayAudioCue::FootstepDirt => 0.22,
        // WF3 zone music, Sanctuary NPC voice, and scope zoom stand-in gains (UNVERIFIED).
        PlayAudioCue::MenumapMusic => 0.28,
        PlayAudioCue::SanctuaryMusic => 0.24,
        PlayAudioCue::GlacialMusic => 0.18,
        PlayAudioCue::SouthernShelfMusic => 0.20,
        PlayAudioCue::GlacialAmbience => 0.42,
        PlayAudioCue::CombatMusic => 0.30,
        PlayAudioCue::NpcVoiceMarcus => 0.60,
        PlayAudioCue::NpcVoiceMoxxi => 0.60,
        PlayAudioCue::NpcVoiceScooter => 0.60,
        PlayAudioCue::NpcVoiceClaptrap => 0.60,
        PlayAudioCue::NpcVoiceRoland => 0.60,
        PlayAudioCue::NpcVoiceLilith => 0.60,
        PlayAudioCue::ScopeZoomIn => 0.36,
        PlayAudioCue::ScopeZoomOut => 0.34,
        // WD-6 menu/UI, weapon dry-fire, reload phase, and surface footstep stand-in gains (UNVERIFIED).
        PlayAudioCue::MenuHover => 0.30,
        PlayAudioCue::MenuSelect => 0.40,
        PlayAudioCue::MenuBack => 0.38,
        PlayAudioCue::MenuError => 0.45,
        PlayAudioCue::WeaponDryFire => 0.38,
        PlayAudioCue::ReloadMagOut => 0.44,
        PlayAudioCue::ReloadMagIn => 0.48,
        PlayAudioCue::ReloadBoltRack => 0.45,
        PlayAudioCue::FootstepWood => 0.24,
        PlayAudioCue::FootstepIce => 0.24,
        PlayAudioCue::FootstepWater => 0.26,
        // P5-13 Eye-Rip / loot / UI / bullet impact / shield / FFYL host stand-in gains (UNVERIFIED).
        PlayAudioCue::EyeRipCinematic => 0.78,
        PlayAudioCue::BullymongRoar => 0.66,
        PlayAudioCue::BullymongIceSmash => 0.68,
        PlayAudioCue::BullymongGrabTear => 0.62,
        PlayAudioCue::ClaptrapPanicSparks => 0.58,
        PlayAudioCue::BossIntroFreezeStinger => 0.74,
        PlayAudioCue::LootCrateOpen => 0.50,
        PlayAudioCue::LootLockerOpen => 0.50,
        PlayAudioCue::LootIcePileBreak => 0.54,
        PlayAudioCue::PickupEridium => 0.50,
        PlayAudioCue::XpGain => 0.42,
        PlayAudioCue::EchoOpen => 0.44,
        PlayAudioCue::EchoClose => 0.42,
        PlayAudioCue::EchoChirp => 0.40,
        PlayAudioCue::FastTravelWarp => 0.58,
        PlayAudioCue::ShieldHit => 0.50,
        PlayAudioCue::BulletImpactFlesh => 0.46,
        PlayAudioCue::BulletImpactMetal => 0.46,
        PlayAudioCue::BulletImpactSnow => 0.44,
        PlayAudioCue::BulletImpactIce => 0.46,
        PlayAudioCue::FfylHeartbeat => 0.56,
        PlayAudioCue::LowHealthWarning => 0.58,
        // Wave 14 combat, shield, hitmarker, progression & hub stand-in gains (UNVERIFIED).
        PlayAudioCue::HitmarkerShield => 0.50,
        PlayAudioCue::HitmarkerBlocked => 0.48,
        PlayAudioCue::ShieldAbsorb => 0.52,
        PlayAudioCue::ShieldSpikeZap => 0.54,
        PlayAudioCue::ShieldBoosterDrop => 0.48,
        PlayAudioCue::RiotShieldRicochet => 0.54,
        PlayAudioCue::FlyntFlameGrateWhoosh => 0.62,
        PlayAudioCue::LevelUpFanfare => 0.66,
        PlayAudioCue::BadassRankUp => 0.62,
        PlayAudioCue::ChallengeCompleted => 0.56,
        PlayAudioCue::SlotMachineSpin => 0.46,
        PlayAudioCue::SlotMachineJackpot => 0.64,
        PlayAudioCue::GoldenChestOpen => 0.60,
        PlayAudioCue::MoxxiTipChime => 0.50,
        // Wave 20 combat, barrel, Phaselock skill, badass/psycho & Quick-Change stand-in gains (UNVERIFIED).
        PlayAudioCue::BarrelLeakHiss => 0.48,
        PlayAudioCue::BarrelDetonateElemental => 0.66,
        PlayAudioCue::PileSmash => 0.50,
        PlayAudioCue::PhaselockConvergePull => 0.58,
        PlayAudioCue::PhaselockRuinBurst => 0.64,
        PlayAudioCue::SweetReleaseHealOrb => 0.52,
        PlayAudioCue::CloudKillAcid => 0.54,
        PlayAudioCue::QuickChangeChime => 0.48,
        PlayAudioCue::SkillRespecWhoosh => 0.56,
        PlayAudioCue::BadassEnemySpawnHorn => 0.68,
        PlayAudioCue::SuicidePsychoBeep => 0.60,
        // Wave 24 combat feedback stand-in gains (UNVERIFIED).
        PlayAudioCue::CritHitDing => 0.56,
        PlayAudioCue::ShieldBreakShatter => 0.60,
        PlayAudioCue::ShieldRechargeHum => 0.42,
        PlayAudioCue::LowHealthHeartbeat => 0.54,
        PlayAudioCue::BadassRankChime => 0.58,
        PlayAudioCue::SecondWindSurge => 0.64,
        PlayAudioCue::KillSkillProc => 0.50,
        PlayAudioCue::VendorBuybackChime => 0.46,
        PlayAudioCue::BoulderMidairShatter => 0.58,
    }
}

/// Minimum dedup/cooldown window (seconds) for rapid-fire Wave 14 / Wave 20 combat and hub cues so
/// shotgun pellets, rapid ricochets, elemental barrels, or repeated UI triggers never spam-stack
/// identical voices (**UNVERIFIED** host tuning).
///
/// Pre-Wave-14 cues return `0.0` for full backwards compatibility.
pub const fn cue_cooldown_sec(cue: PlayAudioCue) -> f32 {
    match cue {
        PlayAudioCue::HitmarkerShield | PlayAudioCue::HitmarkerBlocked | PlayAudioCue::CritHitDing => 0.035,
        PlayAudioCue::RiotShieldRicochet => 0.045,
        PlayAudioCue::PileSmash | PlayAudioCue::BoulderMidairShatter => 0.060,
        PlayAudioCue::ShieldAbsorb
        | PlayAudioCue::ShieldSpikeZap
        | PlayAudioCue::ShieldBoosterDrop
        | PlayAudioCue::SweetReleaseHealOrb => 0.080,
        PlayAudioCue::BarrelDetonateElemental | PlayAudioCue::SuicidePsychoBeep => 0.090,
        PlayAudioCue::PhaselockConvergePull | PlayAudioCue::PhaselockRuinBurst | PlayAudioCue::KillSkillProc => 0.100,
        PlayAudioCue::BarrelLeakHiss | PlayAudioCue::CloudKillAcid | PlayAudioCue::VendorBuybackChime => 0.120,
        PlayAudioCue::SlotMachineSpin
        | PlayAudioCue::MoxxiTipChime
        | PlayAudioCue::QuickChangeChime
        | PlayAudioCue::ShieldBreakShatter => 0.150,
        PlayAudioCue::ShieldRechargeHum => 0.200,
        PlayAudioCue::FlyntFlameGrateWhoosh | PlayAudioCue::SkillRespecWhoosh | PlayAudioCue::BadassRankChime => 0.250,
        PlayAudioCue::LevelUpFanfare
        | PlayAudioCue::BadassRankUp
        | PlayAudioCue::ChallengeCompleted
        | PlayAudioCue::SlotMachineJackpot
        | PlayAudioCue::GoldenChestOpen
        | PlayAudioCue::SecondWindSurge => 0.300,
        PlayAudioCue::LowHealthHeartbeat => 0.350,
        PlayAudioCue::BadassEnemySpawnHorn => 0.400,
        _ => 0.0,
    }
}

#[inline]
fn lcg_noise(state: &mut u32) -> f64 {
    *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    let u = ((*state >> 8) as f64) / 16_777_216.0;
    u * 2.0 - 1.0
}

#[inline]
fn synth_env_ad(t: f64, attack: f64, duration: f64) -> f64 {
    if t < 0.0 || t >= duration || duration <= 0.0 {
        return 0.0;
    }
    let a = if attack > 0.0 && t < attack {
        t / attack
    } else {
        1.0
    };
    let rem = ((duration - t) / (duration - attack).max(1e-6)).clamp(0.0, 1.0);
    a * rem * rem
}

/// Synthesizes a distinct, finite-clamped stereo `f32` fallback [`PcmClip`] for each of the 15
/// [`PlayAudioCue::WAVE14_SYNTH_CUES`], 12 [`PlayAudioCue::WAVE20_SYNTH_CUES`], and 10
/// [`PlayAudioCue::WAVE24_SYNTH_CUES`] when no installed Wwise bank event resolves (**UNVERIFIED**
/// pure-Rust procedural stand-in; zero external crates, zero panics).
///
/// Returns `None` for unsupported cues or when `sample_rate == 0`.
pub fn synthesize_cue_fallback_clip(cue: PlayAudioCue, sample_rate: u32) -> Option<PcmClip> {
    if sample_rate == 0 {
        return None;
    }
    let sr = sample_rate.clamp(8_000, 192_000);
    let duration_sec: f64 = match cue {
        PlayAudioCue::HitmarkerCrit => 0.085,
        PlayAudioCue::HitmarkerShield => 0.095,
        PlayAudioCue::HitmarkerBlocked => 0.090,
        PlayAudioCue::ShieldAbsorb => 0.140,
        PlayAudioCue::ShieldSpikeZap => 0.150,
        PlayAudioCue::ShieldBoosterDrop => 0.135,
        PlayAudioCue::RiotShieldRicochet => 0.185,
        PlayAudioCue::FlyntFlameGrateWhoosh => 0.380,
        PlayAudioCue::LevelUpFanfare => 0.520,
        PlayAudioCue::BadassRankUp => 0.420,
        PlayAudioCue::ChallengeCompleted => 0.340,
        PlayAudioCue::SlotMachineSpin => 0.320,
        PlayAudioCue::SlotMachineJackpot => 0.560,
        PlayAudioCue::GoldenChestOpen => 0.540,
        PlayAudioCue::MoxxiTipChime => 0.250,
        PlayAudioCue::BarrelLeakHiss => 0.340,
        PlayAudioCue::BarrelDetonateElemental => 0.460,
        PlayAudioCue::PileSmash => 0.220,
        PlayAudioCue::PhaselockCast => 0.320,
        PlayAudioCue::PhaselockConvergePull => 0.280,
        PlayAudioCue::PhaselockRuinBurst => 0.380,
        PlayAudioCue::SweetReleaseHealOrb => 0.260,
        PlayAudioCue::CloudKillAcid => 0.360,
        PlayAudioCue::QuickChangeChime => 0.240,
        PlayAudioCue::SkillRespecWhoosh => 0.400,
        PlayAudioCue::BadassEnemySpawnHorn => 0.520,
        PlayAudioCue::SuicidePsychoBeep => 0.140,
        PlayAudioCue::CritHitDing => 0.110,
        PlayAudioCue::ShieldBreakShatter => 0.260,
        PlayAudioCue::ShieldRechargeHum => 0.340,
        PlayAudioCue::LowHealthHeartbeat => 0.320,
        PlayAudioCue::BadassRankChime => 0.300,
        PlayAudioCue::SecondWindSurge => 0.480,
        PlayAudioCue::KillSkillProc => 0.180,
        PlayAudioCue::VendorBuybackChime => 0.210,
        PlayAudioCue::BoulderMidairShatter => 0.290,
        _ => return None,
    };
    let frames = ((duration_sec * f64::from(sr)).round() as usize).clamp(64, 96_000);
    let mut samples = Vec::with_capacity(frames * 2);
    let tau = std::f64::consts::TAU;
    let dt = 1.0 / f64::from(sr);
    let mut rng: u32 = 0x5EED_1401 ^ (cue as u32).wrapping_mul(0x9E37_79B9);
    let mut phase_a: f64 = 0.0;
    let mut phase_b: f64 = 0.0;
    let mut lp_state: f64 = 0.0;

    for i in 0..frames {
        let t = (i as f64) * dt;
        let (l, r): (f64, f64) = match cue {
            // Crisp high-pitched dual-harmonic crit chime (1760 Hz + 2637 Hz).
            PlayAudioCue::HitmarkerCrit => {
                let env = synth_env_ad(t, 0.002, duration_sec);
                let s = 0.58 * sin_f64(tau * 1760.0 * t)
                    + 0.32 * sin_f64(tau * 2637.0 * t)
                    + 0.10 * sin_f64(tau * 3520.0 * t);
                let v = s * env * 0.85;
                (v, v)
            }
            // Glassy metallic shield ping (1180 Hz + 1770 Hz with subtle FM shimmer).
            PlayAudioCue::HitmarkerShield => {
                let env = synth_env_ad(t, 0.003, duration_sec);
                let fm = 18.0 * sin_f64(tau * 340.0 * t);
                let s = 0.55 * sin_f64(tau * 1180.0 * t + fm * 0.02)
                    + 0.35 * sin_f64(tau * 1770.0 * t)
                    + 0.10 * cos_f64(tau * 2360.0 * t);
                let v = s * env * 0.82;
                (v * 0.98, v * 1.02)
            }
            // Dull low-mid armored clank (220 Hz + 311 Hz + damped metallic noise).
            PlayAudioCue::HitmarkerBlocked => {
                let env = synth_env_ad(t, 0.002, duration_sec);
                let n = lcg_noise(&mut rng);
                lp_state += 0.14 * (n - lp_state);
                let thud = 0.55 * sin_f64(tau * 220.0 * t)
                    + 0.30 * sin_f64(tau * 311.0 * t)
                    + 0.40 * lp_state;
                let v = thud * env * 0.80;
                (v, v)
            }
            // Rising energy gulp sweep (420 Hz -> 980 Hz).
            PlayAudioCue::ShieldAbsorb => {
                let frac = (t / duration_sec).clamp(0.0, 1.0);
                let freq = 420.0 + 560.0 * frac * frac;
                phase_a += tau * freq * dt;
                phase_b += tau * (freq * 1.5) * dt;
                let env = synth_env_ad(t, 0.012, duration_sec);
                let v = (0.65 * sin_f64(phase_a) + 0.35 * sin_f64(phase_b)) * env * 0.80;
                (v * 0.96, v * 1.04)
            }
            // Electric arc crackle (880 Hz buzz + high-passed noise + 2200 Hz snap).
            PlayAudioCue::ShieldSpikeZap => {
                let env = synth_env_ad(t, 0.002, duration_sec);
                let n = lcg_noise(&mut rng);
                lp_state += 0.25 * (n - lp_state);
                let hp = n - lp_state;
                let buzz = 0.45 * sin_f64(tau * 880.0 * t)
                    + 0.25 * sin_f64(tau * 2200.0 * t)
                    + 0.45 * hp;
                let v = buzz * env * 0.82;
                (v * 1.03, v * 0.97)
            }
            // Bouncy two-note crystalline booster chime (1320 Hz -> 990 Hz).
            PlayAudioCue::ShieldBoosterDrop => {
                let note1 = synth_env_ad(t, 0.003, 0.075) * sin_f64(tau * 1320.0 * t);
                let note2 = synth_env_ad(t - 0.050, 0.003, 0.085) * sin_f64(tau * 990.0 * (t - 0.050));
                let v = (note1 * 0.65 + note2 * 0.70) * 0.82;
                (v, v)
            }
            // High-velocity metallic bullet deflect whine (2400 Hz -> 780 Hz + 1480 Hz steel ring).
            PlayAudioCue::RiotShieldRicochet => {
                let frac = (t / duration_sec).clamp(0.0, 1.0);
                let inv = 1.0 - frac;
                let freq = 780.0 + 1620.0 * inv * inv;
                phase_a += tau * freq * dt;
                let env = synth_env_ad(t, 0.002, duration_sec);
                let ring = 0.28 * sin_f64(tau * 1480.0 * t) * synth_env_ad(t, 0.001, 0.11);
                let v = (0.68 * sin_f64(phase_a) * env + ring) * 0.84;
                (v * 1.05, v * 0.95)
            }
            // Low-passed roaring flame ignition sweep (filtered noise + sub-rumble swell).
            PlayAudioCue::FlyntFlameGrateWhoosh => {
                let frac = (t / duration_sec).clamp(0.0, 1.0);
                let swell = sin_f64(std::f64::consts::PI * frac);
                let n = lcg_noise(&mut rng);
                let cutoff_alpha = 0.04 + 0.16 * swell;
                lp_state += cutoff_alpha * (n - lp_state);
                let rumble_freq = 110.0 - 45.0 * frac;
                phase_a += tau * rumble_freq * dt;
                let v = (0.72 * lp_state + 0.35 * sin_f64(phase_a)) * swell * 0.85;
                (v * 0.97, v * 1.03)
            }
            // Triumphant 4-note major arpeggio chord (C5, E5, G5, C6).
            PlayAudioCue::LevelUpFanfare => {
                let n0 = synth_env_ad(t, 0.008, 0.24) * sin_f64(tau * 523.25 * t);
                let n1 = synth_env_ad(t - 0.085, 0.008, 0.26) * sin_f64(tau * 659.25 * (t - 0.085));
                let n2 = synth_env_ad(t - 0.170, 0.008, 0.28) * sin_f64(tau * 783.99 * (t - 0.170));
                let n3 = synth_env_ad(t - 0.255, 0.010, 0.265)
                    * (0.7 * sin_f64(tau * 1046.50 * (t - 0.255))
                        + 0.3 * sin_f64(tau * 1567.98 * (t - 0.255)));
                let v = (n0 * 0.42 + n1 * 0.45 + n2 * 0.48 + n3 * 0.62) * 0.80;
                (v * 0.98, v * 1.02)
            }
            // Punchy brassy power-fifth fanfare (A4 -> E5 -> A5 with warm odd harmonics).
            PlayAudioCue::BadassRankUp => {
                let brass = |f: f64, tt: f64| -> f64 {
                    0.62 * sin_f64(tau * f * tt)
                        + 0.24 * sin_f64(tau * 2.0 * f * tt)
                        + 0.14 * sin_f64(tau * 3.0 * f * tt)
                };
                let n0 = synth_env_ad(t, 0.006, 0.16) * brass(440.0, t);
                let n1 = synth_env_ad(t - 0.10, 0.006, 0.18) * brass(659.25, t - 0.10);
                let n2 = synth_env_ad(t - 0.20, 0.008, 0.22) * brass(880.0, t - 0.20);
                let v = (n0 * 0.48 + n1 * 0.52 + n2 * 0.60) * 0.78;
                (v, v)
            }
            // Clean 3-note ascending chime (G5 -> B5 -> D6).
            PlayAudioCue::ChallengeCompleted => {
                let n0 = synth_env_ad(t, 0.005, 0.14) * sin_f64(tau * 783.99 * t);
                let n1 = synth_env_ad(t - 0.085, 0.005, 0.16) * sin_f64(tau * 987.77 * (t - 0.085));
                let n2 = synth_env_ad(t - 0.170, 0.006, 0.17) * sin_f64(tau * 1174.66 * (t - 0.170));
                let v = (n0 * 0.48 + n1 * 0.52 + n2 * 0.62) * 0.80;
                (v * 1.02, v * 0.98)
            }
            // Rapid mechanical reel clicks/ticks decelerating gently across 320 ms.
            PlayAudioCue::SlotMachineSpin => {
                let tick_period = 0.036 + 0.024 * (t / duration_sec);
                let local_t = t % tick_period;
                let click_env = synth_env_ad(local_t, 0.001, 0.012);
                let n = lcg_noise(&mut rng);
                let v = (0.55 * sin_f64(tau * 1400.0 * local_t) + 0.45 * n) * click_env * 0.76;
                (v, v)
            }
            // Sparkling cascading coin/bell jackpot arpeggio (C6, E6, G6, B6, C7).
            PlayAudioCue::SlotMachineJackpot => {
                let notes = [
                    (0.00, 1046.50),
                    (0.07, 1318.51),
                    (0.14, 1567.98),
                    (0.21, 1975.53),
                    (0.28, 2093.00),
                ];
                let mut sum = 0.0;
                for &(start, freq) in &notes {
                    let lt = t - start;
                    if lt >= 0.0 {
                        let e = synth_env_ad(lt, 0.004, 0.28);
                        sum += e * (0.72 * sin_f64(tau * freq * lt) + 0.28 * sin_f64(tau * freq * 2.0 * lt));
                    }
                }
                let l_out = (sum * 0.36).clamp(-1.0, 1.0);
                let r_out = (sum * 0.36 * (0.95 + 0.05 * sin_f64(tau * 12.0 * t))).clamp(-1.0, 1.0);
                (l_out, r_out)
            }
            // Hydraulic latch thump + shimmering golden chord swell (D4, F#4, A4, D5, A5).
            PlayAudioCue::GoldenChestOpen => {
                let latch = synth_env_ad(t, 0.003, 0.09) * sin_f64(tau * 145.0 * t) * 0.55;
                let swell_t = (t - 0.06).max(0.0);
                let swell = synth_env_ad(swell_t, 0.06, 0.48);
                let chord = 0.26 * sin_f64(tau * 293.66 * swell_t)
                    + 0.24 * sin_f64(tau * 369.99 * swell_t)
                    + 0.24 * sin_f64(tau * 440.00 * swell_t)
                    + 0.26 * sin_f64(tau * 587.33 * swell_t)
                    + 0.18 * sin_f64(tau * 880.00 * swell_t);
                let v = (latch + chord * swell * 0.65).clamp(-1.0, 1.0);
                (v * 0.98, v * 1.02)
            }
            // Warm classy bell/coin clink (G6 + C7 with gentle shimmer).
            PlayAudioCue::MoxxiTipChime => {
                let vib = 1.0 + 0.004 * sin_f64(tau * 8.0 * t);
                let b1 = synth_env_ad(t, 0.003, 0.18) * sin_f64(tau * 1567.98 * vib * t);
                let b2 = synth_env_ad(t - 0.045, 0.003, 0.205) * sin_f64(tau * 2093.00 * (t - 0.045));
                let v = (b1 * 0.52 + b2 * 0.58) * 0.80;
                (v * 1.02, v * 0.98)
            }
            // Pressurized barrel leak hiss (high-passed noise + modulating valve whistle).
            PlayAudioCue::BarrelLeakHiss => {
                let frac = (t / duration_sec).clamp(0.0, 1.0);
                let env = synth_env_ad(t, 0.020, duration_sec);
                let n = lcg_noise(&mut rng);
                lp_state += 0.22 * (n - lp_state);
                let hp = n - lp_state;
                let whistle_hz = 2_800.0 + 320.0 * sin_f64(tau * 6.5 * t);
                phase_a += tau * whistle_hz * dt;
                let v = (0.68 * hp + 0.22 * sin_f64(phase_a)) * env * 0.78;
                let pan_mod = 0.06 * sin_f64(tau * 9.0 * frac);
                (v * (1.0 - pan_mod), v * (1.0 + pan_mod))
            }
            // Elemental barrel detonation (deep sub-drop + low-passed blast + elemental sizzle).
            PlayAudioCue::BarrelDetonateElemental => {
                let frac = (t / duration_sec).clamp(0.0, 1.0);
                let inv = 1.0 - frac;
                let sub_hz = 38.0 + 102.0 * inv * inv;
                phase_a += tau * sub_hz * dt;
                let n = lcg_noise(&mut rng);
                lp_state += (0.05 + 0.18 * inv) * (n - lp_state);
                let blast_env = synth_env_ad(t, 0.004, duration_sec);
                let sizzle = 0.24 * sin_f64(tau * (1_850.0 + 380.0 * n) * t)
                    * synth_env_ad(t - 0.02, 0.015, 0.34);
                let v = (0.58 * sin_f64(phase_a) + 0.56 * lp_state) * blast_env + sizzle;
                let clamped = (v * 0.86).clamp(-1.0, 1.0);
                (clamped * 0.98, clamped * 1.02)
            }
            // Crunchy pile/ice/skag-mound smash (staggered shatter knocks + band-limited crunch).
            PlayAudioCue::PileSmash => {
                let n = lcg_noise(&mut rng);
                lp_state += 0.26 * (n - lp_state);
                let crunch = lp_state * synth_env_ad(t, 0.002, duration_sec);
                let k0 = synth_env_ad(t, 0.002, 0.065) * sin_f64(tau * 185.0 * t);
                let k1 = synth_env_ad(t - 0.032, 0.002, 0.070) * sin_f64(tau * 290.0 * (t - 0.032));
                let k2 = synth_env_ad(t - 0.068, 0.002, 0.080) * sin_f64(tau * 410.0 * (t - 0.068));
                let v = (0.58 * crunch + 0.42 * k0 + 0.32 * k1 + 0.24 * k2) * 0.82;
                (v * 1.03, v * 0.97)
            }
            // Siren Phaselock cast (ethereal rising phase sweep + fifth harmonic chorus).
            PlayAudioCue::PhaselockCast => {
                let frac = (t / duration_sec).clamp(0.0, 1.0);
                let freq = 340.0 + 620.0 * frac * (2.0 - frac);
                phase_a += tau * freq * dt;
                phase_b += tau * (freq * 1.5) * dt;
                let env = synth_env_ad(t, 0.014, duration_sec);
                let l = (0.58 * sin_f64(phase_a) + 0.34 * sin_f64(phase_b + 0.25)) * env * 0.84;
                let r = (0.58 * sin_f64(phase_a + 0.18) + 0.34 * sin_f64(phase_b)) * env * 0.84;
                (l, r)
            }
            // Phaselock Converge singularity inward pull (vacuum whoosh + downward gravity implosion).
            PlayAudioCue::PhaselockConvergePull => {
                let frac = (t / duration_sec).clamp(0.0, 1.0);
                let inv = 1.0 - frac;
                let sweep_hz = 190.0 + 530.0 * inv * inv;
                phase_a += tau * sweep_hz * dt;
                let n = lcg_noise(&mut rng);
                lp_state += (0.06 + 0.20 * frac) * (n - lp_state);
                let swell = sin_f64(std::f64::consts::PI * frac);
                let snap = synth_env_ad(t - 0.19, 0.002, 0.07) * sin_f64(tau * 980.0 * (t - 0.19));
                let v = (0.52 * sin_f64(phase_a) + 0.45 * lp_state) * swell * 0.82 + snap * 0.45;
                (v * 0.96, v * 1.04)
            }
            // Phaselock Ruin multi-elemental burst (slag sub-boom + shock crackle + radiant chord).
            PlayAudioCue::PhaselockRuinBurst => {
                let frac = (t / duration_sec).clamp(0.0, 1.0);
                let inv = 1.0 - frac;
                let sub_hz = 62.0 + 118.0 * inv * inv;
                phase_a += tau * sub_hz * dt;
                let n = lcg_noise(&mut rng);
                lp_state += 0.28 * (n - lp_state);
                let hp = n - lp_state;
                let env = synth_env_ad(t, 0.004, duration_sec);
                let chord = 0.24 * sin_f64(tau * 523.25 * t)
                    + 0.22 * sin_f64(tau * 783.99 * t)
                    + 0.18 * sin_f64(tau * 1_174.66 * t);
                let v = (0.48 * sin_f64(phase_a) + 0.34 * hp + chord) * env * 0.86;
                (v * 1.04, v * 0.96)
            }
            // Sweet Release healing orb (warm ascending crystalline triad E5 -> A5 -> C#6).
            PlayAudioCue::SweetReleaseHealOrb => {
                let n0 = synth_env_ad(t, 0.006, 0.14) * sin_f64(tau * 659.25 * t);
                let n1 = synth_env_ad(t - 0.055, 0.006, 0.15) * sin_f64(tau * 880.0 * (t - 0.055));
                let n2 = synth_env_ad(t - 0.110, 0.008, 0.15)
                    * (0.72 * sin_f64(tau * 1_108.73 * (t - 0.110))
                        + 0.28 * sin_f64(tau * 2_217.46 * (t - 0.110)));
                let v = (n0 * 0.46 + n1 * 0.52 + n2 * 0.60) * 0.80;
                (v * 0.98, v * 1.02)
            }
            // Cloud Kill corrosive acid cloud (bubbling modulated sizzle + droplet pops).
            PlayAudioCue::CloudKillAcid => {
                let env = synth_env_ad(t, 0.015, duration_sec);
                let n = lcg_noise(&mut rng);
                lp_state += 0.18 * (n - lp_state);
                let bp = (n - lp_state) * (0.65 + 0.35 * sin_f64(tau * 19.0 * t));
                let bubble_period = 0.048;
                let lt = t % bubble_period;
                let b_freq = 640.0 + 720.0 * (lt / bubble_period);
                phase_a += tau * b_freq * dt;
                let bubble = synth_env_ad(lt, 0.002, 0.028) * sin_f64(phase_a);
                let v = (0.58 * bp + 0.42 * bubble) * env * 0.82;
                (v * 0.97, v * 1.03)
            }
            // Quick-Change customization station two-tone chime (A5 -> E6 with sparkle).
            PlayAudioCue::QuickChangeChime => {
                let n0 = synth_env_ad(t, 0.004, 0.12) * sin_f64(tau * 880.0 * t);
                let n1 = synth_env_ad(t - 0.065, 0.004, 0.175)
                    * (0.70 * sin_f64(tau * 1_318.51 * (t - 0.065))
                        + 0.30 * sin_f64(tau * 2_637.02 * (t - 0.065)));
                let v = (n0 * 0.50 + n1 * 0.62) * 0.80;
                (v * 1.02, v * 0.98)
            }
            // Skill tree respec sweeping energy reset whoosh + bright triad release.
            PlayAudioCue::SkillRespecWhoosh => {
                let frac = (t / duration_sec).clamp(0.0, 1.0);
                let arc = sin_f64(std::f64::consts::PI * frac);
                let sweep_hz = 260.0 + 680.0 * (1.0 - (2.0 * frac - 1.0).abs());
                phase_a += tau * sweep_hz * dt;
                let n = lcg_noise(&mut rng);
                lp_state += (0.05 + 0.22 * arc) * (n - lp_state);
                let triad_t = (t - 0.14).max(0.0);
                let triad_env = synth_env_ad(triad_t, 0.015, 0.26);
                let triad = (0.35 * sin_f64(tau * 440.0 * triad_t)
                    + 0.35 * sin_f64(tau * 554.37 * triad_t)
                    + 0.30 * sin_f64(tau * 659.25 * triad_t))
                    * triad_env;
                let v = ((0.44 * sin_f64(phase_a) + 0.40 * lp_state) * arc + 0.55 * triad) * 0.82;
                (v * 0.97, v * 1.03)
            }
            // Menacing low brass Badass spawn war-horn (110 Hz + 165 Hz + 220 Hz with slow vibrato).
            PlayAudioCue::BadassEnemySpawnHorn => {
                let frac = (t / duration_sec).clamp(0.0, 1.0);
                let vib = 1.0 + 0.012 * sin_f64(tau * 5.2 * t);
                let base_hz = (110.0 - 8.0 * frac) * vib;
                phase_a += tau * base_hz * dt;
                phase_b += tau * (base_hz * 1.5) * dt;
                let env = synth_env_ad(t, 0.045, duration_sec);
                let horn = 0.52 * sin_f64(phase_a)
                    + 0.28 * sin_f64(phase_b)
                    + 0.20 * sin_f64(2.0 * phase_a)
                    + 0.12 * sin_f64(3.0 * phase_a);
                let v = (horn * env * 0.84).clamp(-1.0, 1.0);
                (v * 0.99, v * 1.01)
            }
            // Urgent Suicide Psycho proximity/fuse double-beep (1980 Hz crisp dual pulse).
            PlayAudioCue::SuicidePsychoBeep => {
                let p0 = synth_env_ad(t, 0.002, 0.052);
                let p1 = synth_env_ad(t - 0.072, 0.002, 0.058);
                let tone = 0.72 * sin_f64(tau * 1_980.0 * t)
                    + 0.28 * sin_f64(tau * 3_960.0 * t);
                let v = tone * (p0 + p1) * 0.84;
                (v, v)
            }
            // Crisp crystalline critical-hit ding (C7 + G7 bell overtones + faint sparkle).
            PlayAudioCue::CritHitDing => {
                let env = synth_env_ad(t, 0.0015, duration_sec);
                let bell = 0.54 * sin_f64(tau * 2_093.00 * t)
                    + 0.30 * sin_f64(tau * 3_135.96 * t)
                    + 0.16 * sin_f64(tau * 4_186.01 * t);
                let l = bell * env * 0.86;
                let r = bell * env * 0.82 * (0.96 + 0.04 * cos_f64(tau * 24.0 * t));
                (l, r)
            }
            // Glassy shield-break shatter (descending energy drop + high-passed shard burst + tinks).
            PlayAudioCue::ShieldBreakShatter => {
                let frac = (t / duration_sec).clamp(0.0, 1.0);
                let inv = 1.0 - frac;
                let drop_hz = 190.0 + 1_430.0 * inv * inv;
                phase_a += tau * drop_hz * dt;
                let n = lcg_noise(&mut rng);
                lp_state += 0.22 * (n - lp_state);
                let hp = n - lp_state;
                let shard0 = synth_env_ad(t - 0.015, 0.001, 0.075) * sin_f64(tau * 3_200.0 * t);
                let shard1 = synth_env_ad(t - 0.055, 0.001, 0.085) * sin_f64(tau * 2_480.0 * t);
                let env = synth_env_ad(t, 0.002, duration_sec);
                let l = (0.48 * sin_f64(phase_a) + 0.42 * hp) * env + 0.28 * shard0;
                let r = (0.48 * sin_f64(phase_a + 0.22) + 0.42 * hp) * env + 0.28 * shard1;
                (l * 0.82, r * 0.82)
            }
            // Warm rising shield-recharge hum (180 Hz -> 420 Hz with octave chorus detune).
            PlayAudioCue::ShieldRechargeHum => {
                let frac = (t / duration_sec).clamp(0.0, 1.0);
                let hum_hz = 180.0 + 240.0 * frac * (1.8 - 0.8 * frac);
                phase_a += tau * hum_hz * dt;
                phase_b += tau * (hum_hz * 2.005) * dt;
                let swell = sin_f64(std::f64::consts::PI * frac);
                let l = (0.62 * sin_f64(phase_a) + 0.34 * sin_f64(phase_b)) * swell * 0.78;
                let r = (0.62 * sin_f64(phase_a + 0.20) + 0.34 * sin_f64(phase_b - 0.14)) * swell * 0.78;
                (l, r)
            }
            // Visceral low-health lub-dub double heartbeat thump (64 Hz + 56 Hz damped pulses).
            PlayAudioCue::LowHealthHeartbeat => {
                let lub_env = synth_env_ad(t, 0.012, 0.125);
                let dub_env = synth_env_ad(t - 0.155, 0.010, 0.140);
                let lub = lub_env * (0.78 * sin_f64(tau * 64.0 * t) + 0.22 * sin_f64(tau * 128.0 * t));
                let dub = dub_env * (0.76 * sin_f64(tau * 56.0 * (t - 0.155)) + 0.24 * sin_f64(tau * 112.0 * (t - 0.155)));
                let v = (lub * 0.90 + dub * 0.72) * 0.88;
                (v, v)
            }
            // Gleaming Badass Rank token chime (D5 -> A5 -> D6 bell triad).
            PlayAudioCue::BadassRankChime => {
                let n0 = synth_env_ad(t, 0.004, 0.16) * (0.74 * sin_f64(tau * 587.33 * t) + 0.26 * sin_f64(tau * 1_761.99 * t));
                let n1 = synth_env_ad(t - 0.070, 0.004, 0.18) * (0.74 * sin_f64(tau * 880.00 * (t - 0.070)) + 0.26 * sin_f64(tau * 2_640.00 * (t - 0.070)));
                let n2 = synth_env_ad(t - 0.140, 0.005, 0.16) * (0.76 * sin_f64(tau * 1_174.66 * (t - 0.140)) + 0.24 * sin_f64(tau * 2_349.32 * (t - 0.140)));
                let v = (n0 * 0.44 + n1 * 0.48 + n2 * 0.56) * 0.80;
                (v * 0.97, v * 1.03)
            }
            // Heroic Second Wind revival surge (rising power whoosh + E major chord bloom).
            PlayAudioCue::SecondWindSurge => {
                let frac = (t / duration_sec).clamp(0.0, 1.0);
                let sweep_hz = 130.0 + 390.0 * frac * frac;
                phase_a += tau * sweep_hz * dt;
                let n = lcg_noise(&mut rng);
                lp_state += (0.04 + 0.18 * frac) * (n - lp_state);
                let chord_t = (t - 0.09).max(0.0);
                let chord_env = synth_env_ad(chord_t, 0.045, 0.39);
                let chord = 0.28 * sin_f64(tau * 329.63 * chord_t)
                    + 0.25 * sin_f64(tau * 493.88 * chord_t)
                    + 0.25 * sin_f64(tau * 659.25 * chord_t)
                    + 0.22 * sin_f64(tau * 830.61 * chord_t);
                let swell = synth_env_ad(t, 0.025, duration_sec);
                let l = (0.36 * sin_f64(phase_a) + 0.26 * lp_state) * swell + 0.58 * chord * chord_env;
                let r = (0.36 * sin_f64(phase_a + 0.16) + 0.26 * lp_state) * swell + 0.58 * chord * chord_env;
                (l * 0.84, r * 0.84)
            }
            // Energetic Kill Skill proc activation snap (rising fifth chirp + harmonic tail).
            PlayAudioCue::KillSkillProc => {
                let frac = (t / duration_sec).clamp(0.0, 1.0);
                let freq = 740.0 + 740.0 * frac;
                phase_a += tau * freq * dt;
                phase_b += tau * (freq * 1.498) * dt;
                let env = synth_env_ad(t, 0.003, duration_sec);
                let snap = synth_env_ad(t, 0.001, 0.018) * lcg_noise(&mut rng) * 0.30;
                let l = (0.58 * sin_f64(phase_a) + 0.30 * sin_f64(phase_b)) * env + snap;
                let r = (0.58 * sin_f64(phase_a + 0.12) + 0.30 * sin_f64(phase_b - 0.12)) * env + snap;
                (l * 0.80, r * 0.80)
            }
            // Crisp vendor buyback register chime (mechanical latch click + C6 -> B6 coin ring).
            PlayAudioCue::VendorBuybackChime => {
                let click = synth_env_ad(t, 0.001, 0.015) * lcg_noise(&mut rng) * 0.38;
                let c0 = synth_env_ad(t - 0.012, 0.002, 0.110) * sin_f64(tau * 1_046.50 * (t - 0.012));
                let c1 = synth_env_ad(t - 0.068, 0.002, 0.140) * sin_f64(tau * 1_975.53 * (t - 0.068));
                let v = click + (c0 * 0.48 + c1 * 0.56) * 0.80;
                (v * 1.02, v * 0.98)
            }
            // Midair Bullymong boulder shatter (hard rock crack + cascading stone debris pops).
            PlayAudioCue::BoulderMidairShatter => {
                let n = lcg_noise(&mut rng);
                lp_state += 0.19 * (n - lp_state);
                let crack = (0.55 * sin_f64(tau * 145.0 * t) + 0.45 * n) * synth_env_ad(t, 0.002, 0.110);
                let d0 = synth_env_ad(t - 0.045, 0.002, 0.070) * sin_f64(tau * 340.0 * (t - 0.045));
                let d1 = synth_env_ad(t - 0.095, 0.002, 0.085) * sin_f64(tau * 260.0 * (t - 0.095));
                let debris = lp_state * synth_env_ad(t, 0.008, duration_sec) * 0.55;
                let l = (0.62 * crack + 0.30 * d0 + debris) * 0.82;
                let r = (0.62 * crack + 0.30 * d1 + debris) * 0.82;
                (l, r)
            }
            _ => (0.0, 0.0),
        };
        let fl = if l.is_finite() { (l as f32).clamp(-1.0, 1.0) } else { 0.0 };
        let fr = if r.is_finite() { (r as f32).clamp(-1.0, 1.0) } else { 0.0 };
        samples.push(fl);
        samples.push(fr);
    }

    Some(PcmClip {
        sample_rate: sr,
        channels: 2,
        samples,
    })
}

/// Preferred Wwise switch IDs (priority order) for resolving `cue` through bank-v62 `SwitchCntr` (`0x06`) objects.
///
/// - Player movement cues (`Footstep`, `Jump`, `Land`) select `FirstPerson` (`FirstOrThirdPerson`) plus `PM_Concrete`
///   (`Ground_Textures`), matching Sanctuary's `PhysMat_Concrete` pavement so footsteps play only clean concrete steps
///   instead of 147 mixed water/snow/mud/ice/flesh/3rd-person clips.
/// - All other player-centric cues prefer `FirstPerson`.
pub const fn cue_switches(cue: PlayAudioCue) -> &'static [u32] {
    match cue {
        PlayAudioCue::Footstep | PlayAudioCue::Jump | PlayAudioCue::Land => {
            &[SWITCH_FIRST_PERSON, SWITCH_PM_CONCRETE]
        }
        PlayAudioCue::FootstepSnow => &[SWITCH_FIRST_PERSON, SWITCH_PM_SNOW],
        PlayAudioCue::FootstepIce => &[SWITCH_FIRST_PERSON, SWITCH_PM_ICE],
        PlayAudioCue::FootstepMetal => &[SWITCH_FIRST_PERSON, SWITCH_PM_METAL_SOLID],
        PlayAudioCue::FootstepDirt => &[SWITCH_FIRST_PERSON, SWITCH_PM_DIRT],
        PlayAudioCue::FootstepWood => &[SWITCH_FIRST_PERSON, SWITCH_PM_WOOD],
        PlayAudioCue::FootstepWater => &[SWITCH_FIRST_PERSON, SWITCH_PM_WATER],
        // Verified `WillowGame_SFX` `Play_Imp_Bullets` `Ground_Textures` `SwitchCntr` material branches.
        PlayAudioCue::EnemyHit | PlayAudioCue::BulletImpactFlesh => &[SWITCH_FIRST_PERSON, SWITCH_PM_FLESH],
        PlayAudioCue::BulletImpactMetal => &[SWITCH_FIRST_PERSON, SWITCH_PM_METAL_SOLID],
        PlayAudioCue::BulletImpactSnow => &[SWITCH_FIRST_PERSON, SWITCH_PM_SNOW],
        PlayAudioCue::BulletImpactIce => &[SWITCH_FIRST_PERSON, SWITCH_PM_ICE],
        PlayAudioCue::HitmarkerShield => &[SWITCH_FIRST_PERSON, SWITCH_PM_SHIELD],
        PlayAudioCue::HitmarkerBlocked | PlayAudioCue::RiotShieldRicochet => {
            &[SWITCH_FIRST_PERSON, SWITCH_PM_ARMOR]
        }
        PlayAudioCue::FlyntFlameGrateWhoosh
        | PlayAudioCue::BarrelLeakHiss
        | PlayAudioCue::BarrelDetonateElemental
        | PlayAudioCue::BadassEnemySpawnHorn
        | PlayAudioCue::SuicidePsychoBeep
        | PlayAudioCue::BoulderMidairShatter => &[],
        // Cinematic, monster, and Claptrap world/cutscene cues are not FirstPerson player foley.
        PlayAudioCue::EyeRipCinematic
        | PlayAudioCue::BullymongRoar
        | PlayAudioCue::BullymongIceSmash
        | PlayAudioCue::BullymongGrabTear
        | PlayAudioCue::ClaptrapPanicSparks
        | PlayAudioCue::BossIntroFreezeStinger => &[],
        // Zone music, map ambience, and NPC voice lines are not FirstPerson player foley (UNVERIFIED until confirmed in Wwise banks).
        PlayAudioCue::MenumapMusic
        | PlayAudioCue::SanctuaryMusic
        | PlayAudioCue::GlacialMusic
        | PlayAudioCue::SouthernShelfMusic
        | PlayAudioCue::GlacialAmbience
        | PlayAudioCue::CombatMusic
        | PlayAudioCue::NpcVoiceMarcus
        | PlayAudioCue::NpcVoiceMoxxi
        | PlayAudioCue::NpcVoiceScooter
        | PlayAudioCue::NpcVoiceClaptrap
        | PlayAudioCue::NpcVoiceRoland
        | PlayAudioCue::NpcVoiceLilith => &[],
        // Scope zoom SFX follow FirstPerson player weapon foley (UNVERIFIED).
        PlayAudioCue::ScopeZoomIn | PlayAudioCue::ScopeZoomOut => &[SWITCH_FIRST_PERSON],
        _ => &[SWITCH_FIRST_PERSON],
    }
}

/// Returns the Wwise `[FirstPerson, Ground_Textures]` switch pair for `surface`.
pub const fn surface_movement_switches(surface: FootstepSurface) -> &'static [u32] {
    match surface {
        FootstepSurface::Concrete => &[SWITCH_FIRST_PERSON, SWITCH_PM_CONCRETE],
        FootstepSurface::Snow => &[SWITCH_FIRST_PERSON, SWITCH_PM_SNOW],
        FootstepSurface::Ice => &[SWITCH_FIRST_PERSON, SWITCH_PM_ICE],
        FootstepSurface::Metal => &[SWITCH_FIRST_PERSON, SWITCH_PM_METAL_SOLID],
        FootstepSurface::Dirt => &[SWITCH_FIRST_PERSON, SWITCH_PM_DIRT],
        FootstepSurface::Wood => &[SWITCH_FIRST_PERSON, SWITCH_PM_WOOD],
        FootstepSurface::Water => &[SWITCH_FIRST_PERSON, SWITCH_PM_WATER],
    }
}

/// Surface-aware Wwise switch resolution for `cue`.
///
/// Routes [`PlayAudioCue::Jump`], [`PlayAudioCue::Land`], and generic [`PlayAudioCue::Footstep`] through the active
/// map's [`FootstepSurface`] (`PM_Snow`, `PM_Metal_Solid`, `PM_Dirt`, or `PM_Concrete`), while preserving explicit
/// surface-specific footstep cues and all other cues from [`cue_switches`].
pub const fn cue_switches_for_surface(cue: PlayAudioCue, surface: FootstepSurface) -> &'static [u32] {
    match cue {
        PlayAudioCue::Jump | PlayAudioCue::Land | PlayAudioCue::Footstep => {
            surface_movement_switches(surface)
        }
        _ => cue_switches(cue),
    }
}

/// Borderlands 2 weapon manufacturer classification for per-weapon Wwise event attribution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WeaponManufacturerAudio {
    Maliwan,
    Vladof,
    Jakobs,
    Hyperion,
    Dahl,
    Torgue,
    Bandit,
    Tediore,
    Unknown,
}

impl WeaponManufacturerAudio {
    /// Parses a manufacturer display string (e.g. `"Vladof"`, `"Bandit"`, `"Torgue"`) case-insensitively.
    pub fn parse(raw: &str) -> Self {
        let lower = raw.trim().to_ascii_lowercase();
        if lower.contains("maliwan") {
            Self::Maliwan
        } else if lower.contains("vladof") {
            Self::Vladof
        } else if lower.contains("jakobs") {
            Self::Jakobs
        } else if lower.contains("hyperion") {
            Self::Hyperion
        } else if lower.contains("dahl") {
            Self::Dahl
        } else if lower.contains("torgue") {
            Self::Torgue
        } else if lower.contains("bandit") || lower.contains("scav") || lower == "bt" {
            Self::Bandit
        } else if lower.contains("tediore") {
            Self::Tediore
        } else {
            Self::Unknown
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Maliwan => "Maliwan",
            Self::Vladof => "Vladof",
            Self::Jakobs => "Jakobs",
            Self::Hyperion => "Hyperion",
            Self::Dahl => "Dahl",
            Self::Torgue => "Torgue",
            Self::Bandit => "Bandit",
            Self::Tediore => "Tediore",
            Self::Unknown => "Unknown",
        }
    }
}

/// Compact weapon audio routing key extracted from [`LoadoutHudView`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WeaponAudioProfile {
    pub family: WeaponFamily,
    pub manufacturer: WeaponManufacturerAudio,
    pub is_etech: bool,
}

impl Default for WeaponAudioProfile {
    fn default() -> Self {
        Self {
            family: WeaponFamily::Pistol,
            manufacturer: WeaponManufacturerAudio::Unknown,
            is_etech: false,
        }
    }
}

impl WeaponAudioProfile {
    pub fn from_loadout_hud(hud: Option<&LoadoutHudView>) -> Self {
        let Some(hud) = hud else {
            return Self::default();
        };
        Self {
            family: hud.weapon_family,
            manufacturer: WeaponManufacturerAudio::parse(&hud.manufacturer),
            is_etech: is_etech_weapon(&hud.title, &hud.weapon_type, &hud.rarity_name),
        }
    }
}

/// Detects Borderlands 2 E-Tech (Alien barrel) weapons from HUD metadata (`title`, `weapon_type`, `rarity_name`).
///
/// Uses whole-word matching for canonical E-Tech barrel titles (`Dart`, `Spiker`, `Blaster`, `Splatgun`, `Railer`,
/// `PBFG`, `Topneaa`, `Moloko`, `Longbow`) plus substring checks for `"plasma caster"`, `"prazma"`, `"e-tech"`,
/// `"etech"`, and `"alien"` (**UNVERIFIED** host heuristic until barrel audio properties are read directly).
pub fn is_etech_weapon(title: &str, weapon_type: &str, rarity_name: &str) -> bool {
    let check_marker = |s: &str| {
        let lower = s.to_ascii_lowercase();
        lower.contains("e-tech")
            || lower.contains("etech")
            || lower.contains("e_tech")
            || lower.contains("alien")
            || lower.contains("plasma caster")
            || lower.contains("prazma")
    };
    if check_marker(rarity_name) || check_marker(weapon_type) || check_marker(title) {
        return true;
    }
    let lower_title = title.to_ascii_lowercase();
    for word in lower_title.split(|c: char| !c.is_ascii_alphanumeric()) {
        if matches!(
            word,
            "dart" | "spiker" | "blaster" | "splatgun" | "railer" | "pbfg" | "topneaa" | "moloko" | "longbow"
        ) {
            return true;
        }
    }
    false
}

/// Ordered verified BL2 Wwise firing `AkEvent` candidates for `(family, manufacturer, is_etech)`.
///
/// Every event name below was scanned from `Startup.upk` and verified to resolve in `Startup_SFX` with a
/// `FirstOrThirdPerson` `SwitchCntr` (`FirstPerson` branch) and decode cleanly via `ww2ogg` + `lewton`.
pub const fn weapon_fire_candidates(
    family: WeaponFamily,
    manufacturer: WeaponManufacturerAudio,
    is_etech: bool,
) -> &'static [&'static str] {
    use WeaponManufacturerAudio as M;
    match family {
        WeaponFamily::Pistol => {
            if is_etech {
                match manufacturer {
                    M::Vladof => &["Ak_Play_Wep_Pistol_Alien_Shot", "Ak_Play_Wep_Pistol_Vladof_Shot"],
                    M::Maliwan => &["Ak_Play_Wep_Pistol_Alien_Shot", "Ak_Play_Wep_Pistol_Maliwan_Shot"],
                    M::Hyperion => &["Ak_Play_Wep_Pistol_Alien_Shot", "Ak_Play_Wep_Pistol_Hyperion_Shot"],
                    M::Dahl => &["Ak_Play_Wep_Pistol_Alien_Shot", "Ak_Play_Wep_Pistol_Dahl_Shot"],
                    M::Bandit => &["Ak_Play_Wep_Pistol_Alien_Shot", "Ak_Play_Wep_Pistol_BT_Shot"],
                    M::Tediore => &["Ak_Play_Wep_Pistol_Alien_Shot", "Ak_Play_Wep_Pistol_Tediore_Shot"],
                    _ => &["Ak_Play_Wep_Pistol_Alien_Shot", "Ak_Play_Wep_Pistol_Maliwan_Shot"],
                }
            } else {
                match manufacturer {
                    M::Maliwan => &["Ak_Play_Wep_Pistol_Maliwan_Shot"],
                    M::Vladof => &["Ak_Play_Wep_Pistol_Vladof_Shot", "Ak_Play_Wep_Pistol_Maliwan_Shot"],
                    M::Jakobs => &["Ak_Play_Wep_Pistol_Jakobs_Shot", "Ak_Play_Wep_Pistol_Maliwan_Shot"],
                    M::Hyperion => &["Ak_Play_Wep_Pistol_Hyperion_Shot", "Ak_Play_Wep_Pistol_Maliwan_Shot"],
                    M::Dahl => &["Ak_Play_Wep_Pistol_Dahl_Shot", "Ak_Play_Wep_Pistol_Maliwan_Shot"],
                    M::Torgue => &["Ak_Play_Wep_Pistol_Torgue_Shot", "Ak_Play_Wep_Pistol_Maliwan_Shot"],
                    M::Bandit => &["Ak_Play_Wep_Pistol_BT_Shot", "Ak_Play_Wep_Pistol_Maliwan_Shot"],
                    M::Tediore => &["Ak_Play_Wep_Pistol_Tediore_Shot", "Ak_Play_Wep_Pistol_Maliwan_Shot"],
                    M::Unknown => cue_candidates(PlayAudioCue::WeaponFirePistol),
                }
            }
        }
        WeaponFamily::Smg => {
            if is_etech {
                &["Ak_Play_Wep_SMG_Alien_Shot_Short", "Ak_Play_Wep_SMG_Maliwan_Shot_Short"]
            } else {
                match manufacturer {
                    M::Maliwan => &["Ak_Play_Wep_SMG_Maliwan_Shot_Short", "Ak_Play_Wep_SMG_Dahl_Shot_Short"],
                    M::Dahl => &["Ak_Play_Wep_SMG_Dahl_Shot_Short"],
                    M::Hyperion => &["Ak_Play_Wep_SMG_Hyperion_Shot_Short", "Ak_Play_Wep_SMG_Dahl_Shot_Short"],
                    M::Bandit => &["Ak_Play_Wep_SMG_BT_Shot_Short", "Ak_Play_Wep_SMG_Dahl_Shot_Short"],
                    M::Tediore => &["Ak_Play_Wep_SMG_Tediore_Shot_Short", "Ak_Play_Wep_SMG_Dahl_Shot_Short"],
                    _ => cue_candidates(PlayAudioCue::WeaponFireSmg),
                }
            }
        }
        WeaponFamily::AssaultRifle => {
            if is_etech {
                &["Ak_Play_Wep_Rifle_Alien_Shot_Short", "Ak_Play_Wep_Rifle_Dahl_Shot"]
            } else {
                match manufacturer {
                    M::Dahl => &["Ak_Play_Wep_Rifle_Dahl_Shot"],
                    M::Vladof => &["Ak_Play_Wep_Rifle_Vladof_Shot_Short", "Ak_Play_Wep_Rifle_Dahl_Shot"],
                    M::Jakobs => &["Ak_Play_Wep_Rifle_Jakobs_Shot", "Ak_Play_Wep_Rifle_Dahl_Shot"],
                    M::Bandit => &["Ak_Play_Wep_Rifle_Bandit_Shot_Short", "Ak_Play_Wep_Rifle_Dahl_Shot"],
                    M::Torgue => &["Ak_Play_Wep_Rifle_Torgue_Shot_Long", "Ak_Play_Wep_Rifle_Dahl_Shot"],
                    _ => cue_candidates(PlayAudioCue::WeaponFireAssaultRifle),
                }
            }
        }
        WeaponFamily::Shotgun => {
            if is_etech {
                &["Ak_Play_Wep_Shotgun_Alien_Shot", "Ak_Play_Wep_Shotgun_Tediore_Shot"]
            } else {
                match manufacturer {
                    M::Tediore => &["Ak_Play_Wep_Shotgun_Tediore_Shot"],
                    M::Jakobs => &["Ak_Play_Wep_Shotgun_Jakobs_Shot", "Ak_Play_Wep_Shotgun_Tediore_Shot"],
                    M::Hyperion => &["Ak_Play_Wep_Shotgun_Hyperion_Shot", "Ak_Play_Wep_Shotgun_Tediore_Shot"],
                    M::Torgue => &["Ak_Play_Wep_Shotgun_Torgue_Shot", "Ak_Play_Wep_Shotgun_Tediore_Shot"],
                    M::Bandit => &["Ak_Play_Wep_Shotgun_BT_Shot", "Ak_Play_Wep_Shotgun_Tediore_Shot"],
                    _ => cue_candidates(PlayAudioCue::WeaponFireShotgun),
                }
            }
        }
        WeaponFamily::SniperRifle => {
            // BL2 has no separate Play_Wep_Sniper_Alien_Shot in Audio_Banks.pck; E-Tech railers prefer Maliwan's
            // energy sniper shot when manufacturer is unknown, or the manufacturer's verified sniper shot otherwise.
            match manufacturer {
                M::Jakobs => &["Ak_Play_wep_Sniper_Jakobs_shot"],
                M::Dahl => &["Ak_Play_wep_Sniper_Dahl_shot", "Ak_Play_wep_Sniper_Jakobs_shot"],
                M::Maliwan => &["Ak_Play_wep_Sniper_Maliwan_shot", "Ak_Play_wep_Sniper_Jakobs_shot"],
                M::Hyperion => &["Ak_Play_wep_Sniper_Hyperion_shot", "Ak_Play_wep_Sniper_Jakobs_shot"],
                M::Vladof => &["Ak_Play_wep_Sniper_Vladof_shot", "Ak_Play_wep_Sniper_Jakobs_shot"],
                _ if is_etech => &["Ak_Play_wep_Sniper_Maliwan_shot", "Ak_Play_wep_Sniper_Jakobs_shot"],
                _ => cue_candidates(PlayAudioCue::WeaponFireSniper),
            }
        }
        WeaponFamily::Launcher => {
            if is_etech {
                &["Ak_Play_Wep_Rocket_Launcher_Alien_Shot", "Ak_Play_Wep_Rocket_Launcher_Torgue_Shot"]
            } else {
                match manufacturer {
                    M::Torgue => &["Ak_Play_Wep_Rocket_Launcher_Torgue_Shot"],
                    M::Vladof => &[
                        "Ak_Play_Wep_Rocket_Launcher_Vladof_Shot",
                        "Ak_Play_Wep_Rocket_Launcher_Torgue_Shot",
                    ],
                    M::Maliwan => &[
                        "Ak_Play_Wep_Rocket_Launcher_Maliwan_Shot",
                        "Ak_Play_Wep_Rocket_Launcher_Torgue_Shot",
                    ],
                    M::Bandit => &[
                        "Ak_Play_Wep_Rocket_Launcher_BT_Shot",
                        "Ak_Play_Wep_Rocket_Launcher_Torgue_Shot",
                    ],
                    M::Tediore => &[
                        "Ak_Play_Wep_Rocket_Launcher_Tediore_Shot",
                        "Ak_Play_Wep_Rocket_Launcher_Torgue_Shot",
                    ],
                    _ => cue_candidates(PlayAudioCue::WeaponFireLauncher),
                }
            }
        }
    }
}

/// Ordered verified BL2 Wwise reload `AkEvent` candidates for `(family, manufacturer)`.
pub const fn weapon_reload_candidates(
    family: WeaponFamily,
    manufacturer: WeaponManufacturerAudio,
) -> &'static [&'static str] {
    use WeaponManufacturerAudio as M;
    match family {
        WeaponFamily::Pistol => match manufacturer {
            M::Maliwan => &["Ak_Play_Wep_Pistol_Maliwan_Clip_In", "Ak_Play_Wep_Pistol_Maliwan_Clip_Out"],
            M::Vladof => &["Ak_Play_Wep_Pistol_Vladof_Clip_In", "Ak_Play_Wep_Pistol_Vladof_Clip_Out"],
            M::Jakobs => &["Ak_Play_Wep_Pistol_Jakobs_Clip_In", "Ak_Play_Wep_Pistol_Maliwan_Clip_In"],
            M::Hyperion => &["Ak_Play_Wep_Pistol_Hyperion_Clip_In", "Ak_Play_Wep_Pistol_Hyperion_Clip_Out"],
            M::Dahl => &["Ak_Play_Wep_Pistol_Dahl_Clip_In", "Ak_Play_Wep_Pistol_Dahl_Clip_Out"],
            M::Torgue => &["Ak_Play_Wep_Pistol_Torgue_Clip_In", "Ak_Play_Wep_Pistol_Torgue_Cyl_Open"],
            M::Bandit => &["Ak_Play_Wep_Pistol_BT_Clip_In", "Ak_Play_Wep_Pistol_BT_Clip_Out"],
            M::Tediore => &["Ak_Play_Wep_Shotgun_Tediore_Reload_Throw", "Ak_Play_Wep_Pistol_Maliwan_Clip_In"],
            M::Unknown => &["Ak_Play_Wep_Pistol_Maliwan_Clip_In", "Ak_Play_Wep_Pistol_Maliwan_Clip_Out"],
        },
        WeaponFamily::Smg => match manufacturer {
            M::Maliwan => &["Ak_Play_Wep_SMG_Maliwan_Reload_Insert", "Ak_Play_Wep_SMG_Maliwan_Reload_Eject"],
            M::Dahl => &["Ak_Play_Wep_SMG_Dahl_Reload_Insert", "Ak_Play_Wep_SMG_Dahl_Reload_Eject"],
            M::Hyperion => &["Ak_Play_Wep_SMG_Hyperion_Reload_Insert", "Ak_Play_Wep_SMG_Hyperion_Reload_Eject"],
            M::Bandit => &["Ak_Play_Wep_SMG_BT_Reload_Insert", "Ak_Play_Wep_SMG_BT_Reload_Eject"],
            M::Tediore => &["Ak_Play_Wep_Rifle_Tediore_Reload_Throw", "Ak_Play_Wep_SMG_Dahl_Reload_Insert"],
            _ => &["Ak_Play_Wep_SMG_Dahl_Reload_Insert", "Ak_Play_Wep_SMG_Maliwan_Reload_Insert"],
        },
        WeaponFamily::AssaultRifle => match manufacturer {
            M::Dahl => &["Ak_Play_Wep_Rifle_Dahl_Reload_Clip_In", "Ak_Play_Wep_Rifle_Dahl_Reload_Clip_Out"],
            M::Vladof => &["Ak_Play_Wep_Rifle_Vladof_Reload_Clip_In", "Ak_Play_Wep_Rifle_Vladof_Reload_Clip_Out"],
            M::Jakobs => &["Ak_Play_Wep_Rifle_Jakobs_Reload_Clip_In", "Ak_Play_Wep_Rifle_Jakobs_Reload_Clip_Out"],
            M::Torgue => &["Ak_Play_Wep_Rifle_Torgue_Reload_Clip_In", "Ak_Play_Wep_Rifle_Torgue_Reload_Clip_Out"],
            M::Bandit => &["Ak_Play_Wep_Rifle_BT_Clip_In", "Ak_Play_Wep_Rifle_BT_Clip_Out"],
            M::Tediore => &["Ak_Play_Wep_Rifle_Tediore_Reload_Throw", "Ak_Play_Wep_Rifle_Tediore_Reload"],
            _ => &["Ak_Play_Wep_Rifle_Dahl_Reload_Clip_In", "Ak_Play_Wep_Rifle_Vladof_Reload_Clip_In"],
        },
        WeaponFamily::Shotgun => match manufacturer {
            M::Tediore => &["Ak_Play_Wep_Shotgun_Tediore_Reload_Throw", "Ak_Play_Wep_Shotgun_Tediore_Reload"],
            M::Jakobs => &["Ak_Play_Wep_Shotgun_Jakobs_Reload_Load", "Ak_Play_Wep_Shotgun_Jakobs_Reload_Open"],
            M::Hyperion => &[
                "Ak_Play_Wep_Shotgun_Hyperion_Reload_Insert",
                "Ak_Play_Wep_Shotgun_Hyperion_Reload_Eject",
            ],
            M::Torgue => &[
                "Ak_Play_Wep_Shotgun_Torgue_Reload_Insert",
                "Ak_Play_Wep_Shotgun_Torgue_Reload_Eject",
            ],
            M::Bandit => &["Ak_Play_Wep_Shotgun_BT_Reload_Insert", "Ak_Play_Wep_Shotgun_BT_Reload_Start"],
            _ => &["Ak_Play_Wep_Shotgun_Jakobs_Reload_Load", "Ak_Play_Wep_Shotgun_Hyperion_Reload_Insert"],
        },
        WeaponFamily::SniperRifle => match manufacturer {
            M::Jakobs => &[
                "Ak_Play_Wep_Sniper_Jakobs_Reload_Insert",
                "Ak_Play_Wep_Sniper_Jakobs_Reload_Bolt_Back",
            ],
            M::Dahl => &["Ak_Play_Wep_Sniper_Dahl_Reload_Eject", "Ak_Play_Wep_Sniper_Dahl_Reload_Insert"],
            M::Maliwan => &[
                "Ak_Play_Wep_Sniper_Reload_Maliwan_Insert",
                "Ak_Play_Wep_Sniper_Maliwan_Reload_Open",
            ],
            M::Hyperion => &[
                "Ak_Play_Wep_Sniper_Hyperion_Reload_Insert",
                "Ak_Play_Wep_Sniper_Hyperion_Reload_Eject",
            ],
            M::Vladof => &["Ak_Play_Wep_Sniper_Vladof_Reload_Insert", "Ak_Play_Wep_Sniper_Vladof_Reload_Bolt"],
            _ => &["Ak_Play_Wep_Sniper_Jakobs_Reload_Insert", "Ak_Play_Wep_Sniper_Vladof_Reload_Insert"],
        },
        WeaponFamily::Launcher => match manufacturer {
            M::Torgue => &[
                "Ak_Play_Wep_Rocket_Launcher_Torgue_Reload_Insert",
                "Ak_Play_Wep_Rocket_Launcher_Torgue_Reload_Eject",
            ],
            M::Vladof => &[
                "Ak_Play_Wep_Rocket_Launcher_Vladof_Reload_Insert",
                "Ak_Play_Wep_Rocket_Launcher_Vladof_Reload_Start",
            ],
            M::Maliwan => &[
                "Ak_Play_Wep_Rocket_Launcher_Maliwan_Reload_Load",
                "Ak_Play_Wep_Rocket_Launcher_Maliwan_Reload_Spin",
            ],
            M::Bandit => &[
                "Ak_Play_Wep_Rocket_Launcher_BT_Reload_Eject",
                "Ak_Play_Wep_Rocket_Launcher_BT_Reload_End",
            ],
            M::Tediore => &[
                "Ak_Play_Wep_Rocket_Launcher_Tediore_Reload_Throw",
                "Ak_Play_Wep_Rocket_Launcher_Tediore_Reload",
            ],
            _ => &[
                "Ak_Play_Wep_Rocket_Launcher_Torgue_Reload_Insert",
                "Ak_Play_Wep_Rocket_Launcher_Vladof_Reload_Insert",
            ],
        },
    }
}

/// Ordered verified BL2 Wwise reload `Clip_Out` / eject `AkEvent` candidates for `(family, manufacturer)`.
///
/// Every event name below was verified against installed `Audio_Banks.pck` (`Startup_SFX`).
pub const fn weapon_reload_clip_out_candidates(
    family: WeaponFamily,
    manufacturer: WeaponManufacturerAudio,
) -> &'static [&'static str] {
    use WeaponManufacturerAudio as M;
    match family {
        WeaponFamily::Pistol => match manufacturer {
            M::Maliwan => &["Ak_Play_Wep_Pistol_Maliwan_Clip_Out"],
            M::Vladof => &["Ak_Play_Wep_Pistol_Vladof_Clip_Out", "Ak_Play_Wep_Pistol_Maliwan_Clip_Out"],
            M::Jakobs => &["Ak_Play_Wep_Pistol_Jakobs_Cyl_Open", "Ak_Play_Wep_Pistol_Maliwan_Clip_Out"],
            M::Hyperion => &["Ak_Play_Wep_Pistol_Hyperion_Clip_Out", "Ak_Play_Wep_Pistol_Maliwan_Clip_Out"],
            M::Dahl => &["Ak_Play_Wep_Pistol_Dahl_Clip_Out", "Ak_Play_Wep_Pistol_Maliwan_Clip_Out"],
            M::Torgue => &["Ak_Play_Wep_Pistol_Torgue_Cyl_Open", "Ak_Play_Wep_Pistol_Maliwan_Clip_Out"],
            M::Bandit => &["Ak_Play_Wep_Pistol_BT_Clip_Out", "Ak_Play_Wep_Pistol_Maliwan_Clip_Out"],
            M::Tediore => &["Ak_Play_Wep_Shotgun_Tediore_Reload_Throw", "Ak_Play_Wep_Pistol_Maliwan_Clip_Out"],
            M::Unknown => &["Ak_Play_Wep_Pistol_Maliwan_Clip_Out"],
        },
        WeaponFamily::Smg => match manufacturer {
            M::Maliwan => &["Ak_Play_Wep_SMG_Maliwan_Reload_Eject", "Ak_Play_Wep_SMG_Dahl_Reload_Eject"],
            M::Dahl => &["Ak_Play_Wep_SMG_Dahl_Reload_Eject"],
            M::Hyperion => &["Ak_Play_Wep_SMG_Hyperion_Reload_Eject", "Ak_Play_Wep_SMG_Dahl_Reload_Eject"],
            M::Bandit => &["Ak_Play_Wep_SMG_BT_Reload_Eject", "Ak_Play_Wep_SMG_Dahl_Reload_Eject"],
            M::Tediore => &["Ak_Play_Wep_Rifle_Tediore_Reload_Throw", "Ak_Play_Wep_SMG_Dahl_Reload_Eject"],
            _ => &["Ak_Play_Wep_SMG_Dahl_Reload_Eject", "Ak_Play_Wep_SMG_Maliwan_Reload_Eject"],
        },
        WeaponFamily::AssaultRifle => match manufacturer {
            M::Dahl => &["Ak_Play_Wep_Rifle_Dahl_Reload_Clip_Out"],
            M::Vladof => &["Ak_Play_Wep_Rifle_Vladof_Reload_Clip_Out", "Ak_Play_Wep_Rifle_Dahl_Reload_Clip_Out"],
            M::Jakobs => &["Ak_Play_Wep_Rifle_Jakobs_Reload_Clip_Out", "Ak_Play_Wep_Rifle_Dahl_Reload_Clip_Out"],
            M::Torgue => &["Ak_Play_Wep_Rifle_Torgue_Reload_Clip_Out", "Ak_Play_Wep_Rifle_Dahl_Reload_Clip_Out"],
            M::Bandit => &["Ak_Play_Wep_Rifle_BT_Clip_Out", "Ak_Play_Wep_Rifle_Dahl_Reload_Clip_Out"],
            M::Tediore => &["Ak_Play_Wep_Rifle_Tediore_Reload_Throw", "Ak_Play_Wep_Rifle_Dahl_Reload_Clip_Out"],
            _ => &["Ak_Play_Wep_Rifle_Dahl_Reload_Clip_Out", "Ak_Play_Wep_Rifle_Vladof_Reload_Clip_Out"],
        },
        WeaponFamily::Shotgun => match manufacturer {
            M::Tediore => &["Ak_Play_Wep_Shotgun_Tediore_Reload_Throw"],
            M::Jakobs => &["Ak_Play_Wep_Shotgun_Jakobs_Reload_Open", "Ak_Play_Wep_Shotgun_Hyperion_Reload_Eject"],
            M::Hyperion => &[
                "Ak_Play_Wep_Shotgun_Hyperion_Reload_Eject",
                "Ak_Play_Wep_Shotgun_Jakobs_Reload_Open",
            ],
            M::Torgue => &[
                "Ak_Play_Wep_Shotgun_Torgue_Reload_Eject",
                "Ak_Play_Wep_Shotgun_Jakobs_Reload_Open",
            ],
            M::Bandit => &["Ak_Play_Wep_Shotgun_BT_Reload_Start", "Ak_Play_Wep_Shotgun_Jakobs_Reload_Open"],
            _ => &["Ak_Play_Wep_Shotgun_Jakobs_Reload_Open", "Ak_Play_Wep_Shotgun_Hyperion_Reload_Eject"],
        },
        WeaponFamily::SniperRifle => match manufacturer {
            M::Jakobs => &[
                "Ak_Play_Wep_Sniper_Jakobs_Reload_Bolt_Back",
                "Ak_Play_Wep_Sniper_Dahl_Reload_Eject",
            ],
            M::Dahl => &["Ak_Play_Wep_Sniper_Dahl_Reload_Eject"],
            M::Maliwan => &[
                "Ak_Play_Wep_Sniper_Maliwan_Reload_Open",
                "Ak_Play_Wep_Sniper_Dahl_Reload_Eject",
            ],
            M::Hyperion => &[
                "Ak_Play_Wep_Sniper_Hyperion_Reload_Eject",
                "Ak_Play_Wep_Sniper_Dahl_Reload_Eject",
            ],
            M::Vladof => &["Ak_Play_Wep_Sniper_Vladof_Reload_Bolt", "Ak_Play_Wep_Sniper_Dahl_Reload_Eject"],
            _ => &["Ak_Play_Wep_Sniper_Dahl_Reload_Eject", "Ak_Play_Wep_Sniper_Jakobs_Reload_Bolt_Back"],
        },
        WeaponFamily::Launcher => match manufacturer {
            M::Torgue => &["Ak_Play_Wep_Rocket_Launcher_Torgue_Reload_Eject"],
            M::Vladof => &[
                "Ak_Play_Wep_Rocket_Launcher_Vladof_Reload_Start",
                "Ak_Play_Wep_Rocket_Launcher_Torgue_Reload_Eject",
            ],
            M::Maliwan => &[
                "Ak_Play_Wep_Rocket_Launcher_Maliwan_Reload_Spin",
                "Ak_Play_Wep_Rocket_Launcher_Torgue_Reload_Eject",
            ],
            M::Bandit => &[
                "Ak_Play_Wep_Rocket_Launcher_BT_Reload_Eject",
                "Ak_Play_Wep_Rocket_Launcher_Torgue_Reload_Eject",
            ],
            M::Tediore => &[
                "Ak_Play_Wep_Rocket_Launcher_Tediore_Reload_Throw",
                "Ak_Play_Wep_Rocket_Launcher_Torgue_Reload_Eject",
            ],
            _ => &[
                "Ak_Play_Wep_Rocket_Launcher_Torgue_Reload_Eject",
                "Ak_Play_Wep_Rocket_Launcher_Vladof_Reload_Start",
            ],
        },
    }
}

/// Ordered verified BL2 Wwise reload `Clip_In` / insert `AkEvent` candidates for `(family, manufacturer)`.
///
/// Every event name below was verified against installed `Audio_Banks.pck` (`Startup_SFX`).
pub const fn weapon_reload_clip_in_candidates(
    family: WeaponFamily,
    manufacturer: WeaponManufacturerAudio,
) -> &'static [&'static str] {
    use WeaponManufacturerAudio as M;
    match family {
        WeaponFamily::Pistol => match manufacturer {
            M::Maliwan => &["Ak_Play_Wep_Pistol_Maliwan_Clip_In"],
            M::Vladof => &["Ak_Play_Wep_Pistol_Vladof_Clip_In", "Ak_Play_Wep_Pistol_Maliwan_Clip_In"],
            M::Jakobs => &["Ak_Play_Wep_Pistol_Jakobs_Clip_In", "Ak_Play_Wep_Pistol_Maliwan_Clip_In"],
            M::Hyperion => &["Ak_Play_Wep_Pistol_Hyperion_Clip_In", "Ak_Play_Wep_Pistol_Maliwan_Clip_In"],
            M::Dahl => &["Ak_Play_Wep_Pistol_Dahl_Clip_In", "Ak_Play_Wep_Pistol_Maliwan_Clip_In"],
            M::Torgue => &["Ak_Play_Wep_Pistol_Torgue_Clip_In", "Ak_Play_Wep_Pistol_Maliwan_Clip_In"],
            M::Bandit => &["Ak_Play_Wep_Pistol_BT_Clip_In", "Ak_Play_Wep_Pistol_Maliwan_Clip_In"],
            M::Tediore => &["Ak_Play_Wep_Shotgun_Tediore_Reload", "Ak_Play_Wep_Pistol_Maliwan_Clip_In"],
            M::Unknown => &["Ak_Play_Wep_Pistol_Maliwan_Clip_In"],
        },
        WeaponFamily::Smg => match manufacturer {
            M::Maliwan => &["Ak_Play_Wep_SMG_Maliwan_Reload_Insert", "Ak_Play_Wep_SMG_Dahl_Reload_Insert"],
            M::Dahl => &["Ak_Play_Wep_SMG_Dahl_Reload_Insert"],
            M::Hyperion => &["Ak_Play_Wep_SMG_Hyperion_Reload_Insert", "Ak_Play_Wep_SMG_Dahl_Reload_Insert"],
            M::Bandit => &["Ak_Play_Wep_SMG_BT_Reload_Insert", "Ak_Play_Wep_SMG_Dahl_Reload_Insert"],
            M::Tediore => &["Ak_Play_Wep_Rifle_Tediore_Reload", "Ak_Play_Wep_SMG_Dahl_Reload_Insert"],
            _ => &["Ak_Play_Wep_SMG_Dahl_Reload_Insert", "Ak_Play_Wep_SMG_Maliwan_Reload_Insert"],
        },
        WeaponFamily::AssaultRifle => match manufacturer {
            M::Dahl => &["Ak_Play_Wep_Rifle_Dahl_Reload_Clip_In"],
            M::Vladof => &["Ak_Play_Wep_Rifle_Vladof_Reload_Clip_In", "Ak_Play_Wep_Rifle_Dahl_Reload_Clip_In"],
            M::Jakobs => &["Ak_Play_Wep_Rifle_Jakobs_Reload_Clip_In", "Ak_Play_Wep_Rifle_Dahl_Reload_Clip_In"],
            M::Torgue => &["Ak_Play_Wep_Rifle_Torgue_Reload_Clip_In", "Ak_Play_Wep_Rifle_Dahl_Reload_Clip_In"],
            M::Bandit => &["Ak_Play_Wep_Rifle_BT_Clip_In", "Ak_Play_Wep_Rifle_Dahl_Reload_Clip_In"],
            M::Tediore => &["Ak_Play_Wep_Rifle_Tediore_Reload", "Ak_Play_Wep_Rifle_Dahl_Reload_Clip_In"],
            _ => &["Ak_Play_Wep_Rifle_Dahl_Reload_Clip_In", "Ak_Play_Wep_Rifle_Vladof_Reload_Clip_In"],
        },
        WeaponFamily::Shotgun => match manufacturer {
            M::Tediore => &["Ak_Play_Wep_Shotgun_Tediore_Reload"],
            M::Jakobs => &["Ak_Play_Wep_Shotgun_Jakobs_Reload_Load", "Ak_Play_Wep_Shotgun_Hyperion_Reload_Insert"],
            M::Hyperion => &[
                "Ak_Play_Wep_Shotgun_Hyperion_Reload_Insert",
                "Ak_Play_Wep_Shotgun_Jakobs_Reload_Load",
            ],
            M::Torgue => &[
                "Ak_Play_Wep_Shotgun_Torgue_Reload_Insert",
                "Ak_Play_Wep_Shotgun_Jakobs_Reload_Load",
            ],
            M::Bandit => &["Ak_Play_Wep_Shotgun_BT_Reload_Insert", "Ak_Play_Wep_Shotgun_Jakobs_Reload_Load"],
            _ => &["Ak_Play_Wep_Shotgun_Jakobs_Reload_Load", "Ak_Play_Wep_Shotgun_Hyperion_Reload_Insert"],
        },
        WeaponFamily::SniperRifle => match manufacturer {
            M::Jakobs => &["Ak_Play_Wep_Sniper_Jakobs_Reload_Insert"],
            M::Dahl => &["Ak_Play_Wep_Sniper_Dahl_Reload_Insert", "Ak_Play_Wep_Sniper_Jakobs_Reload_Insert"],
            M::Maliwan => &[
                "Ak_Play_Wep_Sniper_Reload_Maliwan_Insert",
                "Ak_Play_Wep_Sniper_Jakobs_Reload_Insert",
            ],
            M::Hyperion => &[
                "Ak_Play_Wep_Sniper_Hyperion_Reload_Insert",
                "Ak_Play_Wep_Sniper_Jakobs_Reload_Insert",
            ],
            M::Vladof => &["Ak_Play_Wep_Sniper_Vladof_Reload_Insert", "Ak_Play_Wep_Sniper_Jakobs_Reload_Insert"],
            _ => &["Ak_Play_Wep_Sniper_Jakobs_Reload_Insert", "Ak_Play_Wep_Sniper_Vladof_Reload_Insert"],
        },
        WeaponFamily::Launcher => match manufacturer {
            M::Torgue => &["Ak_Play_Wep_Rocket_Launcher_Torgue_Reload_Insert"],
            M::Vladof => &[
                "Ak_Play_Wep_Rocket_Launcher_Vladof_Reload_Insert",
                "Ak_Play_Wep_Rocket_Launcher_Torgue_Reload_Insert",
            ],
            M::Maliwan => &[
                "Ak_Play_Wep_Rocket_Launcher_Maliwan_Reload_Load",
                "Ak_Play_Wep_Rocket_Launcher_Torgue_Reload_Insert",
            ],
            M::Bandit => &[
                "Ak_Play_Wep_Rocket_Launcher_BT_Reload_End",
                "Ak_Play_Wep_Rocket_Launcher_Torgue_Reload_Insert",
            ],
            M::Tediore => &[
                "Ak_Play_Wep_Rocket_Launcher_Tediore_Reload",
                "Ak_Play_Wep_Rocket_Launcher_Torgue_Reload_Insert",
            ],
            _ => &[
                "Ak_Play_Wep_Rocket_Launcher_Torgue_Reload_Insert",
                "Ak_Play_Wep_Rocket_Launcher_Vladof_Reload_Insert",
            ],
        },
    }
}

/// Ordered verified BL2 Wwise weapon-equip `AkEvent` candidates for `family`.
pub const fn weapon_equip_candidates(family: WeaponFamily) -> &'static [&'static str] {
    match family {
        WeaponFamily::Pistol => &["Ak_Play_Obj_Pickup_Equip_Pistol"],
        WeaponFamily::Smg => &["Ak_Play_Obj_Pickup_Equip_SMG", "Ak_Play_Obj_Pickup_Equip_Pistol"],
        WeaponFamily::AssaultRifle => &["Ak_Play_Obj_Pickup_Equip_Rifle", "Ak_Play_Obj_Pickup_Equip_SMG"],
        WeaponFamily::Shotgun => &["Ak_Play_Obj_Pickup_Equip_Shotgun", "Ak_Play_Obj_Pickup_Equip_Rifle"],
        WeaponFamily::SniperRifle => &["Ak_Play_Obj_Pickup_Equip_Rifle", "Ak_Play_Obj_Pickup_Equip_Shotgun"],
        WeaponFamily::Launcher => &["Ak_Play_Obj_Pickup_Equip_RL", "Ak_Play_Obj_Pickup_Equip_Shotgun"],
    }
}

/// Discrete reload hand-animation phase for per-family / per-manufacturer reload audio selection
/// (**UNVERIFIED** host mapping to hand-animation phases).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReloadPhase {
    /// Magazine / cylinder eject or break-open phase.
    MagOut,
    /// Fresh magazine / shell insertion phase.
    MagIn,
    /// Final bolt rack, slide release, pump, or latch-close phase.
    BoltRack,
}

impl ReloadPhase {
    /// Maps this reload phase to its generic [`PlayAudioCue`] variant.
    pub const fn cue(self) -> PlayAudioCue {
        match self {
            Self::MagOut => PlayAudioCue::ReloadMagOut,
            Self::MagIn => PlayAudioCue::ReloadMagIn,
            Self::BoltRack => PlayAudioCue::ReloadBoltRack,
        }
    }

    /// Concise diagnostic label for this reload phase.
    pub const fn label(self) -> &'static str {
        match self {
            Self::MagOut => "mag_out",
            Self::MagIn => "mag_in",
            Self::BoltRack => "bolt_rack",
        }
    }
}

/// Ordered BL2 Wwise reload bolt-rack / slide / pump / latch-close `AkEvent` candidates for `(family, manufacturer)`
/// (**UNVERIFIED** primary bolt/slide patterns backed by bank-verified weapon-handling fallbacks).
pub const fn weapon_reload_bolt_rack_candidates(
    family: WeaponFamily,
    manufacturer: WeaponManufacturerAudio,
) -> &'static [&'static str] {
    use WeaponManufacturerAudio as M;
    match family {
        WeaponFamily::Pistol => match manufacturer {
            M::Jakobs => &[
                "Ak_Play_Wep_Pistol_Jakobs_Cyl_Close",
                "Ak_Play_Wep_Pistol_Jakobs_Cyl_Spin",
                "Ak_Play_Obj_Pickup_Equip_Pistol",
                "Ak_Play_Fol_Player_Weapon_Up",
            ],
            M::Torgue => &[
                "Ak_Play_Wep_Pistol_Torgue_Cyl_Close",
                "Ak_Play_Obj_Pickup_Equip_Pistol",
                "Ak_Play_Fol_Player_Weapon_Up",
            ],
            M::Maliwan => &[
                "Ak_Play_Wep_Pistol_Maliwan_Slide",
                "Ak_Play_Obj_Pickup_Equip_Pistol",
                "Ak_Play_Fol_Player_Weapon_Up",
            ],
            M::Vladof => &[
                "Ak_Play_Wep_Pistol_Vladof_Slide",
                "Ak_Play_Obj_Pickup_Equip_Pistol",
                "Ak_Play_Fol_Player_Weapon_Up",
            ],
            M::Hyperion => &[
                "Ak_Play_Wep_Pistol_Hyperion_Slide",
                "Ak_Play_Obj_Pickup_Equip_Pistol",
                "Ak_Play_Fol_Player_Weapon_Up",
            ],
            M::Dahl => &[
                "Ak_Play_Wep_Pistol_Dahl_Slide",
                "Ak_Play_Obj_Pickup_Equip_Pistol",
                "Ak_Play_Fol_Player_Weapon_Up",
            ],
            M::Bandit => &[
                "Ak_Play_Wep_Pistol_BT_Slide",
                "Ak_Play_Obj_Pickup_Equip_Pistol",
                "Ak_Play_Fol_Player_Weapon_Up",
            ],
            M::Tediore => &[
                "Ak_Play_Wep_Shotgun_Tediore_Reload",
                "Ak_Play_Obj_Pickup_Equip_Pistol",
            ],
            M::Unknown => &["Ak_Play_Obj_Pickup_Equip_Pistol", "Ak_Play_Fol_Player_Weapon_Up"],
        },
        WeaponFamily::Smg => match manufacturer {
            M::Dahl => &[
                "Ak_Play_Wep_SMG_Dahl_Reload_Bolt",
                "Ak_Play_Wep_SMG_Dahl_Reload_Cock",
                "Ak_Play_Obj_Pickup_Equip_SMG",
                "Ak_Play_Fol_Player_Weapon_Up",
            ],
            M::Maliwan => &[
                "Ak_Play_Wep_SMG_Maliwan_Reload_Close",
                "Ak_Play_Wep_SMG_Maliwan_Reload_Bolt",
                "Ak_Play_Obj_Pickup_Equip_SMG",
                "Ak_Play_Fol_Player_Weapon_Up",
            ],
            M::Hyperion => &[
                "Ak_Play_Wep_SMG_Hyperion_Reload_Bolt",
                "Ak_Play_Obj_Pickup_Equip_SMG",
                "Ak_Play_Fol_Player_Weapon_Up",
            ],
            M::Bandit => &[
                "Ak_Play_Wep_SMG_BT_Reload_Bolt",
                "Ak_Play_Obj_Pickup_Equip_SMG",
                "Ak_Play_Fol_Player_Weapon_Up",
            ],
            M::Tediore => &[
                "Ak_Play_Wep_Rifle_Tediore_Reload",
                "Ak_Play_Obj_Pickup_Equip_SMG",
            ],
            _ => &["Ak_Play_Obj_Pickup_Equip_SMG", "Ak_Play_Fol_Player_Weapon_Up"],
        },
        WeaponFamily::AssaultRifle => match manufacturer {
            M::Dahl => &[
                "Ak_Play_Wep_Rifle_Dahl_Reload_Bolt",
                "Ak_Play_Wep_Rifle_Dahl_Reload_Cock",
                "Ak_Play_Obj_Pickup_Equip_Rifle",
                "Ak_Play_Fol_Player_Weapon_Up",
            ],
            M::Vladof => &[
                "Ak_Play_Wep_Rifle_Vladof_Reload_Bolt",
                "Ak_Play_Wep_Rifle_Vladof_Reload_Cock",
                "Ak_Play_Obj_Pickup_Equip_Rifle",
                "Ak_Play_Fol_Player_Weapon_Up",
            ],
            M::Jakobs => &[
                "Ak_Play_Wep_Rifle_Jakobs_Reload_Bolt",
                "Ak_Play_Wep_Rifle_Jakobs_Reload_Cock",
                "Ak_Play_Obj_Pickup_Equip_Rifle",
                "Ak_Play_Fol_Player_Weapon_Up",
            ],
            M::Torgue => &[
                "Ak_Play_Wep_Rifle_Torgue_Reload_Bolt",
                "Ak_Play_Wep_Rifle_Torgue_Reload_Cock",
                "Ak_Play_Obj_Pickup_Equip_Rifle",
                "Ak_Play_Fol_Player_Weapon_Up",
            ],
            M::Bandit => &[
                "Ak_Play_Wep_Rifle_BT_Reload_Bolt",
                "Ak_Play_Obj_Pickup_Equip_Rifle",
                "Ak_Play_Fol_Player_Weapon_Up",
            ],
            M::Tediore => &[
                "Ak_Play_Wep_Rifle_Tediore_Reload",
                "Ak_Play_Obj_Pickup_Equip_Rifle",
            ],
            _ => &["Ak_Play_Obj_Pickup_Equip_Rifle", "Ak_Play_Fol_Player_Weapon_Up"],
        },
        WeaponFamily::Shotgun => match manufacturer {
            M::Jakobs => &[
                "Ak_Play_Wep_Shotgun_Jakobs_Reload_Close",
                "Ak_Play_Wep_Shotgun_Jakobs_Reload_Open",
                "Ak_Play_Obj_Pickup_Equip_Shotgun",
            ],
            M::Hyperion => &[
                "Ak_Play_Wep_Shotgun_Hyperion_Reload_Pump",
                "Ak_Play_Wep_Shotgun_Hyperion_Reload_Close",
                "Ak_Play_Obj_Pickup_Equip_Shotgun",
            ],
            M::Torgue => &[
                "Ak_Play_Wep_Shotgun_Torgue_Reload_Pump",
                "Ak_Play_Wep_Shotgun_Torgue_Reload_Close",
                "Ak_Play_Obj_Pickup_Equip_Shotgun",
            ],
            M::Bandit => &[
                "Ak_Play_Wep_Shotgun_BT_Reload_End",
                "Ak_Play_Wep_Shotgun_BT_Reload_Start",
                "Ak_Play_Obj_Pickup_Equip_Shotgun",
            ],
            M::Tediore => &[
                "Ak_Play_Wep_Shotgun_Tediore_Reload",
                "Ak_Play_Obj_Pickup_Equip_Shotgun",
            ],
            _ => &[
                "Ak_Play_Wep_Shotgun_Jakobs_Reload_Open",
                "Ak_Play_Obj_Pickup_Equip_Shotgun",
            ],
        },
        WeaponFamily::SniperRifle => match manufacturer {
            M::Jakobs => &[
                "Ak_Play_Wep_Sniper_Jakobs_Reload_Bolt_Forward",
                "Ak_Play_Wep_Sniper_Jakobs_Reload_Bolt_Back",
                "Ak_Play_Wep_Sniper_Vladof_Reload_Bolt",
            ],
            M::Vladof => &[
                "Ak_Play_Wep_Sniper_Vladof_Reload_Bolt",
                "Ak_Play_Wep_Sniper_Jakobs_Reload_Bolt_Back",
            ],
            M::Dahl => &[
                "Ak_Play_Wep_Sniper_Dahl_Reload_Bolt",
                "Ak_Play_Wep_Sniper_Vladof_Reload_Bolt",
                "Ak_Play_Wep_Sniper_Dahl_Reload_Insert",
            ],
            M::Maliwan => &[
                "Ak_Play_Wep_Sniper_Maliwan_Reload_Close",
                "Ak_Play_Wep_Sniper_Maliwan_Reload_Open",
                "Ak_Play_Wep_Sniper_Reload_Maliwan_Insert",
            ],
            M::Hyperion => &[
                "Ak_Play_Wep_Sniper_Hyperion_Reload_Bolt",
                "Ak_Play_Wep_Sniper_Hyperion_Reload_Insert",
                "Ak_Play_Wep_Sniper_Vladof_Reload_Bolt",
            ],
            _ => &[
                "Ak_Play_Wep_Sniper_Jakobs_Reload_Bolt_Back",
                "Ak_Play_Wep_Sniper_Vladof_Reload_Bolt",
            ],
        },
        WeaponFamily::Launcher => match manufacturer {
            M::Bandit => &[
                "Ak_Play_Wep_Rocket_Launcher_BT_Reload_End",
                "Ak_Play_Obj_Pickup_Equip_RL",
            ],
            M::Maliwan => &[
                "Ak_Play_Wep_Rocket_Launcher_Maliwan_Reload_Spin",
                "Ak_Play_Obj_Pickup_Equip_RL",
            ],
            M::Torgue => &[
                "Ak_Play_Wep_Rocket_Launcher_Torgue_Reload_End",
                "Ak_Play_Obj_Pickup_Equip_RL",
            ],
            M::Vladof => &[
                "Ak_Play_Wep_Rocket_Launcher_Vladof_Reload_End",
                "Ak_Play_Obj_Pickup_Equip_RL",
            ],
            M::Tediore => &[
                "Ak_Play_Wep_Rocket_Launcher_Tediore_Reload",
                "Ak_Play_Obj_Pickup_Equip_RL",
            ],
            _ => &[
                "Ak_Play_Wep_Rocket_Launcher_BT_Reload_End",
                "Ak_Play_Obj_Pickup_Equip_RL",
            ],
        },
    }
}

/// Ordered Wwise reload-phase `AkEvent` candidates for `(family, manufacturer, phase)` so reload audio matches
/// hand-animation phases (`MagOut`, `MagIn`, `BoltRack`; `BoltRack` primaries remain **UNVERIFIED**).
pub const fn weapon_reload_phase_candidates(
    family: WeaponFamily,
    manufacturer: WeaponManufacturerAudio,
    phase: ReloadPhase,
) -> &'static [&'static str] {
    match phase {
        ReloadPhase::MagOut => weapon_reload_clip_out_candidates(family, manufacturer),
        ReloadPhase::MagIn => weapon_reload_clip_in_candidates(family, manufacturer),
        ReloadPhase::BoltRack => weapon_reload_bolt_rack_candidates(family, manufacturer),
    }
}

/// Ordered dry-fire (empty magazine click) Wwise `AkEvent` candidates for `family` (**UNVERIFIED** primary names
/// with bank-verified `Startup_SFX` mechanical action/hammer/cock fallbacks ahead of `Ak_Play_Obj_Button_Fail`).
pub const fn weapon_dry_fire_candidates(family: WeaponFamily) -> &'static [&'static str] {
    match family {
        WeaponFamily::Pistol => &[
            "Ak_Play_Wep_Pistol_Dry_Fire",
            "Ak_Play_Wep_Dry_Fire",
            "Ak_Play_Wep_Pistol_Dahl_Action",
            "Ak_Play_Wep_Pistol_Vladof_Action",
            "Ak_Play_Obj_Button_Fail",
        ],
        WeaponFamily::Smg => &[
            "Ak_Play_Wep_SMG_Dry_Fire",
            "Ak_Play_Wep_Dry_Fire",
            "Ak_Play_Wep_SMG_Dahl_Reload_Cock",
            "Ak_Play_Obj_Button_Fail",
        ],
        WeaponFamily::AssaultRifle => &[
            "Ak_Play_Wep_Rifle_Dry_Fire",
            "Ak_Play_Wep_Dry_Fire",
            "Ak_Play_Wep_Rifle_Dahl_Reload_Hammerback",
            "Ak_Play_Obj_Button_Fail",
        ],
        WeaponFamily::Shotgun => &[
            "Ak_Play_Wep_Shotgun_Dry_Fire",
            "Ak_Play_Wep_Dry_Fire",
            "Ak_Play_Wep_Shotgun_Hyperion_Reload_Cock_Back",
            "Ak_Play_Obj_Button_Fail",
        ],
        WeaponFamily::SniperRifle => &[
            "Ak_Play_Wep_Sniper_Dry_Fire",
            "Ak_Play_Wep_Dry_Fire",
            "Ak_Play_Wep_Sniper_Jakobs_Reload_Hammer",
            "Ak_Play_Obj_Button_Fail",
        ],
        WeaponFamily::Launcher => &[
            "Ak_Play_Wep_Rocket_Launcher_Dry_Fire",
            "Ak_Play_Wep_Dry_Fire",
            "Ak_Play_Wep_Pistol_Torgue_Action",
            "Ak_Play_Obj_Button_Fail",
        ],
    }
}

/// Dynamically routes a Bullymong / Knuckle Dragger Eye-Rip animation or Matinee token to its [`PlayAudioCue`]
/// (zero hardcoded export indices; **UNVERIFIED** host token heuristic backed by cooked `Glacial_Dynamic.upk` /
/// `Glacial_P_SFX` Wwise events).
pub fn eye_rip_cue_for_token(token: &str) -> Option<PlayAudioCue> {
    let lower = token.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    if lower.contains("titlecard") || lower.contains("boss_intro") || lower.contains("freeze_stinger") {
        Some(PlayAudioCue::BossIntroFreezeStinger)
    } else if lower.contains("eye_stolen") || lower.contains("eye_rip") || lower.contains("eyerip") {
        Some(PlayAudioCue::EyeRipCinematic)
    } else if lower.contains("claptrap")
        || lower.contains("scream")
        || lower.contains("panic")
        || lower.contains("spark")
        || lower.contains("servo")
    {
        Some(PlayAudioCue::ClaptrapPanicSparks)
    } else if lower.contains("grab")
        || lower.contains("tear")
        || lower.contains("eye_pop")
        || lower.contains("eyepop")
        || lower.contains("rip")
    {
        Some(PlayAudioCue::BullymongGrabTear)
    } else if lower.contains("ice_break")
        || lower.contains("ice_smash")
        || lower.contains("slam")
        || lower.contains("pound")
        || lower.contains("rock_impact")
    {
        Some(PlayAudioCue::BullymongIceSmash)
    } else if lower.contains("roar") || lower.contains("aggro") || lower.contains("howl") {
        Some(PlayAudioCue::BullymongRoar)
    } else {
        None
    }
}

/// Dynamically routes a loot container / prop token (mesh, archetype, or interactive definition name) to its
/// corresponding loot-open [`PlayAudioCue`] (zero hardcoded export indices; **UNVERIFIED** host token heuristic).
pub fn loot_container_cue_for_token(token: &str) -> PlayAudioCue {
    let lower = token.trim().to_ascii_lowercase();
    if lower.contains("bullymongpile")
        || lower.contains("bullymong_pile")
        || lower.contains("ice_pile")
        || lower.contains("icepile")
        || lower.contains("skagpile")
        || lower.contains("pile")
    {
        PlayAudioCue::LootIcePileBreak
    } else if lower.contains("locker") || lower.contains("cabinet") || lower.contains("safe") {
        PlayAudioCue::LootLockerOpen
    } else if lower.contains("crate")
        || lower.contains("cardboard")
        || lower.contains("cashbox")
        || lower.contains("strongbox")
        || lower.contains("mailbox")
        || lower.contains("dumpster")
        || lower.contains("box")
    {
        PlayAudioCue::LootCrateOpen
    } else {
        PlayAudioCue::ChestOpen
    }
}

/// Dynamically routes an impact target surface, physical material, or enemy body token to its surface-switched
/// bullet-impact [`PlayAudioCue`] (`WillowGame_SFX` `Play_Imp_Bullets` `Ground_Textures` switch branches;
/// **UNVERIFIED** host token heuristic).
pub fn bullet_impact_cue_for_surface(surface_or_material: &str) -> PlayAudioCue {
    let lower = surface_or_material.trim().to_ascii_lowercase();
    if lower.contains("flesh")
        || lower.contains("bandit")
        || lower.contains("psycho")
        || lower.contains("marauder")
        || lower.contains("bullymong")
        || lower.contains("primalbeast")
        || lower.contains("skag")
        || lower.contains("creature")
    {
        PlayAudioCue::BulletImpactFlesh
    } else if lower.contains("metal")
        || lower.contains("loader")
        || lower.contains("robot")
        || lower.contains("hyperion")
        || lower.contains("armor")
        || lower.contains("steel")
        || lower.contains("iron")
        || lower.contains("turret")
    {
        PlayAudioCue::BulletImpactMetal
    } else if lower.contains("pm_ice")
        || lower.contains("physmat_ice")
        || lower.contains("frozen")
        || lower.contains("glacier")
        || lower.contains("icicle")
        || lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|t| t == "ice" || t == "icy")
    {
        PlayAudioCue::BulletImpactIce
    } else if lower.contains("snow") || lower.contains("glacial") || lower.contains("tundra") {
        PlayAudioCue::BulletImpactSnow
    } else {
        PlayAudioCue::EnemyHit
    }
}

/// Core frequent cues prewarmed at bridge startup `(cue, max_clips_per_event)`.
///
/// Starter weapon shots (5 sources each) are warmed in full so the very first trigger hits the decoded clip cache
/// in sub-millisecond time regardless of variation index; concrete footsteps + armor foley and hot combat/loot/UI
/// cues (`LevelUp`, `ChestOpen`, `MeleeSwing`, `MeleeImpact`, `HitmarkerNormal`, `HitmarkerCrit`) warm a bounded
/// interleaved slice so startup stays well within the clip cache budget (**UNVERIFIED** host budget).
pub const CORE_PREWARM_CUES: &[(PlayAudioCue, usize)] = &[
    (PlayAudioCue::WeaponFirePistol, 5),
    (PlayAudioCue::WeaponFireSmg, 2),
    (PlayAudioCue::WeaponFireAssaultRifle, 1),
    (PlayAudioCue::WeaponFireShotgun, 2),
    (PlayAudioCue::WeaponReload, 1),
    (PlayAudioCue::WeaponEquip, 1),
    (PlayAudioCue::Footstep, 6),
    (PlayAudioCue::FootstepSnow, 6),
    (PlayAudioCue::FootstepWood, 4),
    (PlayAudioCue::Jump, 6),
    (PlayAudioCue::Land, 6),
    (PlayAudioCue::DoorOpen, 1),
    (PlayAudioCue::DoorClose, 1),
    (PlayAudioCue::ChestOpen, 1),
    (PlayAudioCue::PickupCash, 1),
    (PlayAudioCue::PickupAmmo, 1),
    (PlayAudioCue::PickupHealth, 1),
    (PlayAudioCue::PickupWeapon, 1),
    (PlayAudioCue::UiClick, 1),
    (PlayAudioCue::MenuHover, 1),
    (PlayAudioCue::MenuSelect, 1),
    (PlayAudioCue::MenuBack, 1),
    (PlayAudioCue::MenuError, 1),
    (PlayAudioCue::WeaponDryFire, 1),
    (PlayAudioCue::ScopeZoomIn, 1),
    (PlayAudioCue::ScopeZoomOut, 1),
    (PlayAudioCue::InventoryOpen, 1),
    (PlayAudioCue::InventoryClose, 1),
    (PlayAudioCue::LevelUp, 1),
    (PlayAudioCue::MeleeSwing, 2),
    (PlayAudioCue::MeleeImpact, 2),
    (PlayAudioCue::HitmarkerNormal, 2),
    (PlayAudioCue::HitmarkerCrit, 1),
];

/// Starter-loadout specific weapon events prewarmed in addition to [`CORE_PREWARM_CUES`] so Maya's 4 rolled starter
/// weapons (Vladof E-Tech Dart Pistol, Dahl SMG, Jakobs AR, Tediore Shotgun) hit cache in microseconds on first use.
pub const STARTER_WEAPON_PREWARM_EVENTS: &[(&str, usize)] = &[
    ("Ak_Play_Wep_Pistol_Alien_Shot", 5),
    ("Ak_Play_Wep_Rifle_Jakobs_Shot", 2),
    ("Ak_Play_Wep_Pistol_Vladof_Clip_In", 1),
    ("Ak_Play_Wep_SMG_Dahl_Reload_Insert", 1),
    ("Ak_Play_Wep_Rifle_Jakobs_Reload_Clip_In", 1),
    ("Ak_Play_Wep_Shotgun_Tediore_Reload_Throw", 1),
    ("Ak_Play_Obj_Pickup_Equip_SMG", 1),
    ("Ak_Play_Obj_Pickup_Equip_Rifle", 1),
    ("Ak_Play_Obj_Pickup_Equip_Shotgun", 1),
];

/// Glacial Eye-Rip ambush, Knuckle Dragger intro, Bullymong combat foley, and Claptrap panic servo/impact
/// Wwise events prioritized on the background prewarm thread during Glacial / opening-zone load so the Eye-Rip
/// animation and boss intro never drop audio or hitch the main thread (`Glacial_Dynamic.upk` `InterpData_11` /
/// `InterpData_1` / `Anim_Glacial`, `Glacial_P_SFX`; **UNVERIFIED** host budget).
pub const GLACIAL_EYE_RIP_PREWARM_EVENTS: &[(&str, usize)] = &[
    (EYE_RIP_STOLEN_SFX, 1),
    (TITLECARD_SFX_KNUCKLE_DRAGGER, 1),
    (TITLECARD_FLAVORTEXT_SFX_KNUCKLE_DRAGGER, 1),
    (BULLYMONG_ICE_BREAK_SFX, 1),
    (BULLYMONG_ROAR_SFX, 1),
    ("Ak_Play_Mon_BMong_Roar_Pound", 1),
    (BULLYMONG_GROUND_POUND_SFX, 2),
    ("Ak_Play_Mon_BMong_Double_Pound_01", 1),
    ("Ak_Play_Mon_BMong_Grab_IcePick", 1),
    ("Ak_Play_Mon_BMong_Rock_Grab", 1),
    (BULLYMONG_ROCK_IMPACT_SFX, 2),
    ("Ak_Play_Claptrap_Hit", 2),
    ("Ak_Play_Fol_Claptrap_Impact_Ground", 1),
    ("Ak_Play_CT_ServoShort_HighPerc", 2),
    ("Ak_Play_CT_ServoHeavy_Single_01", 1),
    ("Ak_Play_Claptrap_pneumatic", 2),
];

/// Glacial Eye-Rip localized Claptrap VO events (`Glacial_Dynamic.upk` `InterpData_11`, `English(US)/Audio_Banks.pck`)
/// prewarmed on the background thread as `(event_name, is_echo)` so Eye-Rip panic & blinded lines start instantly
/// (**UNVERIFIED** host budget).
pub const GLACIAL_EYE_RIP_VO_PREWARM_EVENTS: &[(&str, bool)] = &[
    (EYE_RIP_VO_CLAPTRAP_PANIC, false),
    (EYE_RIP_VO_CLAPTRAP_BLIND, false),
];

/// Extended loot, UI, ECHO, Fast-Travel, shield, FFYL, Phaselock, and surface bullet-impact cues warmed on the
/// background `"ow-audio-prewarm"` thread after hot startup cues (**UNVERIFIED** host budget).
pub const EXTENDED_BG_PREWARM_CUES: &[(PlayAudioCue, usize)] = &[
    (PlayAudioCue::LootCrateOpen, 1),
    (PlayAudioCue::LootLockerOpen, 1),
    (PlayAudioCue::LootIcePileBreak, 3),
    (PlayAudioCue::PickupEridium, 1),
    (PlayAudioCue::XpGain, 1),
    (PlayAudioCue::EchoOpen, 1),
    (PlayAudioCue::EchoClose, 1),
    (PlayAudioCue::EchoChirp, 1),
    (PlayAudioCue::FastTravelWarp, 1),
    (PlayAudioCue::ShieldHit, 1),
    (PlayAudioCue::ShieldDepleted, 1),
    (PlayAudioCue::ShieldRechargeStart, 1),
    (PlayAudioCue::BulletImpactFlesh, 2),
    (PlayAudioCue::BulletImpactMetal, 2),
    (PlayAudioCue::BulletImpactSnow, 2),
    (PlayAudioCue::BulletImpactIce, 2),
    // Note: `FfylHeartbeat` (`Ak_Play_FX_Player_Down_State`, 37.9 s / ~14.5 MiB stereo PCM) is intentionally
    // excluded from startup `EXTENDED_BG_PREWARM_CUES` and warmed separately on gameplay maps via
    // `PlayAudioBridge::prewarm_ffyl_heartbeat_async` so startup stays fast while first FFYL avoids a hitch.
    (PlayAudioCue::SecondWind, 1),
    (PlayAudioCue::PhaselockCast, 1),
    (PlayAudioCue::PhaselockEnd, 1),
];

/// Container open/smash Wwise events (matching [`crate::interact::LootContainerMeshHint::open_wwise_event`])
/// plus opening story/cinematic/HUD events prewarmed on the background prewarm thread so Bullymong pile smashes,
/// chest opens, HUD boot, and the Eye-Rip sequence never hitch the main thread (**UNVERIFIED** host budget).
pub const CONTAINER_AND_STORY_PREWARM_EVENTS: &[(&str, usize)] = &[
    ("Ak_Play_Obj_BullyMong_Pile_Open", 3),
    ("Ak_Play_Cardboard_Open", 1),
    ("Ak_Play_Metal_Crate_Open", 1),
    ("Ak_Play_obj_Chest_Ammo_Open", 1),
    ("Ak_Play_Hatch_Open", 1),
    ("Ak_Play_Hyperion_AmmoLocker_open", 1),
    ("Ak_Play_HyperionChest_Open", 1),
    ("Ak_Play_Hyperion_Misc_Locker_Open", 1),
    ("Ak_Play_Hyperion_SmallAmmo_Open", 1),
    ("Ak_Play_Locker_Open", 1),
    ("Ak_Play_Toilet_Open", 1),
    ("Ak_Play_Chest_Open_01", 1),
    (EYE_RIP_STOLEN_SFX, 1),
    ("Ak_Play_UI_HUD_Initialize_Sequence", 1),
    (TITLECARD_SFX_KNUCKLE_DRAGGER, 1),
    (TITLECARD_FLAVORTEXT_SFX_KNUCKLE_DRAGGER, 1),
];

/// Diagnostic counters reported by [`PlayAudioBridge::stats`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AudioBridgeStats {
    /// True when the underlying [`AudioEngine`] has a live OS `cpal` output stream.
    pub has_output_device: bool,
    /// Number of distinct [`PlayAudioCue`] variants with a cached winning BL2 event name.
    pub resolved_cues: usize,
    /// Number of `.wem` clips pre-decoded during bridge initialization.
    pub prewarmed_clips: usize,
    /// True when the map's ambient loop voice is currently active in the mixer.
    pub ambience_active: bool,
    /// Total number of cue triggers that successfully queued a voice in [`AudioEngine`].
    pub total_triggered: u64,
}

/// Hysteresis decay cooldown (seconds) before dynamic combat/boss music returns smoothly to
/// exploration after combat ends (**UNVERIFIED** host tuning).
pub const MUSIC_COMBAT_DECAY_COOLDOWN_SEC: f32 = COMBAT_MUSIC_COOLDOWN_SEC;

/// Hysteresis decay cooldown (seconds) before [`MusicIntensityState::AmbientTension`] returns to
/// [`MusicIntensityState::Explore`] once nearby tension clears (**UNVERIFIED** host tuning).
pub const MUSIC_TENSION_DECAY_COOLDOWN_SEC: f32 = 3.0;

/// Crisp pulse duration (seconds) of [`MusicIntensityState::VictoryStinger`] on boss defeat before
/// returning smoothly to [`MusicIntensityState::Explore`] (**UNVERIFIED** host tuning).
pub const MUSIC_VICTORY_STINGER_DURATION_SEC: f32 = 2.5;

/// Fast crossfade rise duration (seconds) when escalating into `Combat` or `BossFight`
/// (**UNVERIFIED** host tuning).
pub const MUSIC_CROSSFADE_RISE_SEC: f32 = 0.65;

/// Smooth crossfade fall duration (seconds) when returning to `Explore` (**UNVERIFIED** host tuning).
pub const MUSIC_CROSSFADE_FALL_SEC: f32 = 2.0;

/// High-level dynamic combat/boss music intensity state (**UNVERIFIED** host state machine).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum MusicIntensityState {
    #[default]
    Explore,
    AmbientTension,
    Combat,
    BossFight,
    VictoryStinger,
}

impl MusicIntensityState {
    /// Concise diagnostic label for this intensity state.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Explore => "explore",
            Self::AmbientTension => "ambient_tension",
            Self::Combat => "combat",
            Self::BossFight => "boss_fight",
            Self::VictoryStinger => "victory_stinger",
        }
    }

    /// Returns `true` when active high-intensity combat or boss music is playing.
    pub const fn is_high_intensity(self) -> bool {
        matches!(self, Self::Combat | Self::BossFight)
    }

    /// Target exploration music layer gain in `0.0..=1.0` (**UNVERIFIED** host mix curve).
    pub const fn target_explore_weight(self) -> f32 {
        match self {
            Self::Explore => 1.0,
            Self::AmbientTension => 0.80,
            Self::Combat => 0.15,
            Self::BossFight => 0.0,
            Self::VictoryStinger => 0.25,
        }
    }

    /// Target combat/boss music layer gain in `0.0..=1.0` (**UNVERIFIED** host mix curve).
    pub const fn target_combat_weight(self) -> f32 {
        match self {
            Self::Explore => 0.0,
            Self::AmbientTension => 0.30,
            Self::Combat => 0.85,
            Self::BossFight => 1.0,
            Self::VictoryStinger => 0.0,
        }
    }
}

/// Per-frame gameplay intensity inputs consumed by [`DynamicMusicStateMachine::update`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MusicIntensitySignals {
    /// Nearby enemies alerted or ambient threat present (drives `AmbientTension`).
    pub tension_active: bool,
    /// Active combat engagement (drives `Combat`).
    pub combat_active: bool,
    /// Boss fight active (drives `BossFight`).
    pub boss_active: bool,
    /// Boss defeated edge (drives crisp `VictoryStinger` pulse -> smooth `Explore`).
    pub boss_defeated: bool,
}

/// Result emitted by [`DynamicMusicStateMachine::update`] each frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MusicIntensityTransition {
    pub state: MusicIntensityState,
    pub previous_state: MusicIntensityState,
    pub state_changed: bool,
    pub victory_stinger_triggered: bool,
    pub explore_gain: f32,
    pub combat_gain: f32,
    pub cooldown_remaining_sec: f32,
}

/// Deterministic, zero-allocation, NaN/Inf/dt-guarded dynamic combat/boss music state machine
/// (**UNVERIFIED** host timing and hysteresis curves).
///
/// Features:
/// - Immediate escalation on `boss_active` (`BossFight`) or `combat_active` (`Combat`);
/// - `6.0 s` hysteresis cooldown (`MUSIC_COMBAT_DECAY_COOLDOWN_SEC`) before combat decays back to
///   `Explore` (or `AmbientTension`);
/// - Crisp `VictoryStinger` pulse (`2.5 s`) on boss defeat followed by smooth return to `Explore`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DynamicMusicStateMachine {
    state: MusicIntensityState,
    combat_decay_sec: f32,
    tension_decay_sec: f32,
    victory_stinger_duration_sec: f32,
    cooldown_remaining_sec: f32,
    victory_remaining_sec: f32,
    explore_gain: f32,
    combat_gain: f32,
}

impl Default for DynamicMusicStateMachine {
    fn default() -> Self {
        Self::new()
    }
}

impl DynamicMusicStateMachine {
    /// Creates a new state machine settled in [`MusicIntensityState::Explore`].
    pub const fn new() -> Self {
        Self {
            state: MusicIntensityState::Explore,
            combat_decay_sec: MUSIC_COMBAT_DECAY_COOLDOWN_SEC,
            tension_decay_sec: MUSIC_TENSION_DECAY_COOLDOWN_SEC,
            victory_stinger_duration_sec: MUSIC_VICTORY_STINGER_DURATION_SEC,
            cooldown_remaining_sec: 0.0,
            victory_remaining_sec: 0.0,
            explore_gain: 1.0,
            combat_gain: 0.0,
        }
    }

    /// Current [`MusicIntensityState`].
    pub const fn state(&self) -> MusicIntensityState {
        self.state
    }

    /// Remaining hysteresis decay cooldown in seconds (`0.0` when settled).
    pub const fn cooldown_remaining_sec(&self) -> f32 {
        self.cooldown_remaining_sec
    }

    /// Remaining [`MusicIntensityState::VictoryStinger`] pulse duration in seconds.
    pub const fn victory_remaining_sec(&self) -> f32 {
        self.victory_remaining_sec
    }

    /// Current smoothed exploration layer gain (`0.0..=1.0`).
    pub const fn explore_gain(&self) -> f32 {
        self.explore_gain
    }

    /// Current smoothed combat/boss layer gain (`0.0..=1.0`).
    pub const fn combat_gain(&self) -> f32 {
        self.combat_gain
    }

    /// Resets immediately to settled [`MusicIntensityState::Explore`].
    pub fn reset(&mut self) {
        self.state = MusicIntensityState::Explore;
        self.cooldown_remaining_sec = 0.0;
        self.victory_remaining_sec = 0.0;
        self.explore_gain = 1.0;
        self.combat_gain = 0.0;
    }

    /// Advances the dynamic music state machine by `dt` seconds (strictly NaN/Inf/non-positive `dt`
    /// guarded; zero heap allocations).
    pub fn update(&mut self, signals: MusicIntensitySignals, dt: f32) -> MusicIntensityTransition {
        let safe_dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
        let previous_state = self.state;
        let mut victory_stinger_triggered = false;

        if signals.boss_defeated {
            self.state = MusicIntensityState::VictoryStinger;
            self.victory_remaining_sec = self.victory_stinger_duration_sec;
            self.cooldown_remaining_sec = 0.0;
            victory_stinger_triggered = previous_state != MusicIntensityState::VictoryStinger;
        } else if signals.boss_active {
            self.state = MusicIntensityState::BossFight;
            self.cooldown_remaining_sec = self.combat_decay_sec;
            self.victory_remaining_sec = 0.0;
        } else if signals.combat_active {
            self.state = MusicIntensityState::Combat;
            self.cooldown_remaining_sec = self.combat_decay_sec;
            self.victory_remaining_sec = 0.0;
        } else {
            match self.state {
                MusicIntensityState::VictoryStinger => {
                    self.victory_remaining_sec = (self.victory_remaining_sec - safe_dt).max(0.0);
                    if self.victory_remaining_sec <= 0.0 {
                        if signals.tension_active {
                            self.state = MusicIntensityState::AmbientTension;
                            self.cooldown_remaining_sec = self.tension_decay_sec;
                        } else {
                            self.state = MusicIntensityState::Explore;
                            self.cooldown_remaining_sec = 0.0;
                        }
                    }
                }
                MusicIntensityState::BossFight | MusicIntensityState::Combat => {
                    self.cooldown_remaining_sec = (self.cooldown_remaining_sec - safe_dt).max(0.0);
                    if self.cooldown_remaining_sec <= 0.0 {
                        if signals.tension_active {
                            self.state = MusicIntensityState::AmbientTension;
                            self.cooldown_remaining_sec = self.tension_decay_sec;
                        } else {
                            self.state = MusicIntensityState::Explore;
                            self.cooldown_remaining_sec = 0.0;
                        }
                    }
                }
                MusicIntensityState::AmbientTension => {
                    if signals.tension_active {
                        self.cooldown_remaining_sec = self.tension_decay_sec;
                    } else {
                        self.cooldown_remaining_sec =
                            (self.cooldown_remaining_sec - safe_dt).max(0.0);
                        if self.cooldown_remaining_sec <= 0.0 {
                            self.state = MusicIntensityState::Explore;
                        }
                    }
                }
                MusicIntensityState::Explore => {
                    if signals.tension_active {
                        self.state = MusicIntensityState::AmbientTension;
                        self.cooldown_remaining_sec = self.tension_decay_sec;
                    } else {
                        self.cooldown_remaining_sec = 0.0;
                    }
                }
            }
        }

        let target_explore = self.state.target_explore_weight();
        let target_combat = self.state.target_combat_weight();
        self.explore_gain = step_music_layer_gain(self.explore_gain, target_explore, safe_dt);
        self.combat_gain = step_music_layer_gain(self.combat_gain, target_combat, safe_dt);

        MusicIntensityTransition {
            state: self.state,
            previous_state,
            state_changed: self.state != previous_state,
            victory_stinger_triggered,
            explore_gain: self.explore_gain,
            combat_gain: self.combat_gain,
            cooldown_remaining_sec: self.cooldown_remaining_sec,
        }
    }
}

#[inline]
fn step_music_layer_gain(current: f32, target: f32, dt: f32) -> f32 {
    let cur = if current.is_finite() {
        current.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let tgt = if target.is_finite() {
        target.clamp(0.0, 1.0)
    } else {
        0.0
    };
    if !dt.is_finite() || dt <= 0.0 || (cur - tgt).abs() <= 1e-6 {
        return if (cur - tgt).abs() <= 1e-6 { tgt } else { cur };
    }
    let duration = if tgt > cur {
        MUSIC_CROSSFADE_RISE_SEC
    } else {
        MUSIC_CROSSFADE_FALL_SEC
    };
    let step = (dt / duration.max(1e-4)).clamp(0.0, 1.0);
    if tgt > cur {
        (cur + step).min(tgt)
    } else {
        (cur - step).max(tgt)
    }
}

/// High-level zone music bed managed by [`ZoneMusicController`] (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum ZoneMusicTrack {
    #[default]
    None,
    Menumap,
    Sanctuary,
    Glacial,
    SouthernShelf,
    Combat,
}

impl ZoneMusicTrack {
    /// Maps this music track to its corresponding [`PlayAudioCue`], or `None` for silence.
    pub const fn cue(self) -> Option<PlayAudioCue> {
        match self {
            Self::None => None,
            Self::Menumap => Some(PlayAudioCue::MenumapMusic),
            Self::Sanctuary => Some(PlayAudioCue::SanctuaryMusic),
            Self::Glacial => Some(PlayAudioCue::GlacialMusic),
            Self::SouthernShelf => Some(PlayAudioCue::SouthernShelfMusic),
            Self::Combat => Some(PlayAudioCue::CombatMusic),
        }
    }

    /// Concise diagnostic label for this zone music track.
    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Menumap => "menumap",
            Self::Sanctuary => "sanctuary",
            Self::Glacial => "glacial",
            Self::SouthernShelf => "southern_shelf",
            Self::Combat => "combat",
        }
    }
}

/// Mixer action produced by [`ZoneMusicController::update`] (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ZoneMusicAction {
    /// No mixer change required this tick.
    None,
    /// Start playing `track` (after fading out a previously active track) at normalized `gain` (`0.0..=1.0`).
    /// Initial `None -> Track` adoption occurs in [`ZoneMusicController::set_desired_track`] and fades in via `SetGain`.
    Start { track: ZoneMusicTrack, gain: f32 },
    /// Update the currently active `track`'s normalized crossfade `gain` (`0.0..=1.0`) without restarting playback.
    SetGain { track: ZoneMusicTrack, gain: f32 },
    /// Stop zone music playback after fading out to [`ZoneMusicTrack::None`].
    Stop,
}

/// Deterministic, NaN-safe zone music crossfade state machine (**UNVERIFIED** host timing).
///
/// Tracks `active_track`, `desired_track`, and a normalized linear crossfade gain in `0.0..=1.0`.
/// Requesting the already-desired track is a no-op so active music never suffers duplicate restarts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoneMusicController {
    active_track: ZoneMusicTrack,
    desired_track: ZoneMusicTrack,
    crossfade_gain: f32,
    crossfade_seconds: f32,
}

impl Default for ZoneMusicController {
    fn default() -> Self {
        Self::new()
    }
}

impl ZoneMusicController {
    /// Creates a silent [`ZoneMusicController`] with [`DEFAULT_ZONE_MUSIC_CROSSFADE_SECONDS`].
    pub const fn new() -> Self {
        Self {
            active_track: ZoneMusicTrack::None,
            desired_track: ZoneMusicTrack::None,
            crossfade_gain: 0.0,
            crossfade_seconds: DEFAULT_ZONE_MUSIC_CROSSFADE_SECONDS,
        }
    }

    /// Creates a silent [`ZoneMusicController`] with an explicit crossfade duration (seconds).
    ///
    /// Non-finite values fall back to [`DEFAULT_ZONE_MUSIC_CROSSFADE_SECONDS`]; negative values clamp to `0.0`.
    pub fn with_crossfade_seconds(seconds: f32) -> Self {
        let sanitized = if seconds.is_finite() {
            seconds.max(0.0)
        } else {
            DEFAULT_ZONE_MUSIC_CROSSFADE_SECONDS
        };
        Self {
            active_track: ZoneMusicTrack::None,
            desired_track: ZoneMusicTrack::None,
            crossfade_gain: 0.0,
            crossfade_seconds: sanitized,
        }
    }

    /// Currently active (sounding or fading) music track.
    pub const fn active_track(&self) -> ZoneMusicTrack {
        self.active_track
    }

    /// Target music track requested by the caller.
    pub const fn desired_track(&self) -> ZoneMusicTrack {
        self.desired_track
    }

    /// Current normalized crossfade gain, always finite and clamped to `0.0..=1.0`.
    pub const fn crossfade_gain(&self) -> f32 {
        self.crossfade_gain
    }

    /// Configured crossfade ramp duration in seconds.
    pub const fn crossfade_seconds(&self) -> f32 {
        self.crossfade_seconds
    }

    /// Requests a transition to `track`.
    ///
    /// Returns `false` (no-op, zero duplicate restart) when `track` is already the desired track.
    /// When nothing is currently audible (`active_track == None` or `crossfade_gain <= 0.0`), adopts `track`
    /// immediately as `active_track` so fade-in begins without a silent fade-out delay.
    pub fn set_desired_track(&mut self, track: ZoneMusicTrack) -> bool {
        if !self.crossfade_gain.is_finite() {
            self.crossfade_gain = 0.0;
        } else {
            self.crossfade_gain = self.crossfade_gain.clamp(0.0, 1.0);
        }
        if self.desired_track == track {
            return false;
        }
        self.desired_track = track;
        if self.active_track == ZoneMusicTrack::None || self.crossfade_gain <= 0.0 {
            self.active_track = track;
            self.crossfade_gain = if track != ZoneMusicTrack::None && self.crossfade_seconds <= 1e-6 {
                1.0
            } else {
                0.0
            };
        }
        true
    }

    /// Advances the smooth crossfade envelope by `dt` seconds (**UNVERIFIED** linear ramp).
    ///
    /// Non-finite or non-positive `dt` values leave state unchanged and return [`ZoneMusicAction::None`].
    pub fn update(&mut self, dt: f32) -> ZoneMusicAction {
        if !self.crossfade_gain.is_finite() {
            self.crossfade_gain = 0.0;
        } else {
            self.crossfade_gain = self.crossfade_gain.clamp(0.0, 1.0);
        }
        if !dt.is_finite() || dt <= 0.0 {
            return ZoneMusicAction::None;
        }

        if self.crossfade_seconds <= 1e-6 {
            if self.active_track != self.desired_track {
                self.active_track = self.desired_track;
                if self.active_track == ZoneMusicTrack::None {
                    self.crossfade_gain = 0.0;
                    return ZoneMusicAction::Stop;
                }
                self.crossfade_gain = 1.0;
                return ZoneMusicAction::Start { track: self.active_track, gain: 1.0 };
            }
            if self.active_track != ZoneMusicTrack::None && self.crossfade_gain < 1.0 {
                self.crossfade_gain = 1.0;
                return ZoneMusicAction::SetGain { track: self.active_track, gain: 1.0 };
            }
            return ZoneMusicAction::None;
        }

        let fade_rate = 1.0 / self.crossfade_seconds;
        let delta = (dt * fade_rate).max(0.0);
        if !delta.is_finite() {
            return ZoneMusicAction::None;
        }

        if self.active_track != self.desired_track {
            if delta < self.crossfade_gain {
                self.crossfade_gain = (self.crossfade_gain - delta).clamp(0.0, 1.0);
                return ZoneMusicAction::SetGain {
                    track: self.active_track,
                    gain: self.crossfade_gain,
                };
            }
            let leftover = (delta - self.crossfade_gain).clamp(0.0, 1.0);
            self.active_track = self.desired_track;
            if self.active_track == ZoneMusicTrack::None {
                self.crossfade_gain = 0.0;
                return ZoneMusicAction::Stop;
            }
            self.crossfade_gain = leftover;
            return ZoneMusicAction::Start {
                track: self.active_track,
                gain: self.crossfade_gain,
            };
        }

        if self.active_track == ZoneMusicTrack::None {
            self.crossfade_gain = 0.0;
            ZoneMusicAction::None
        } else if self.crossfade_gain < 1.0 {
            self.crossfade_gain = (self.crossfade_gain + delta).clamp(0.0, 1.0);
            ZoneMusicAction::SetGain {
                track: self.active_track,
                gain: self.crossfade_gain,
            }
        } else {
            ZoneMusicAction::None
        }
    }
}

/// Maximum audible range (Unreal Units) for spatialized NPC/enemy footsteps (**UNVERIFIED** host stand-in).
pub const NPC_FOOTSTEP_MAX_DISTANCE_UU: f32 = 1_800.0;

/// Minimum horizontal ground speed (uu/s) before an NPC/enemy/Claptrap stride accumulator advances
/// (**UNVERIFIED** host stand-in; stationary actors emit 0 footsteps).
pub const NPC_FOOTSTEP_MIN_HORIZ_SPEED_UU: f32 = 25.0;

/// Maximum absolute vertical speed (uu/s) treated as grounded for NPC/enemy footsteps
/// (**UNVERIFIED** host stand-in; airborne actors emit 0 footsteps).
pub const NPC_FOOTSTEP_MAX_ABS_VZ_UU: f32 = 120.0;

/// Single-tick displacement threshold (uu) above which actor motion is treated as a teleport/spawn/warp
/// and resets the stride accumulator with 0 footsteps (**UNVERIFIED** host stand-in).
pub const NPC_FOOTSTEP_TELEPORT_DIST_UU: f32 = 300.0;

/// Nominal humanoid NPC/bandit stride length in Unreal Units (**UNVERIFIED** host stand-in).
pub const NPC_FOOTSTEP_HUMANOID_STRIDE_UU: f32 = 145.0;

/// Heavier/slower stride length (uu) for Bullymong adults, Bruisers, Big Bertha, and bosses
/// (**UNVERIFIED** host stand-in).
pub const NPC_FOOTSTEP_HEAVY_STRIDE_UU: f32 = 210.0;

/// Shorter/faster stride length (uu) for smaller creatures and midgets (**UNVERIFIED** host stand-in).
pub const NPC_FOOTSTEP_SMALL_STRIDE_UU: f32 = 105.0;

/// Clean wheel-tread cadence stride length (uu) for Claptrap when actually moving horizontally
/// (never triggers `Ak_Play_Claptrap_Run_Short_*` AnimNotify servo spam; **UNVERIFIED** host stand-in).
pub const NPC_FOOTSTEP_CLAPTRAP_STRIDE_UU: f32 = 160.0;

/// Maximum number of NPC/enemy/Claptrap footstep cues emitted on any single simulation tick
/// (**UNVERIFIED** host voice cap).
pub const NPC_FOOTSTEP_MAX_PER_TICK: usize = 3;

/// Maximum number of NPC/enemy/Claptrap footstep cues emitted across a sliding 1-second window
/// so large packs of enemies never exhaust audio voices (**UNVERIFIED** host voice cap).
pub const NPC_FOOTSTEP_MAX_PER_SEC: usize = 12;

/// Minimum spacing (seconds) between footstep cues from the same actor (**UNVERIFIED** host stand-in).
pub const NPC_FOOTSTEP_ACTOR_MIN_INTERVAL_SEC: f32 = 0.16;

/// Relative mix gain scale for humanoid NPC/enemy footsteps (**UNVERIFIED** host stand-in).
pub const NPC_FOOTSTEP_HUMANOID_GAIN_SCALE: f32 = 0.65;

/// Relative mix gain scale for heavy Bullymong/boss footsteps (**UNVERIFIED** host stand-in).
pub const NPC_FOOTSTEP_HEAVY_GAIN_SCALE: f32 = 0.90;

/// Relative mix gain scale for Claptrap's subtle wheel-on-surface tread (**UNVERIFIED** host stand-in).
pub const NPC_FOOTSTEP_CLAPTRAP_GAIN_SCALE: f32 = 0.45;

/// Nominal per-archetype stride distance (uu) before emitting a spatialized footstep cue (**UNVERIFIED**).
pub const fn npc_footstep_stride_uu(archetype: StoryActorArchetype) -> f32 {
    match archetype {
        StoryActorArchetype::Claptrap => NPC_FOOTSTEP_CLAPTRAP_STRIDE_UU,
        StoryActorArchetype::BullymongAdult
        | StoryActorArchetype::BossKnuckleDragger
        | StoryActorArchetype::BossBoom
        | StoryActorArchetype::BossBewm
        | StoryActorArchetype::BossCaptainFlynt
        | StoryActorArchetype::BanditBruiser
        | StoryActorArchetype::BigBertha => NPC_FOOTSTEP_HEAVY_STRIDE_UU,
        StoryActorArchetype::BullymongMonglet
        | StoryActorArchetype::SkagPup
        | StoryActorArchetype::BanditMidget => NPC_FOOTSTEP_SMALL_STRIDE_UU,
        StoryActorArchetype::SirHammerlock
        | StoryActorArchetype::Marcus
        | StoryActorArchetype::Scooter
        | StoryActorArchetype::BanditPsycho
        | StoryActorArchetype::BanditMarauder
        | StoryActorArchetype::Moxxi
        | StoryActorArchetype::Roland
        | StoryActorArchetype::Lilith
        | StoryActorArchetype::DrZed
        | StoryActorArchetype::Tannis
        | StoryActorArchetype::CrazyEarl
        | StoryActorArchetype::TargetDummy
        | StoryActorArchetype::CitizenMale
        | StoryActorArchetype::CitizenFemale
        | StoryActorArchetype::ResistanceFighter
        | StoryActorArchetype::CorporalReiss
        | _ => NPC_FOOTSTEP_HUMANOID_STRIDE_UU,
    }
}

/// Relative mix gain scale applied to spatialized footsteps for `archetype` (**UNVERIFIED**).
pub const fn npc_footstep_gain_scale(archetype: StoryActorArchetype) -> f32 {
    match archetype {
        StoryActorArchetype::Claptrap => NPC_FOOTSTEP_CLAPTRAP_GAIN_SCALE,
        StoryActorArchetype::BullymongAdult
        | StoryActorArchetype::BossKnuckleDragger
        | StoryActorArchetype::BossBoom
        | StoryActorArchetype::BossBewm
        | StoryActorArchetype::BossCaptainFlynt
        | StoryActorArchetype::BanditBruiser
        | StoryActorArchetype::BigBertha => NPC_FOOTSTEP_HEAVY_GAIN_SCALE,
        _ => NPC_FOOTSTEP_HUMANOID_GAIN_SCALE,
    }
}

/// Returns `true` for static props represented as story actors (never emit footsteps).
pub const fn npc_is_stationary_archetype(archetype: StoryActorArchetype) -> bool {
    matches!(archetype, StoryActorArchetype::TargetDummy)
}

/// One spatialized, surface-matched NPC/enemy/Claptrap footstep emitted by [`NpcFootstepTracker`].
#[derive(Debug, Clone, PartialEq)]
pub struct NpcFootstepEvent {
    pub actor_id: String,
    pub archetype: StoryActorArchetype,
    pub surface: FootstepSurface,
    pub cue: PlayAudioCue,
    pub position_uu: [f64; 3],
    pub gain_scale: f32,
    pub distance_uu: f32,
}

#[derive(Debug, Clone)]
struct ActorFootstepState {
    prev_pos_uu: [f32; 3],
    stride_accum_uu: f32,
    cooldown_sec: f32,
    last_seen_tick: u64,
}

/// Per-actor stride tracker emitting distance-culled, rate-limited, surface-matched spatialized
/// footsteps for moving story NPCs, Claptrap, and `WorldEncounterDirector` enemies
/// (**UNVERIFIED** host stride, distance, and voice-cap tunings).
#[derive(Debug, Clone, Default)]
pub struct NpcFootstepTracker {
    actors: BTreeMap<String, ActorFootstepState>,
    tick_counter: u64,
    clock_sec: f64,
    recent_emit_times: Vec<f64>,
}

impl NpcFootstepTracker {
    /// Creates an empty [`NpcFootstepTracker`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears all per-actor stride accumulators and rate-limit history (e.g. on map reset/change).
    pub fn clear(&mut self) {
        self.actors.clear();
        self.recent_emit_times.clear();
        self.tick_counter = 0;
        self.clock_sec = 0.0;
    }

    /// Alias for [`Self::clear`] matching [`NpcVoiceDirector::reset`].
    pub fn reset(&mut self) {
        self.clear();
    }

    /// Number of currently tracked live actors.
    pub fn tracked_actor_count(&self) -> usize {
        self.actors.len()
    }

    /// Current accumulated stride distance (uu) for `actor_id`, if tracked.
    pub fn actor_stride_accum(&self, actor_id: &str) -> Option<f32> {
        self.actors.get(actor_id).map(|s| s.stride_accum_uu)
    }

    /// Advances stride accumulators for `actors`, prunes despawned/dead/invisible actors, enforces
    /// teleport guards, airborne/stationary guards, distance culling, and per-tick + per-second
    /// voice caps, and returns the emitted footstep events sorted closest-first.
    pub fn update<F>(
        &mut self,
        actors: &[StoryActorDrawInstance],
        listener_eye: [f64; 3],
        dt: f32,
        mut resolve_surface: F,
    ) -> Vec<NpcFootstepEvent>
    where
        F: FnMut(&StoryActorDrawInstance) -> FootstepSurface,
    {
        if !dt.is_finite() || dt <= 1e-5 || dt >= 1.0 || !listener_eye.iter().all(|c| c.is_finite()) {
            return Vec::new();
        }
        self.tick_counter = self.tick_counter.wrapping_add(1);
        let tick = self.tick_counter;
        self.clock_sec += f64::from(dt);
        let window_start = self.clock_sec - 1.0;
        self.recent_emit_times.retain(|&t| t.is_finite() && t > window_start);

        let mut candidates: Vec<(f32, String, StoryActorArchetype, [f64; 3], FootstepSurface)> =
            Vec::new();

        for actor in actors {
            if !actor.visible
                || actor.anim_role == StoryAnimRole::Death
                || npc_is_stationary_archetype(actor.archetype)
                || !actor.feet_pos_uu.iter().all(|c| c.is_finite())
            {
                continue;
            }

            let pos_f64 = [
                f64::from(actor.feet_pos_uu[0]),
                f64::from(actor.feet_pos_uu[1]),
                f64::from(actor.feet_pos_uu[2]),
            ];
            let ldx = pos_f64[0] - listener_eye[0];
            let ldy = pos_f64[1] - listener_eye[1];
            let ldz = pos_f64[2] - listener_eye[2];
            let dist_sq = ldx * ldx + ldy * ldy + ldz * ldz;
            let dist_uu = if dist_sq.is_finite() {
                sqrt_f64(dist_sq) as f32
            } else {
                f32::INFINITY
            };

            let Some(state) = self.actors.get_mut(&actor.id) else {
                self.actors.insert(
                    actor.id.clone(),
                    ActorFootstepState {
                        prev_pos_uu: actor.feet_pos_uu,
                        stride_accum_uu: 0.0,
                        cooldown_sec: 0.0,
                        last_seen_tick: tick,
                    },
                );
                continue;
            };

            let dx = f64::from(actor.feet_pos_uu[0]) - f64::from(state.prev_pos_uu[0]);
            let dy = f64::from(actor.feet_pos_uu[1]) - f64::from(state.prev_pos_uu[1]);
            let dz = f64::from(actor.feet_pos_uu[2]) - f64::from(state.prev_pos_uu[2]);
            state.prev_pos_uu = actor.feet_pos_uu;
            state.last_seen_tick = tick;
            state.cooldown_sec = if state.cooldown_sec.is_finite() {
                (state.cooldown_sec - dt).max(0.0)
            } else {
                0.0
            };

            if !dist_uu.is_finite() || dist_uu >= NPC_FOOTSTEP_MAX_DISTANCE_UU {
                state.stride_accum_uu = 0.0;
                continue;
            }

            let horiz_sq = dx * dx + dy * dy;
            let total_sq = horiz_sq + dz * dz;
            if !horiz_sq.is_finite() || !total_sq.is_finite() {
                state.stride_accum_uu = 0.0;
                continue;
            }
            let horiz_dist = sqrt_f64(horiz_sq);
            let total_dist = sqrt_f64(total_sq);

            // Guard against spawn/warp/teleport jumps so no burst of footsteps fires.
            if total_dist > f64::from(NPC_FOOTSTEP_TELEPORT_DIST_UU) {
                state.stride_accum_uu = 0.0;
                continue;
            }

            let dt_f64 = f64::from(dt);
            let horiz_speed = horiz_dist / dt_f64;
            let abs_vz = dz.abs() / dt_f64;
            if !horiz_speed.is_finite()
                || !abs_vz.is_finite()
                || abs_vz > f64::from(NPC_FOOTSTEP_MAX_ABS_VZ_UU)
                || horiz_speed < f64::from(NPC_FOOTSTEP_MIN_HORIZ_SPEED_UU)
            {
                state.stride_accum_uu = 0.0;
                continue;
            }

            let next_accum = state.stride_accum_uu + horiz_dist as f32;
            state.stride_accum_uu = if next_accum.is_finite() {
                next_accum
            } else {
                0.0
            };

            let stride_len = npc_footstep_stride_uu(actor.archetype);
            if state.stride_accum_uu >= stride_len && state.cooldown_sec <= 0.0 {
                state.stride_accum_uu = (state.stride_accum_uu - stride_len).clamp(0.0, stride_len * 0.5);
                let surface = resolve_surface(actor);
                candidates.push((dist_uu, actor.id.clone(), actor.archetype, pos_f64, surface));
            }
        }

        // Prune dead, invisible, or despawned actors immediately so the map never grows unbounded.
        self.actors.retain(|_, s| s.last_seen_tick == tick);

        if candidates.is_empty() {
            return Vec::new();
        }

        // Closest actors win when voice caps throttle a crowded pack.
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0));

        let remaining_sec_budget = NPC_FOOTSTEP_MAX_PER_SEC.saturating_sub(self.recent_emit_times.len());
        let budget = NPC_FOOTSTEP_MAX_PER_TICK.min(remaining_sec_budget);
        if budget == 0 {
            return Vec::new();
        }

        let mut emitted = Vec::with_capacity(budget.min(candidates.len()));
        for (dist_uu, actor_id, archetype, position_uu, surface) in candidates.into_iter().take(budget) {
            if let Some(state) = self.actors.get_mut(&actor_id) {
                state.cooldown_sec = NPC_FOOTSTEP_ACTOR_MIN_INTERVAL_SEC;
            }
            self.recent_emit_times.push(self.clock_sec);
            let cue = footstep_cue_for_surface(surface);
            emitted.push(NpcFootstepEvent {
                actor_id,
                archetype,
                surface,
                cue,
                position_uu,
                gain_scale: npc_footstep_gain_scale(archetype),
                distance_uu: dist_uu,
            });
        }
        emitted
    }
}

/// Sanctuary NPC voice gating director (**UNVERIFIED** host timing).
///
/// Enforces two deterministic rules so Sanctuary NPCs never spam or talk over each other:
/// 1. **Single-voice non-overlapping guard**: while any NPC voice is active (`now_s < voice_busy_until_s`),
///    no other NPC voice may begin.
/// 2. **Per-NPC cooldown gating**: each NPC cue must wait `cooldown_seconds` after its previous playback.
#[derive(Debug, Clone, PartialEq)]
pub struct NpcVoiceDirector {
    cooldown_seconds: f64,
    voice_lock_seconds: f64,
    active_speaker: Option<PlayAudioCue>,
    voice_busy_until_s: f64,
    last_played_s: BTreeMap<PlayAudioCue, f64>,
}

impl Default for NpcVoiceDirector {
    fn default() -> Self {
        Self::new()
    }
}

impl NpcVoiceDirector {
    /// Creates an [`NpcVoiceDirector`] with [`DEFAULT_NPC_VOICE_COOLDOWN_SECONDS`] and
    /// [`DEFAULT_NPC_VOICE_DURATION_SECONDS`] (**UNVERIFIED** host timing).
    pub fn new() -> Self {
        Self {
            cooldown_seconds: DEFAULT_NPC_VOICE_COOLDOWN_SECONDS,
            voice_lock_seconds: DEFAULT_NPC_VOICE_DURATION_SECONDS,
            active_speaker: None,
            voice_busy_until_s: f64::NEG_INFINITY,
            last_played_s: BTreeMap::new(),
        }
    }

    /// Creates an [`NpcVoiceDirector`] with explicit per-NPC cooldown and single-voice lock durations (seconds).
    ///
    /// Non-finite values fall back to the defaults; negative values clamp to `0.0`.
    pub fn with_timings(cooldown_seconds: f64, voice_lock_seconds: f64) -> Self {
        let cooldown = if cooldown_seconds.is_finite() {
            cooldown_seconds.max(0.0)
        } else {
            DEFAULT_NPC_VOICE_COOLDOWN_SECONDS
        };
        let lock = if voice_lock_seconds.is_finite() {
            voice_lock_seconds.max(0.0)
        } else {
            DEFAULT_NPC_VOICE_DURATION_SECONDS
        };
        Self {
            cooldown_seconds: cooldown,
            voice_lock_seconds: lock,
            active_speaker: None,
            voice_busy_until_s: f64::NEG_INFINITY,
            last_played_s: BTreeMap::new(),
        }
    }

    /// Configured per-NPC cooldown interval in seconds.
    pub const fn cooldown_seconds(&self) -> f64 {
        self.cooldown_seconds
    }

    /// Configured default single-voice lock duration in seconds.
    pub const fn voice_lock_seconds(&self) -> f64 {
        self.voice_lock_seconds
    }

    /// Returns `true` if any Sanctuary NPC voice is still within its non-overlapping lock window at `now_s`.
    pub fn is_speaking(&self, now_s: f64) -> bool {
        now_s.is_finite() && self.active_speaker.is_some() && now_s < self.voice_busy_until_s
    }

    /// Returns the currently speaking NPC cue at `now_s`, if any.
    pub fn active_speaker(&self, now_s: f64) -> Option<PlayAudioCue> {
        if self.is_speaking(now_s) {
            self.active_speaker
        } else {
            None
        }
    }

    /// Returns remaining per-NPC cooldown seconds for `cue` at `now_s` (`0.0` if ready or non-finite).
    pub fn remaining_cooldown_s(&self, cue: PlayAudioCue, now_s: f64) -> f64 {
        if !now_s.is_finite() || !cue.is_npc_voice() {
            return 0.0;
        }
        match self.last_played_s.get(&cue) {
            Some(&prev_s) => {
                let elapsed = now_s - prev_s;
                let rem = self.cooldown_seconds - elapsed;
                if rem.is_finite() { rem.max(0.0) } else { 0.0 }
            }
            None => 0.0,
        }
    }

    /// Checks whether `cue` is allowed to start at `now_s` without mutating director state.
    pub fn can_play(&self, cue: PlayAudioCue, now_s: f64) -> bool {
        if !cue.is_npc_voice() || !now_s.is_finite() {
            return false;
        }
        if self.is_speaking(now_s) {
            return false;
        }
        if let Some(&prev_s) = self.last_played_s.get(&cue) {
            let elapsed = now_s - prev_s;
            if elapsed.is_finite() && elapsed < self.cooldown_seconds {
                return false;
            }
        }
        true
    }

    /// Attempts to start `cue` at `now_s` using [`Self::voice_lock_seconds`].
    ///
    /// Returns `true` and records both the single-voice lock and per-NPC cooldown if allowed; otherwise `false`.
    pub fn try_begin(&mut self, cue: PlayAudioCue, now_s: f64) -> bool {
        self.try_begin_with_duration(cue, now_s, self.voice_lock_seconds)
    }

    /// Attempts to start `cue` at `now_s` with an explicit voice lock duration `duration_s` (seconds).
    pub fn try_begin_with_duration(&mut self, cue: PlayAudioCue, now_s: f64, duration_s: f64) -> bool {
        if !self.can_play(cue, now_s) {
            return false;
        }
        let lock = if duration_s.is_finite() {
            duration_s.max(0.0)
        } else {
            self.voice_lock_seconds
        };
        let busy_until = now_s + lock;
        if !busy_until.is_finite() {
            return false;
        }
        self.active_speaker = Some(cue);
        self.voice_busy_until_s = busy_until;
        self.last_played_s.insert(cue, now_s);
        true
    }

    /// Clears the active speaker lock and all per-NPC cooldown timestamps (e.g. on map transition).
    pub fn reset(&mut self) {
        self.active_speaker = None;
        self.voice_busy_until_s = f64::NEG_INFINITY;
        self.last_played_s.clear();
    }
}

/// Discrete reload animation notify stage scheduled by [`ReloadNotifyScheduler`]
/// (`docs/verification/SLICE_AUDIO_CHAIN.md:115-116,221-236`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReloadNotifyKind {
    ClipOut,
    ClipIn,
}

/// Deterministic two-stage reload `Clip_Out` -> `Clip_In` notify scheduler (**UNVERIFIED** across non-pistol guns).
///
/// Mirrors `Reload_Maliwan` (`0.371 s` / `1.306 s`) and `Reload_Maliwan_Fast` (`0.209 s` / `0.677 s`)
/// `AnimNotify_AkEvent` offsets scaled by reload duration, cancelling immediately on reload abort and suppressing
/// any notify due strictly after the reload ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReloadNotifyScheduler {
    active: bool,
    profile: WeaponAudioProfile,
    elapsed_sec: f32,
    duration_sec: f32,
    clip_out_at_sec: f32,
    clip_in_at_sec: f32,
    clip_out_fired: bool,
    clip_in_fired: bool,
}

impl Default for ReloadNotifyScheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl ReloadNotifyScheduler {
    /// Creates an idle [`ReloadNotifyScheduler`].
    pub const fn new() -> Self {
        Self {
            active: false,
            profile: WeaponAudioProfile {
                family: WeaponFamily::Pistol,
                manufacturer: WeaponManufacturerAudio::Unknown,
                is_etech: false,
            },
            elapsed_sec: 0.0,
            duration_sec: RELOAD_NOTIFY_BASE_DURATION_SEC,
            clip_out_at_sec: RELOAD_NOTIFY_CLIP_OUT_SEC,
            clip_in_at_sec: RELOAD_NOTIFY_CLIP_IN_SEC,
            clip_out_fired: false,
            clip_in_fired: false,
        }
    }

    /// Arms a reload notify schedule for `profile` with total reload duration `duration_sec` (seconds).
    ///
    /// Durations `<= RELOAD_NOTIFY_FAST_THRESHOLD_SEC` (`1.25 s`) select the `Reload_Maliwan_Fast` notify profile
    /// (`0.209 s` / `0.677 s`); longer durations select `Reload_Maliwan` (`0.371 s` / `1.306 s`), scaled by
    /// `duration_sec / base_duration`. Non-finite or non-positive durations fall back to [`RELOAD_NOTIFY_BASE_DURATION_SEC`].
    pub fn start(&mut self, profile: WeaponAudioProfile, duration_sec: f32) {
        let dur = if duration_sec.is_finite() && duration_sec > 0.0 {
            duration_sec
        } else {
            RELOAD_NOTIFY_BASE_DURATION_SEC
        };
        let fast = dur <= RELOAD_NOTIFY_FAST_THRESHOLD_SEC;
        self.start_with_mode(profile, dur, fast);
    }

    /// Arms a reload notify schedule with explicit fast/standard offset selection.
    pub fn start_with_mode(&mut self, profile: WeaponAudioProfile, duration_sec: f32, fast: bool) {
        let (base_dur, base_out, base_in) = if fast {
            (
                RELOAD_NOTIFY_FAST_BASE_DURATION_SEC,
                RELOAD_NOTIFY_FAST_CLIP_OUT_SEC,
                RELOAD_NOTIFY_FAST_CLIP_IN_SEC,
            )
        } else {
            (
                RELOAD_NOTIFY_BASE_DURATION_SEC,
                RELOAD_NOTIFY_CLIP_OUT_SEC,
                RELOAD_NOTIFY_CLIP_IN_SEC,
            )
        };
        let dur = if duration_sec.is_finite() && duration_sec > 0.0 { duration_sec } else { base_dur };
        let scale = dur / base_dur;
        self.active = true;
        self.profile = profile;
        self.elapsed_sec = 0.0;
        self.duration_sec = dur;
        self.clip_out_at_sec = base_out * scale;
        self.clip_in_at_sec = base_in * scale;
        self.clip_out_fired = false;
        self.clip_in_fired = false;
    }

    /// Cancels any in-flight reload notifies immediately (e.g., on weapon swap, melee, or FFYL down).
    pub fn cancel(&mut self) {
        self.active = false;
        self.elapsed_sec = 0.0;
        self.clip_out_fired = false;
        self.clip_in_fired = false;
    }

    /// Returns `true` while a reload schedule is currently active.
    pub const fn is_active(&self) -> bool {
        self.active
    }

    /// Weapon audio profile associated with the active/most recent reload.
    pub const fn profile(&self) -> WeaponAudioProfile {
        self.profile
    }

    /// Scheduled `Clip_Out` offset in seconds from reload start.
    pub const fn clip_out_time(&self) -> f32 {
        self.clip_out_at_sec
    }

    /// Scheduled `Clip_In` offset in seconds from reload start.
    pub const fn clip_in_time(&self) -> f32 {
        self.clip_in_at_sec
    }

    /// Advances the active reload timer by `dt` seconds and returns any notifies crossed during this step
    /// (`ClipOut` before `ClipIn`). Non-finite or non-positive `dt` values are ignored safely.
    pub fn advance(&mut self, dt: f32) -> Vec<ReloadNotifyKind> {
        let mut fired = Vec::new();
        if !self.active || !dt.is_finite() || dt <= 0.0 {
            return fired;
        }
        let next = self.elapsed_sec + dt;
        if !next.is_finite() {
            self.cancel();
            return fired;
        }
        self.elapsed_sec = next;

        if !self.clip_out_fired
            && self.clip_out_at_sec <= self.duration_sec
            && self.elapsed_sec >= self.clip_out_at_sec
        {
            self.clip_out_fired = true;
            fired.push(ReloadNotifyKind::ClipOut);
        }
        if !self.clip_in_fired
            && self.clip_in_at_sec <= self.duration_sec
            && self.elapsed_sec >= self.clip_in_at_sec
        {
            self.clip_in_fired = true;
            fired.push(ReloadNotifyKind::ClipIn);
        }
        if self.elapsed_sec >= self.duration_sec || (self.clip_out_fired && self.clip_in_fired) {
            self.active = false;
        }
        fired
    }
}

/// Computes the integer `BobTime` footstep phase `floor(bob_time * 9 / pi + pi / 2)`
/// (`docs/verification/NATIVE_PLAYER_MOVEMENT.md:279`).
fn bob_step_index(bob_time: f64) -> i32 {
    let phase = bob_time * (9.0 / std::f64::consts::PI) + std::f64::consts::FRAC_PI_2;
    if !phase.is_finite() {
        INITIAL_BOB_STEP
    } else {
        trunc_i32_f64(phase.floor())
    }
}

/// Returns `true` when `map_name` refers to Windshear Waste (`Glacial_P`) or an adjacent Chapter 1/2
/// snow/ice opening zone whose background prewarm prioritizes Eye-Rip & Bullymong audio (**UNVERIFIED**).
fn is_glacial_opening_map(map_name: &str) -> bool {
    let trimmed = map_name.trim();
    let stem = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let lower = stem.to_ascii_lowercase();
    let lower = lower.strip_suffix(".upk").unwrap_or(&lower);
    lower.contains("glacial")
        || lower == "ice_p"
        || lower == "ice"
        || lower.starts_with("ice_")
        || lower.contains("southernshelf")
        || lower.contains("southern_shelf")
}

/// Returns `true` when `map_name` refers to a playable gameplay map rather than the front-end menu
/// or an empty name (**UNVERIFIED** host heuristic).
fn is_gameplay_map_name(map_name: &str) -> bool {
    let trimmed = map_name.trim();
    if trimmed.is_empty() {
        return false;
    }
    let stem = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let lower = stem.to_ascii_lowercase();
    let lower = lower.strip_suffix(".upk").unwrap_or(&lower);
    !matches!(lower, "menumap" | "menu" | "frontend" | "front_end" | "loader")
}

/// Lifecycle state of the non-blocking background pre-warm job for [`PlayAudioCue::FfylHeartbeat`].
///
/// `Ak_Play_FX_Player_Down_State` (`37.9 s`, `~14.5 MiB` stereo PCM) is intentionally omitted from
/// [`EXTENDED_BG_PREWARM_CUES`] so startup stays fast and within its clip cache budget; gameplay maps
/// instead launch [`PlayAudioBridge::prewarm_ffyl_heartbeat_async`] off the main thread
/// (**UNVERIFIED** host budget).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FfylPrewarmState {
    /// No background pre-warm job has been launched yet.
    Idle,
    /// A background decode thread is currently running or awaiting main-thread cache drain.
    InFlight,
    /// `FfylHeartbeat` is resident in [`AudioEngine`]'s bounded clip cache.
    Ready,
    /// Pre-warm completed without caching a clip (missing event, decode error, or cache bound reached).
    Unavailable,
}

const FFYL_PREWARM_STATE_IDLE: u8 = 0;
const FFYL_PREWARM_STATE_IN_FLIGHT: u8 = 1;
const FFYL_PREWARM_STATE_WORKER_DONE_OK: u8 = 2;
const FFYL_PREWARM_STATE_WORKER_DONE_ERR: u8 = 3;
const FFYL_PREWARM_STATE_READY: u8 = 4;
const FFYL_PREWARM_STATE_UNAVAILABLE: u8 = 5;

struct FfylHeartbeatPrewarmHandle {
    shutdown: Arc<AtomicBool>,
    resolved_event: Arc<Mutex<Option<&'static str>>>,
    join_handle: Option<thread::JoinHandle<()>>,
}

impl Drop for FfylHeartbeatPrewarmHandle {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

/// Edge-triggered open/close audio transition tracker for the ECHO `StatusMenu`
/// (**UNVERIFIED** host UI transition cadence).
///
/// Fires [`PlayAudioCue::EchoOpen`] strictly on `false -> true`, [`PlayAudioCue::EchoClose`]
/// strictly on `true -> false`, and returns `None` when remaining `true -> true` (e.g. cycling
/// `Tab` / `I` / `K` / `M` / `L` / `B` tabs inside ECHO) or `false -> false`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EchoMenuAudioEdgeTracker {
    was_open: bool,
}

impl EchoMenuAudioEdgeTracker {
    /// Creates a new tracker initialized in the closed (`false`) state.
    pub const fn new() -> Self {
        Self { was_open: false }
    }

    /// Returns whether the ECHO `StatusMenu` was last observed open.
    pub const fn is_open(&self) -> bool {
        self.was_open
    }

    /// Updates the tracked ECHO `StatusMenu` open state and returns the edge-triggered cue, if any.
    pub fn update(&mut self, is_open: bool) -> Option<PlayAudioCue> {
        let prev = self.was_open;
        self.was_open = is_open;
        match (prev, is_open) {
            (false, true) => Some(PlayAudioCue::EchoOpen),
            (true, false) => Some(PlayAudioCue::EchoClose),
            _ => None,
        }
    }

    /// Alias for [`Self::update`] matching bridge transition-sync naming.
    pub fn sync_open(&mut self, is_open: bool) -> Option<PlayAudioCue> {
        self.update(is_open)
    }

    /// Resets the tracker back to closed (`false`), e.g. on map travel or reload, without emitting
    /// a spurious [`PlayAudioCue::EchoClose`] transition.
    pub fn reset(&mut self) {
        self.was_open = false;
    }
}

struct BackgroundPrewarmHandle {
    resolved_rx: mpsc::Receiver<(PlayAudioCue, &'static str)>,
    done: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    join_handle: Option<thread::JoinHandle<()>>,
}

impl Drop for BackgroundPrewarmHandle {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

/// Bridges live [`Snapshot`] updates and explicit gameplay triggers to [`AudioEngine`].
pub struct PlayAudioBridge {
    engine: AudioEngine,
    resolved_cues: BTreeMap<PlayAudioCue, &'static str>,
    last_triggered_event: Option<&'static str>,
    prewarmed_clips: usize,
    bg_prewarm: Option<BackgroundPrewarmHandle>,
    ffyl_prewarm_state: Arc<AtomicU8>,
    ffyl_prewarm: Option<FfylHeartbeatPrewarmHandle>,
    echo_menu_edge: EchoMenuAudioEdgeTracker,
    ambience_active: bool,
    phaselock_loop_active: bool,
    total_triggered: u64,
    last_frame_cues: Vec<PlayAudioCue>,
    last_reload_notifies: Vec<ReloadNotifyKind>,
    last_arms_action: Option<ArmsAction>,
    last_weapon_slot: Option<usize>,
    phaselock_was_active: bool,
    last_eye: Option<[f32; 3]>,
    last_listener: Option<SpatialAudioListener>,
    bob_time: f64,
    last_bob_step: i32,
    was_rising: bool,
    was_falling: bool,
    last_shield: Option<f32>,
    shield_was_recharging: bool,
    last_down_phase: DownPhase,
    last_second_wind_active: bool,
    last_health_ratio: Option<f32>,
    low_health_warning_armed: bool,
    low_health_heartbeat_active: bool,
    heartbeat_elapsed_sec: f32,
    last_heartbeat_gain: f32,
    last_pause_open: bool,
    last_exp_level: Option<i32>,
    footstep_surface: FootstepSurface,
    map_default_footstep_surface: FootstepSurface,
    map_is_glacial: bool,
    map_exploration_music: ZoneMusicTrack,
    zone_music: ZoneMusicController,
    zone_music_loop_track: ZoneMusicTrack,
    combat_music_engaged: bool,
    combat_music_cooldown_remaining_sec: f32,
    pre_combat_zone_music: Option<ZoneMusicTrack>,
    music_intensity: DynamicMusicStateMachine,
    last_boss_active: bool,
    npc_voice: NpcVoiceDirector,
    npc_footsteps: NpcFootstepTracker,
    last_npc_footsteps: Vec<NpcFootstepEvent>,
    reload_scheduler: ReloadNotifyScheduler,
    spatial_ambient: crate::audio::SpatialAmbientLoopManager,
    sound_volumes: crate::audio::SoundVolumeManager,
    synth_fallback_cache: BTreeMap<PlayAudioCue, Arc<PcmClip>>,
    cue_cooldowns: BTreeMap<PlayAudioCue, f32>,
}

impl PlayAudioBridge {
    /// Opens an optional live OS audio engine for `cooked_dir` with non-blocking async decode enabled, kicks off
    /// background prewarming of hot gameplay, container, and story cues off the main thread (so startup does not
    /// block on decoding 50+ `.wem` Vorbis clips), and starts map ambience when configured.
    pub fn new(cooked_dir: &Path, map_name: &str) -> Self {
        let engine = AudioEngine::new_optional(cooked_dir).with_async_decode(true);
        let mut bridge = Self::from_engine_internal(engine, map_name, false);
        let _ = bridge.start_background_prewarm();
        if is_gameplay_map_name(map_name) {
            let _ = bridge.prewarm_ffyl_heartbeat_async();
        }
        if let Some(amb_cue) = crate::audio::ambient_cue_for_map(map_name) {
            bridge.start_map_ambience(amb_cue);
        }
        bridge
    }

    /// Creates a deterministic headless bridge (never opens hardware audio devices) for tests and `--slice-gate`.
    pub fn new_headless(cooked_dir: Option<&Path>, sample_rate: u32, map_name: &str) -> Self {
        let engine = AudioEngine::new_headless(cooked_dir, sample_rate);
        Self::from_engine_internal(engine, map_name, true)
    }

    /// Creates a headless bridge with async decode enabled and no synchronous prewarm so tests can exercise
    /// [`Self::start_background_prewarm`] and [`Self::drain_background_prewarm`] without touching hardware audio.
    #[cfg(test)]
    pub(crate) fn new_headless_async(cooked_dir: Option<&Path>, sample_rate: u32, map_name: &str) -> Self {
        let engine = AudioEngine::new_headless(cooked_dir, sample_rate).with_async_decode(true);
        Self::from_engine_internal(engine, map_name, false)
    }

    fn from_engine_internal(engine: AudioEngine, map_name: &str, sync_prewarm: bool) -> Self {
        let mut bridge = Self {
            engine,
            resolved_cues: BTreeMap::new(),
            last_triggered_event: None,
            prewarmed_clips: 0,
            bg_prewarm: None,
            ffyl_prewarm_state: Arc::new(AtomicU8::new(FFYL_PREWARM_STATE_IDLE)),
            ffyl_prewarm: None,
            echo_menu_edge: EchoMenuAudioEdgeTracker::new(),
            ambience_active: false,
            phaselock_loop_active: false,
            total_triggered: 0,
            last_frame_cues: Vec::new(),
            last_reload_notifies: Vec::new(),
            last_arms_action: None,
            last_weapon_slot: None,
            phaselock_was_active: false,
            last_eye: None,
            last_listener: None,
            bob_time: 0.0,
            last_bob_step: INITIAL_BOB_STEP,
            was_rising: false,
            was_falling: false,
            last_shield: None,
            shield_was_recharging: false,
            last_down_phase: DownPhase::Alive,
            last_second_wind_active: false,
            last_health_ratio: None,
            low_health_warning_armed: true,
            low_health_heartbeat_active: false,
            heartbeat_elapsed_sec: 0.0,
            last_heartbeat_gain: 0.0,
            last_pause_open: false,
            last_exp_level: None,
            footstep_surface: footstep_surface_for_map(map_name),
            map_default_footstep_surface: footstep_surface_for_map(map_name),
            map_is_glacial: is_glacial_opening_map(map_name),
            map_exploration_music: crate::audio::zone_music_track_for_map(map_name),
            zone_music: ZoneMusicController::new(),
            zone_music_loop_track: ZoneMusicTrack::None,
            combat_music_engaged: false,
            combat_music_cooldown_remaining_sec: 0.0,
            pre_combat_zone_music: None,
            music_intensity: DynamicMusicStateMachine::new(),
            last_boss_active: false,
            npc_voice: NpcVoiceDirector::new(),
            npc_footsteps: NpcFootstepTracker::new(),
            last_npc_footsteps: Vec::new(),
            reload_scheduler: ReloadNotifyScheduler::new(),
            spatial_ambient: crate::audio::SpatialAmbientLoopManager::new(),
            sound_volumes: crate::audio::SoundVolumeManager::new(),
            synth_fallback_cache: BTreeMap::new(),
            cue_cooldowns: BTreeMap::new(),
        };
        if sync_prewarm {
            bridge.prewarm_core_cues();
            if let Some(amb_cue) = crate::audio::ambient_cue_for_map(map_name) {
                bridge.start_map_ambience(amb_cue);
            }
        }
        bridge
    }

    /// Launches a dedicated non-blocking `"ow-audio-prewarm"` background thread to decode [`CORE_PREWARM_CUES`],
    /// active-surface footsteps + sprint footsteps, [`STARTER_WEAPON_PREWARM_EVENTS`], and
    /// [`CONTAINER_AND_STORY_PREWARM_EVENTS`] into [`AudioEngine`]'s clip cache without stalling the main thread.
    ///
    /// Returns `true` if a new background prewarm thread was started, or `false` if no Wwise store is open or a
    /// prewarm thread is already running.
    pub fn start_background_prewarm(&mut self) -> bool {
        if self.bg_prewarm.is_some() {
            return false;
        }
        let Some(store) = self.engine.store_arc() else {
            return false;
        };
        let vo_catalog = self.engine.vo_catalog_arc();
        let clip_tx = self.engine.async_result_sender();
        let sample_rate = self.engine.output_sample_rate();
        let surface = self.footstep_surface;
        let map_is_glacial = self.map_is_glacial;
        let (resolved_tx, resolved_rx) = mpsc::channel::<(PlayAudioCue, &'static str)>();
        let done = Arc::new(AtomicBool::new(false));
        let shutdown = Arc::new(AtomicBool::new(false));
        let done_worker = Arc::clone(&done);
        let shutdown_worker = Arc::clone(&shutdown);

        let handle = thread::Builder::new()
            .name("ow-audio-prewarm".to_string())
            .spawn(move || {
                let mut seen_sources: BTreeSet<WwiseSourceRef> = BTreeSet::new();
                let mut warm_event = |event_name: &str, switches: &[u32], max_clips: usize| -> bool {
                    if shutdown_worker.load(Ordering::Acquire) {
                        return false;
                    }
                    let layers = store.resolve_event_action_layers_with_switches(event_name, switches);
                    if layers.is_empty() {
                        return false;
                    }
                    let max_len = layers.iter().map(Vec::len).max().unwrap_or(0);
                    let mut count = 0usize;
                    let mut resolved_any = false;
                    for idx in 0..max_len {
                        for layer in &layers {
                            if shutdown_worker.load(Ordering::Acquire) || count >= max_clips {
                                return resolved_any;
                            }
                            if let Some(&src) = layer.get(idx) {
                                resolved_any = true;
                                count += 1;
                                if seen_sources.insert(src) {
                                    let clip = decode_clip_from_sources(
                                        Some(&store),
                                        &vo_catalog,
                                        src,
                                        sample_rate,
                                        false,
                                    );
                                    if clip_tx.send(AsyncDecodeResult::prewarm_clip(src, clip)).is_err() {
                                        return resolved_any;
                                    }
                                }
                            }
                        }
                    }
                    resolved_any
                };

                // On Glacial / opening maps, prioritize the Eye-Rip cinematic stem, Knuckle Dragger titlecard,
                // Bullymong/Claptrap Eye-Rip foley, and Eye-Rip VO lines FIRST so entering Claptrap's Place never
                // stalls or misses Eye-Rip audio while slower background items warm.
                if map_is_glacial {
                    for &(event_name, max_clips) in GLACIAL_EYE_RIP_PREWARM_EVENTS {
                        if shutdown_worker.load(Ordering::Acquire) {
                            break;
                        }
                        let _ = warm_event(event_name, &[], max_clips);
                    }
                    if !vo_catalog.is_empty() {
                        let mut seen_vo: BTreeSet<(u32, bool)> = BTreeSet::new();
                        for &(vo_event, is_echo) in GLACIAL_EYE_RIP_VO_PREWARM_EVENTS {
                            if shutdown_worker.load(Ordering::Acquire) {
                                break;
                            }
                            let vo_sources = vo_catalog.resolve_event_sources(vo_event);
                            if let Some(&src) = vo_sources.first()
                                && seen_vo.insert((src.source_id, is_echo))
                            {
                                let clip = decode_clip_from_sources(
                                    Some(&store),
                                    &vo_catalog,
                                    src,
                                    sample_rate,
                                    is_echo,
                                );
                                if clip_tx
                                    .send(AsyncDecodeResult::prewarm_vo_clip(src.source_id, is_echo, clip))
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        }
                    }
                }

                let mut resolved_cues_local: BTreeSet<PlayAudioCue> = BTreeSet::new();
                for &(cue, max_clips) in CORE_PREWARM_CUES {
                    if shutdown_worker.load(Ordering::Acquire) {
                        break;
                    }
                    let switches = cue_switches_for_surface(cue, surface);
                    for &candidate in cue_candidates(cue) {
                        if warm_event(candidate, switches, max_clips) {
                            resolved_cues_local.insert(cue);
                            let _ = resolved_tx.send((cue, candidate));
                            break;
                        }
                    }
                }

                let active_footstep = footstep_cue_for_surface(surface);
                if !shutdown_worker.load(Ordering::Acquire) && !resolved_cues_local.contains(&active_footstep) {
                    let switches = cue_switches_for_surface(active_footstep, surface);
                    for &candidate in cue_candidates(active_footstep) {
                        if warm_event(candidate, switches, 6) {
                            let _ = resolved_tx.send((active_footstep, candidate));
                            break;
                        }
                    }
                }

                if !shutdown_worker.load(Ordering::Acquire) {
                    let sprint_switches = surface_movement_switches(surface);
                    let _ = warm_event(SPRINT_FOOTSTEP_EVENT, sprint_switches, 6);
                }

                for &(event_name, max_clips) in STARTER_WEAPON_PREWARM_EVENTS {
                    if shutdown_worker.load(Ordering::Acquire) {
                        break;
                    }
                    let _ = warm_event(event_name, &[SWITCH_FIRST_PERSON], max_clips);
                }

                for &(event_name, max_clips) in CONTAINER_AND_STORY_PREWARM_EVENTS {
                    if shutdown_worker.load(Ordering::Acquire) {
                        break;
                    }
                    let _ = warm_event(event_name, &[SWITCH_FIRST_PERSON], max_clips);
                }

                for &(cue, max_clips) in EXTENDED_BG_PREWARM_CUES {
                    if shutdown_worker.load(Ordering::Acquire) {
                        break;
                    }
                    let switches = cue_switches_for_surface(cue, surface);
                    for &candidate in cue_candidates(cue) {
                        if warm_event(candidate, switches, max_clips) {
                            resolved_cues_local.insert(cue);
                            let _ = resolved_tx.send((cue, candidate));
                            break;
                        }
                    }
                }

                done_worker.store(true, Ordering::Release);
            });

        let Ok(join_handle) = handle else {
            return false;
        };
        self.bg_prewarm = Some(BackgroundPrewarmHandle {
            resolved_rx,
            done,
            shutdown,
            join_handle: Some(join_handle),
        });
        true
    }

    /// Returns `true` when no background prewarm thread is currently in flight.
    pub fn is_background_prewarm_finished(&self) -> bool {
        self.bg_prewarm
            .as_ref()
            .is_none_or(|bg| bg.done.load(Ordering::Acquire))
    }

    /// Launches an idempotent, non-blocking `"ow-audio-ffyl-prewarm"` background thread to decode
    /// [`PlayAudioCue::FfylHeartbeat`] (`Ak_Play_FX_Player_Down_State`, ~37.9 s / ~14.5 MiB stereo PCM)
    /// into [`AudioEngine`]'s bounded clip cache so the player's first FFYL entry never stalls the main
    /// thread (**UNVERIFIED** host budget).
    ///
    /// Safe to call repeatedly: never spawns duplicate threads. Returns `true` only when a new worker
    /// thread was started, or `false` if no Wwise store is open, the clip is already cached, or a
    /// pre-warm attempt is already in flight or settled.
    pub fn prewarm_ffyl_heartbeat_async(&mut self) -> bool {
        if self.ffyl_prewarm_state.load(Ordering::Acquire) != FFYL_PREWARM_STATE_IDLE {
            return false;
        }
        let switches = cue_switches_for_surface(PlayAudioCue::FfylHeartbeat, self.footstep_surface);
        for &candidate in cue_candidates(PlayAudioCue::FfylHeartbeat) {
            if self.engine.is_event_prewarmed(candidate, switches) {
                self.resolved_cues
                    .entry(PlayAudioCue::FfylHeartbeat)
                    .or_insert(candidate);
                self.ffyl_prewarm_state
                    .store(FFYL_PREWARM_STATE_READY, Ordering::Release);
                return false;
            }
        }
        let Some(store) = self.engine.store_arc() else {
            return false;
        };
        if self
            .ffyl_prewarm_state
            .compare_exchange(
                FFYL_PREWARM_STATE_IDLE,
                FFYL_PREWARM_STATE_IN_FLIGHT,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
        {
            return false;
        }

        let vo_catalog = self.engine.vo_catalog_arc();
        let clip_tx = self.engine.async_result_sender();
        let sample_rate = self.engine.output_sample_rate();
        let state_worker = Arc::clone(&self.ffyl_prewarm_state);
        let shutdown = Arc::new(AtomicBool::new(false));
        let shutdown_worker = Arc::clone(&shutdown);
        let resolved_event = Arc::new(Mutex::new(None));
        let resolved_worker = Arc::clone(&resolved_event);

        let spawn_res = thread::Builder::new()
            .name("ow-audio-ffyl-prewarm".to_string())
            .spawn(move || {
                let mut seen_sources: BTreeSet<WwiseSourceRef> = BTreeSet::new();
                let mut decoded_any = false;
                let mut winning_event: Option<&'static str> = None;

                for &candidate in cue_candidates(PlayAudioCue::FfylHeartbeat) {
                    if shutdown_worker.load(Ordering::Acquire) {
                        break;
                    }
                    let layers = store.resolve_event_action_layers_with_switches(candidate, switches);
                    if layers.is_empty() {
                        continue;
                    }
                    let mut layer_hit = false;
                    for layer in &layers {
                        if shutdown_worker.load(Ordering::Acquire) {
                            break;
                        }
                        if let Some(&src) = layer.first() {
                            layer_hit = true;
                            if seen_sources.insert(src) {
                                let clip = decode_clip_from_sources(
                                    Some(&store),
                                    &vo_catalog,
                                    src,
                                    sample_rate,
                                    false,
                                );
                                if clip.is_some() {
                                    decoded_any = true;
                                }
                                if shutdown_worker.load(Ordering::Acquire) {
                                    break;
                                }
                                if clip_tx.send(AsyncDecodeResult::prewarm_clip(src, clip)).is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    if layer_hit {
                        winning_event = Some(candidate);
                        break;
                    }
                }

                if let Some(ev) = winning_event {
                    match resolved_worker.lock() {
                        Ok(mut slot) => *slot = Some(ev),
                        Err(poisoned) => *poisoned.into_inner() = Some(ev),
                    }
                }
                let final_state = if decoded_any && !shutdown_worker.load(Ordering::Acquire) {
                    FFYL_PREWARM_STATE_WORKER_DONE_OK
                } else {
                    FFYL_PREWARM_STATE_WORKER_DONE_ERR
                };
                state_worker.store(final_state, Ordering::Release);
            });

        let Ok(join_handle) = spawn_res else {
            self.ffyl_prewarm_state
                .store(FFYL_PREWARM_STATE_IDLE, Ordering::Release);
            return false;
        };
        self.ffyl_prewarm = Some(FfylHeartbeatPrewarmHandle {
            shutdown,
            resolved_event,
            join_handle: Some(join_handle),
        });
        true
    }

    /// Returns the current lifecycle state of [`PlayAudioCue::FfylHeartbeat`] background pre-warming.
    pub fn ffyl_heartbeat_prewarm_state(&self) -> FfylPrewarmState {
        match self.ffyl_prewarm_state.load(Ordering::Acquire) {
            FFYL_PREWARM_STATE_IDLE => FfylPrewarmState::Idle,
            FFYL_PREWARM_STATE_IN_FLIGHT
            | FFYL_PREWARM_STATE_WORKER_DONE_OK
            | FFYL_PREWARM_STATE_WORKER_DONE_ERR => FfylPrewarmState::InFlight,
            FFYL_PREWARM_STATE_READY => FfylPrewarmState::Ready,
            _ => FfylPrewarmState::Unavailable,
        }
    }

    /// Returns `true` when no [`PlayAudioCue::FfylHeartbeat`] background pre-warm worker thread is
    /// currently executing (a finished worker may still need [`Self::poll_async_decodes`] to move its
    /// decoded clip into `clip_cache`).
    pub fn is_ffyl_heartbeat_prewarm_worker_finished(&self) -> bool {
        !matches!(
            self.ffyl_prewarm_state.load(Ordering::Acquire),
            FFYL_PREWARM_STATE_IN_FLIGHT
        )
    }

    /// Cancels any in-flight [`PlayAudioCue::FfylHeartbeat`] background pre-warm thread cleanly
    /// (e.g. on map travel). If the clip was not already [`FfylPrewarmState::Ready`], resets the
    /// lifecycle state back to [`FfylPrewarmState::Idle`] so a subsequent gameplay map can launch a
    /// fresh pre-warm without wedging in [`FfylPrewarmState::Unavailable`].
    pub fn cancel_ffyl_heartbeat_prewarm(&mut self) {
        if let Some(mut handle) = self.ffyl_prewarm.take() {
            handle.shutdown.store(true, Ordering::Release);
            if let Some(join_handle) = handle.join_handle.take() {
                let _ = join_handle.join();
            }
        }
        let cur = self.ffyl_prewarm_state.load(Ordering::Acquire);
        if cur != FFYL_PREWARM_STATE_READY {
            self.ffyl_prewarm_state
                .store(FFYL_PREWARM_STATE_IDLE, Ordering::Release);
        }
    }

    /// Waits for any in-flight [`PlayAudioCue::FfylHeartbeat`] background pre-warm thread to exit,
    /// drains its decoded clip into [`AudioEngine`]'s bounded clip cache, and returns the settled
    /// [`FfylPrewarmState`]. Intended for deterministic tests and diagnostics.
    pub fn drain_ffyl_heartbeat_prewarm(&mut self) -> FfylPrewarmState {
        if let Some(mut handle) = self.ffyl_prewarm.take() {
            if let Some(join_handle) = handle.join_handle.take() {
                let _ = join_handle.join();
            }
            let _ = self.poll_async_decodes();
            let ev = match handle.resolved_event.lock() {
                Ok(slot) => *slot,
                Err(poisoned) => *poisoned.into_inner(),
            };
            self.finalize_ffyl_prewarm_state(ev);
        } else {
            let _ = self.poll_async_decodes();
        }
        self.ffyl_heartbeat_prewarm_state()
    }

    fn finalize_ffyl_prewarm_state(&mut self, winning_event: Option<&'static str>) {
        let switches = cue_switches_for_surface(PlayAudioCue::FfylHeartbeat, self.footstep_surface);
        if let Some(ev) = winning_event {
            self.resolved_cues
                .entry(PlayAudioCue::FfylHeartbeat)
                .or_insert(ev);
            if self.engine.is_event_prewarmed(ev, switches) {
                self.ffyl_prewarm_state
                    .store(FFYL_PREWARM_STATE_READY, Ordering::Release);
                return;
            }
        }
        for &candidate in cue_candidates(PlayAudioCue::FfylHeartbeat) {
            if self.engine.is_event_prewarmed(candidate, switches) {
                self.resolved_cues
                    .entry(PlayAudioCue::FfylHeartbeat)
                    .or_insert(candidate);
                self.ffyl_prewarm_state
                    .store(FFYL_PREWARM_STATE_READY, Ordering::Release);
                return;
            }
        }
        self.ffyl_prewarm_state
            .store(FFYL_PREWARM_STATE_UNAVAILABLE, Ordering::Release);
    }

    /// Non-blocking drain of completed async decodes and background prewarm cue resolutions into this bridge.
    ///
    /// Returns the number of newly cached clips drained during this call.
    pub fn poll_async_decodes(&mut self) -> usize {
        let drained = self.engine.poll_async_decodes();
        if let Some(bg) = self.bg_prewarm.as_ref() {
            while let Ok((cue, event_name)) = bg.resolved_rx.try_recv() {
                self.resolved_cues.entry(cue).or_insert(event_name);
            }
            if bg.done.load(Ordering::Acquire)
                && let Some(mut finished) = self.bg_prewarm.take()
            {
                if let Some(handle) = finished.join_handle.take() {
                    let _ = handle.join();
                }
                while let Ok((cue, event_name)) = finished.resolved_rx.try_recv() {
                    self.resolved_cues.entry(cue).or_insert(event_name);
                }
            }
        }
        let ffyl_state = self.ffyl_prewarm_state.load(Ordering::Acquire);
        if matches!(
            ffyl_state,
            FFYL_PREWARM_STATE_WORKER_DONE_OK | FFYL_PREWARM_STATE_WORKER_DONE_ERR
        ) && let Some(mut finished) = self.ffyl_prewarm.take()
        {
            if let Some(handle) = finished.join_handle.take() {
                let _ = handle.join();
            }
            let ev = match finished.resolved_event.lock() {
                Ok(slot) => *slot,
                Err(poisoned) => *poisoned.into_inner(),
            };
            self.finalize_ffyl_prewarm_state(ev);
        }
        drained
    }

    /// Waits for any active background prewarm thread to finish and drains all prewarmed clips and resolved cue
    /// names into this bridge (for deterministic headless tests).
    pub fn drain_background_prewarm(&mut self) -> usize {
        if let Some(mut bg) = self.bg_prewarm.take() {
            if let Some(handle) = bg.join_handle.take() {
                let _ = handle.join();
            }
            while let Ok((cue, event_name)) = bg.resolved_rx.try_recv() {
                self.resolved_cues.entry(cue).or_insert(event_name);
            }
        }
        self.engine.drain_async_decodes()
    }

    fn prewarm_core_cues(&mut self) {
        if self.engine.store().is_none() {
            return;
        }
        for &(cue, max_clips) in CORE_PREWARM_CUES {
            let switches = cue_switches_for_surface(cue, self.footstep_surface);
            for &candidate in cue_candidates(cue) {
                let warmed = self.engine.prewarm_event_max_with_switches(candidate, switches, max_clips);
                if warmed > 0 {
                    self.resolved_cues.insert(cue, candidate);
                    self.prewarmed_clips = self.prewarmed_clips.saturating_add(warmed);
                    break;
                }
            }
        }
        // Prewarm the active map's footstep cue (if not already warmed in CORE_PREWARM_CUES) plus sprint footsteps
        // (`Ak_Play_Fs_Run`) on the active physical-material surface so the very first walk or sprint step never hitches.
        let active_footstep = footstep_cue_for_surface(self.footstep_surface);
        if !self.resolved_cues.contains_key(&active_footstep) {
            let switches = cue_switches_for_surface(active_footstep, self.footstep_surface);
            for &candidate in cue_candidates(active_footstep) {
                let warmed = self.engine.prewarm_event_max_with_switches(candidate, switches, 6);
                if warmed > 0 {
                    self.resolved_cues.insert(active_footstep, candidate);
                    self.prewarmed_clips = self.prewarmed_clips.saturating_add(warmed);
                    break;
                }
            }
        }
        let sprint_switches = surface_movement_switches(self.footstep_surface);
        let warmed_sprint = self
            .engine
            .prewarm_event_max_with_switches(SPRINT_FOOTSTEP_EVENT, sprint_switches, 6);
        self.prewarmed_clips = self.prewarmed_clips.saturating_add(warmed_sprint);
        for &(event_name, max_clips) in STARTER_WEAPON_PREWARM_EVENTS {
            let warmed = self
                .engine
                .prewarm_event_max_with_switches(event_name, &[SWITCH_FIRST_PERSON], max_clips);
            self.prewarmed_clips = self.prewarmed_clips.saturating_add(warmed);
        }
    }

    fn start_map_ambience(&mut self, cue: PlayAudioCue) -> bool {
        if self.engine.store().is_none() {
            return false;
        }
        let gain = cue_default_gain(cue);
        let switches = cue_switches(cue);
        for &candidate in cue_candidates(cue) {
            if self
                .engine
                .play_looping_event_with_switches(SANCTUARY_AMBIENCE_LOOP_TAG, candidate, switches, gain)
            {
                self.resolved_cues.insert(cue, candidate);
                self.prewarmed_clips = self.prewarmed_clips.saturating_add(1);
                self.ambience_active = true;
                return true;
            }
        }
        false
    }

    /// Stops the Sanctuary ambient loop if active; returns `true` if a loop was stopped.
    pub fn stop_ambience(&mut self) -> bool {
        let stopped = self.engine.stop_loop(SANCTUARY_AMBIENCE_LOOP_TAG);
        self.ambience_active = false;
        stopped
    }

    /// Returns `true` when the sustained Phaselock orb loop (`PHASELOCK_LOOP_TAG`) is currently playing.
    pub fn phaselock_loop_active(&self) -> bool {
        self.phaselock_loop_active
    }

    /// Stops the sustained Phaselock orb loop if active; returns `true` if a loop voice was stopped.
    pub fn stop_phaselock_loop(&mut self) -> bool {
        let stopped = self.engine.stop_loop(PHASELOCK_LOOP_TAG);
        self.phaselock_loop_active = false;
        stopped
    }

    /// Returns the effective Wwise switch IDs used by this bridge for `cue` (surface-aware for `Jump`, `Land`,
    /// and `Footstep`).
    pub fn switches_for_cue(&self, cue: PlayAudioCue) -> &'static [u32] {
        cue_switches_for_surface(cue, self.footstep_surface)
    }

    /// Shared access to the reload `Clip_Out`/`Clip_In` notify scheduler.
    pub fn reload_scheduler(&self) -> &ReloadNotifyScheduler {
        &self.reload_scheduler
    }

    /// Reload notifies (`ClipOut`, `ClipIn`) fired during the most recent [`Self::sync_snapshot`] call.
    pub fn last_reload_notifies(&self) -> &[ReloadNotifyKind] {
        &self.last_reload_notifies
    }

    /// Arms the reload `Clip_Out`/`Clip_In` notify scheduler explicitly for `profile` and `duration_sec`.
    pub fn start_reload_notifies(&mut self, profile: WeaponAudioProfile, duration_sec: f32) {
        self.reload_scheduler.start(profile, duration_sec);
    }

    /// Immediately cancels any pending reload `Clip_Out`/`Clip_In` notifies.
    pub fn cancel_reload_notifies(&mut self) {
        self.reload_scheduler.cancel();
    }

    /// Requests a zone music track transition (**UNVERIFIED** host stand-in).
    ///
    /// Calling this with the track already desired/active is a no-op with zero duplicate restarts.
    /// Smooth crossfades advance on subsequent [`Self::update_zone_music`] / [`Self::sync_snapshot`] ticks.
    pub fn set_zone_music(&mut self, track: ZoneMusicTrack) {
        if self.zone_music.set_desired_track(track) {
            self.sync_zone_music_mixer();
        }
    }

    /// Returns the currently active zone music track from [`ZoneMusicController`].
    pub fn active_zone_music(&self) -> ZoneMusicTrack {
        self.zone_music.active_track()
    }

    /// Advances the zone music crossfade envelope by `dt` seconds and updates [`AudioEngine`] loop gain/playback.
    pub fn update_zone_music(&mut self, dt: f32) {
        let action = self.zone_music.update(dt);
        if action != ZoneMusicAction::None {
            self.sync_zone_music_mixer();
        }
    }

    /// Shared access to the underlying [`ZoneMusicController`].
    pub fn zone_music_controller(&self) -> &ZoneMusicController {
        &self.zone_music
    }

    /// Attempts to play a Sanctuary NPC voice bark (`NpcVoice*`) at simulation time `now_s` (seconds) and optional
    /// 3D world position `pos`, gated by [`NpcVoiceDirector`] per-NPC cooldown and single-voice overlap prevention
    /// (**UNVERIFIED** host timing).
    ///
    /// Returns `true` if the director admitted the line and [`AudioEngine`] queued a playable voice.
    pub fn try_play_npc_voice(&mut self, cue: PlayAudioCue, now_s: f64, pos: Option<[f32; 3]>) -> bool {
        if !cue.is_npc_voice() || !now_s.is_finite() {
            return false;
        }
        if let Some(p) = pos
            && !p.iter().all(|c| c.is_finite())
        {
            return false;
        }
        if !self.npc_voice.can_play(cue, now_s) || self.engine.has_pending_dialog_audio() {
            return false;
        }
        let played = match (pos, self.last_listener) {
            (Some([x, y, z]), Some(listener)) => self.trigger_spatial_cue(
                cue,
                &listener,
                [f64::from(x), f64::from(y), f64::from(z)],
                NPC_VOICE_MAX_DISTANCE_UU,
            ),
            _ => self.trigger(cue),
        };
        if played {
            let _ = self.npc_voice.try_begin(cue, now_s);
            true
        } else {
            false
        }
    }

    /// Shared access to the [`NpcVoiceDirector`] gating Sanctuary NPC barks.
    pub fn npc_voice_director(&self) -> &NpcVoiceDirector {
        &self.npc_voice
    }

    /// Shared access to the [`NpcFootstepTracker`] driving spatialized NPC/enemy/Claptrap footsteps.
    pub fn npc_footsteps(&self) -> &NpcFootstepTracker {
        &self.npc_footsteps
    }

    /// Spatialized NPC/enemy/Claptrap footstep events emitted during the most recent tick.
    pub fn last_npc_footsteps(&self) -> &[NpcFootstepEvent] {
        &self.last_npc_footsteps
    }

    /// Clears all NPC/enemy/Claptrap stride state and recent footstep events (e.g. on map reset).
    pub fn reset_npc_footsteps(&mut self) {
        self.npc_footsteps.clear();
        self.last_npc_footsteps.clear();
    }

    /// Advances [`NpcFootstepTracker`] against `actors` using a caller-supplied per-actor surface
    /// resolver (e.g. `|a| world.classify_surface_at(...)`) and emits spatialized 3D `Footstep*`
    /// cues into [`AudioEngine`] (**UNVERIFIED** host stride/distance/voice-cap tunings).
    ///
    /// Never triggers `Ak_Play_Claptrap_Run_Short_*` AnimNotify servo spam.
    pub fn update_npc_footsteps_with_surface<F>(
        &mut self,
        actors: &[StoryActorDrawInstance],
        listener: &SpatialAudioListener,
        dt: f32,
        resolve_surface: F,
    ) -> usize
    where
        F: FnMut(&StoryActorDrawInstance) -> FootstepSurface,
    {
        self.last_npc_footsteps.clear();
        let events = self.npc_footsteps.update(actors, listener.eye, dt, resolve_surface);
        for ev in &events {
            let switches = cue_switches_for_surface(ev.cue, ev.surface);
            let gain = cue_default_gain(ev.cue) * ev.gain_scale;
            let mut played = false;
            if let Some(&cached) = self.resolved_cues.get(&ev.cue)
                && self.engine.play_event_spatial(
                    cached,
                    switches,
                    listener,
                    ev.position_uu,
                    gain,
                    NPC_FOOTSTEP_MAX_DISTANCE_UU,
                )
            {
                self.last_triggered_event = Some(cached);
                self.total_triggered = self.total_triggered.saturating_add(1);
                played = true;
            }
            if !played {
                for &candidate in cue_candidates(ev.cue) {
                    if self.engine.play_event_spatial(
                        candidate,
                        switches,
                        listener,
                        ev.position_uu,
                        gain,
                        NPC_FOOTSTEP_MAX_DISTANCE_UU,
                    ) {
                        self.resolved_cues.insert(ev.cue, candidate);
                        self.last_triggered_event = Some(candidate);
                        self.total_triggered = self.total_triggered.saturating_add(1);
                        break;
                    }
                }
            }
        }
        let count = events.len();
        self.last_npc_footsteps = events;
        count
    }

    /// Mutable access to the [`NpcVoiceDirector`] (e.g. to reset cooldowns on map change).
    pub fn npc_voice_director_mut(&mut self) -> &mut NpcVoiceDirector {
        &mut self.npc_voice
    }

    fn sync_zone_music_mixer(&mut self) {
        let active = self.zone_music.active_track();
        let Some(cue) = active.cue() else {
            if self.zone_music_loop_track != ZoneMusicTrack::None {
                let _ = self.engine.stop_loop(ZONE_MUSIC_LOOP_TAG);
                self.zone_music_loop_track = ZoneMusicTrack::None;
            }
            return;
        };

        // `AudioMixer`'s `AudioBus::Music` carries `music_volume` linearly so we pass only the
        // cue gain * crossfade envelope here (never squared).
        let scaled_gain = cue_default_gain(cue) * self.zone_music.crossfade_gain();
        if self.zone_music_loop_track != active {
            let _ = self.engine.stop_loop(ZONE_MUSIC_LOOP_TAG);
            self.zone_music_loop_track = active;
            let _ = self.start_zone_music_loop(cue, scaled_gain);
        } else {
            let _ = self.engine.set_loop_gain(ZONE_MUSIC_LOOP_TAG, scaled_gain);
        }
    }

    fn start_zone_music_loop(&mut self, cue: PlayAudioCue, gain: f32) -> bool {
        let switches = cue_switches(cue);
        if let Some(&cached) = self.resolved_cues.get(&cue)
            && self
                .engine
                .play_looping_event_with_switches(ZONE_MUSIC_LOOP_TAG, cached, switches, gain)
        {
            self.last_triggered_event = Some(cached);
            self.total_triggered = self.total_triggered.saturating_add(1);
            return true;
        }
        let first_match = self
            .engine
            .store()
            .and_then(|store| store.resolve_first_matching_event(cue_candidates(cue), switches))
            .map(|(name, _)| name);
        if let Some(candidate) = first_match
            && self
                .engine
                .play_looping_event_with_switches(ZONE_MUSIC_LOOP_TAG, candidate, switches, gain)
        {
            self.resolved_cues.insert(cue, candidate);
            self.last_triggered_event = Some(candidate);
            self.total_triggered = self.total_triggered.saturating_add(1);
            return true;
        }
        for &candidate in cue_candidates(cue) {
            if self
                .engine
                .play_looping_event_with_switches(ZONE_MUSIC_LOOP_TAG, candidate, switches, gain)
            {
                self.resolved_cues.insert(cue, candidate);
                self.last_triggered_event = Some(candidate);
                self.total_triggered = self.total_triggered.saturating_add(1);
                return true;
            }
        }
        false
    }

    /// Advances per-cue dedup cooldown timers by `dt` seconds (clamped to finite non-negative values).
    pub fn tick_cue_cooldowns(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        self.cue_cooldowns.retain(|_, rem| {
            *rem -= dt;
            rem.is_finite() && *rem > 1e-6
        });
    }

    /// Clears all active per-cue dedup cooldown timers immediately.
    pub fn reset_cue_cooldowns(&mut self) {
        self.cue_cooldowns.clear();
    }

    /// Returns the remaining cooldown duration (seconds) for `cue`, or `0.0` if ready.
    pub fn cue_cooldown_remaining(&self, cue: PlayAudioCue) -> f32 {
        self.cue_cooldowns.get(&cue).copied().unwrap_or(0.0).max(0.0)
    }

    fn is_cue_on_cooldown(&self, cue: PlayAudioCue) -> bool {
        self.cue_cooldowns.get(&cue).is_some_and(|&rem| rem.is_finite() && rem > 1e-6)
    }

    fn arm_cue_cooldown(&mut self, cue: PlayAudioCue) {
        let cd = cue_cooldown_sec(cue);
        if cd > 0.0 {
            self.cue_cooldowns.insert(cue, cd);
        }
    }

    fn should_auto_synth_fallback(&self, cue: PlayAudioCue) -> bool {
        if PlayAudioCue::ALL_W14.contains(&cue)
            || PlayAudioCue::ALL_W20.contains(&cue)
            || PlayAudioCue::ALL_W24.contains(&cue)
        {
            true
        } else {
            (cue == PlayAudioCue::HitmarkerCrit || cue == PlayAudioCue::PhaselockCast)
                && self.engine.store().is_some()
        }
    }

    fn get_or_build_synth_fallback(&mut self, cue: PlayAudioCue) -> Option<Arc<PcmClip>> {
        if let Some(cached) = self.synth_fallback_cache.get(&cue) {
            return Some(Arc::clone(cached));
        }
        let sr = self.engine.output_sample_rate();
        let clip = Arc::new(synthesize_cue_fallback_clip(cue, sr)?);
        self.synth_fallback_cache.insert(cue, Arc::clone(&clip));
        Some(clip)
    }

    /// Triggers `cue` via Wwise bank lookup first, falling back to its cached procedural synth clip
    /// (for all 15 [`PlayAudioCue::WAVE14_SYNTH_CUES`], including [`PlayAudioCue::HitmarkerCrit`]) even
    /// when running headless without Wwise archives.
    pub fn trigger_with_synth_fallback(&mut self, cue: PlayAudioCue) -> bool {
        if self.trigger(cue) {
            return true;
        }
        if self.is_cue_on_cooldown(cue) {
            return false;
        }
        let gain = cue_default_gain(cue);
        let bus = cue.audio_bus();
        let priority = cue.voice_priority();
        if let Some(synth_clip) = self.get_or_build_synth_fallback(cue)
            && self
                .engine
                .play_pcm_clip_on_bus_with_priority(synth_clip, gain, 0.0, bus, priority)
        {
            self.arm_cue_cooldown(cue);
            self.last_triggered_event = Some(cue.label());
            self.total_triggered = self.total_triggered.saturating_add(1);
            return true;
        }
        false
    }

    /// Triggers `cue` at [`cue_default_gain`], caching the winning BL2 event name for fast repeat playback.
    ///
    /// Returns `true` if a voice was queued in [`AudioEngine`].
    pub fn trigger(&mut self, cue: PlayAudioCue) -> bool {
        self.trigger_with_gain(cue, cue_default_gain(cue))
    }

    /// Explicit helper alias for [`Self::trigger`] (used by combat/mission/UI callers firing one-shot cues directly).
    pub fn trigger_cue(&mut self, cue: PlayAudioCue) -> bool {
        self.trigger(cue)
    }

    /// Dynamically resolves and triggers an Eye-Rip / Bullymong / KD boss intro token via [`eye_rip_cue_for_token`].
    pub fn trigger_eye_rip_token(&mut self, token: &str) -> bool {
        match eye_rip_cue_for_token(token) {
            Some(cue) => self.trigger(cue),
            None => false,
        }
    }

    /// Dynamically resolves and triggers a loot container / ice-pile token via [`loot_container_cue_for_token`].
    pub fn trigger_loot_container_token(&mut self, token: &str) -> bool {
        self.trigger(loot_container_cue_for_token(token))
    }

    /// Dynamically resolves and triggers a surface-switched bullet impact via [`bullet_impact_cue_for_surface`].
    pub fn trigger_bullet_impact_surface(&mut self, surface_or_material: &str) -> bool {
        self.trigger(bullet_impact_cue_for_surface(surface_or_material))
    }

    /// Plays a world or cinematic Wwise event: routes events matching [`is_cinematic_2d_event_name`]
    /// (`Ak_Play_Cin_*` / `Play_Cin_*`, e.g. `Ak_Play_Cin_Claptrap_Eye_Stolen`) through full-volume 2D center-panned
    /// playback without 3D distance attenuation, and all other world events through [`AudioEngine::play_event_spatial`]
    /// when `listener` is available (falling back to 2D when `listener` is `None`; **UNVERIFIED** host routing).
    pub fn play_world_or_cinematic_event(
        &mut self,
        event_name: &str,
        switches: &[u32],
        listener: Option<&SpatialAudioListener>,
        source: [f64; 3],
        gain: f32,
        max_distance_uu: f32,
    ) -> bool {
        if is_cinematic_2d_event_name(event_name) {
            return self.engine.play_event_with_switches(event_name, switches, gain);
        }
        match listener {
            Some(l) => self
                .engine
                .play_event_spatial(event_name, switches, l, source, gain, max_distance_uu),
            None => self.engine.play_event_with_switches(event_name, switches, gain),
        }
    }

    /// Triggers `cue` spatialized at 3D world position `source` relative to `listener` using [`cue_default_gain`]
    /// and [`compute_spatial_gain_pan`] (**UNVERIFIED** host stand-in).
    ///
    /// Returns `true` if an audible voice was queued in [`AudioEngine`].
    pub fn trigger_spatial_cue(
        &mut self,
        cue: PlayAudioCue,
        listener: &SpatialAudioListener,
        source: [f64; 3],
        max_distance_uu: f32,
    ) -> bool {
        if !max_distance_uu.is_finite() || max_distance_uu <= 0.0 {
            return false;
        }
        let base_gain = cue_default_gain(cue);
        let ref_dist = DEFAULT_SPATIAL_REF_DISTANCE_UU.min(max_distance_uu * 0.25);
        let (spatial_gain, _) = compute_spatial_gain_pan(listener, source, base_gain, ref_dist, max_distance_uu);
        if spatial_gain <= 1e-4 {
            return false;
        }
        let switches = cue_switches_for_surface(cue, self.footstep_surface);
        if let Some(&cached) = self.resolved_cues.get(&cue)
            && self
                .engine
                .play_event_spatial(cached, switches, listener, source, base_gain, max_distance_uu)
        {
            self.last_triggered_event = Some(cached);
            self.total_triggered = self.total_triggered.saturating_add(1);
            return true;
        }
        for &candidate in cue_candidates(cue) {
            if self
                .engine
                .play_event_spatial(candidate, switches, listener, source, base_gain, max_distance_uu)
            {
                self.resolved_cues.insert(cue, candidate);
                self.last_triggered_event = Some(candidate);
                self.total_triggered = self.total_triggered.saturating_add(1);
                return true;
            }
        }
        false
    }

    /// Triggers `cue` with an explicit linear `gain`, caching the winning BL2 event name on first resolution.
    ///
    /// Returns `true` if a voice was queued in [`AudioEngine`].
    pub fn trigger_with_gain(&mut self, cue: PlayAudioCue, gain: f32) -> bool {
        let switches = cue_switches_for_surface(cue, self.footstep_surface);
        if matches!(cue, PlayAudioCue::SanctuaryAmbience | PlayAudioCue::GlacialAmbience) {
            if let Some(&cached) = self.resolved_cues.get(&cue)
                && self
                    .engine
                    .play_looping_event_with_switches(SANCTUARY_AMBIENCE_LOOP_TAG, cached, switches, gain)
            {
                self.ambience_active = true;
                self.last_triggered_event = Some(cached);
                self.total_triggered = self.total_triggered.saturating_add(1);
                return true;
            }
            for &candidate in cue_candidates(cue) {
                if self
                    .engine
                    .play_looping_event_with_switches(SANCTUARY_AMBIENCE_LOOP_TAG, candidate, switches, gain)
                {
                    self.resolved_cues.insert(cue, candidate);
                    self.ambience_active = true;
                    self.last_triggered_event = Some(candidate);
                    self.total_triggered = self.total_triggered.saturating_add(1);
                    return true;
                }
            }
            return false;
        }
        if cue == PlayAudioCue::PhaselockLoop {
            if let Some(&cached) = self.resolved_cues.get(&cue)
                && self
                    .engine
                    .play_looping_event_with_switches(PHASELOCK_LOOP_TAG, cached, switches, gain)
            {
                self.phaselock_loop_active = true;
                self.last_triggered_event = Some(cached);
                self.total_triggered = self.total_triggered.saturating_add(1);
                return true;
            }
            for &candidate in cue_candidates(cue) {
                if self
                    .engine
                    .play_looping_event_with_switches(PHASELOCK_LOOP_TAG, candidate, switches, gain)
                {
                    self.resolved_cues.insert(cue, candidate);
                    self.phaselock_loop_active = true;
                    self.last_triggered_event = Some(candidate);
                    self.total_triggered = self.total_triggered.saturating_add(1);
                    return true;
                }
            }
            return false;
        }

        let bus = cue.audio_bus();
        let priority = cue.voice_priority();
        if self.is_cue_on_cooldown(cue) {
            return false;
        }
        if cue == PlayAudioCue::FfylHeartbeat
            && self.ffyl_heartbeat_prewarm_state() == FfylPrewarmState::InFlight
        {
            let _ = self.poll_async_decodes();
            if self.ffyl_heartbeat_prewarm_state() == FfylPrewarmState::InFlight {
                // Background decode of `Ak_Play_FX_Player_Down_State` (~37.9 s / ~14.5 MiB) is still running:
                // avoid blocking the main thread or queuing a duplicate decode job by falling back to the
                // procedural lub-dub clip until the real Wwise clip lands in `clip_cache`.
                if let Some(synth_clip) =
                    self.get_or_build_synth_fallback(PlayAudioCue::LowHealthHeartbeat)
                    && self
                        .engine
                        .play_pcm_clip_on_bus_with_priority(synth_clip, gain, 0.0, bus, priority)
                {
                    self.arm_cue_cooldown(cue);
                    self.last_triggered_event = Some(PlayAudioCue::LowHealthHeartbeat.label());
                    self.total_triggered = self.total_triggered.saturating_add(1);
                    return true;
                }
                return false;
            }
        }
        if let Some(&cached) = self.resolved_cues.get(&cue)
            && self.engine.play_event_panned_on_bus_with_priority(
                cached, switches, gain, 0.0, bus, priority,
            )
        {
            self.arm_cue_cooldown(cue);
            self.last_triggered_event = Some(cached);
            self.total_triggered = self.total_triggered.saturating_add(1);
            return true;
        }

        for &candidate in cue_candidates(cue) {
            if self.engine.play_event_panned_on_bus_with_priority(
                candidate, switches, gain, 0.0, bus, priority,
            ) {
                self.arm_cue_cooldown(cue);
                self.resolved_cues.insert(cue, candidate);
                self.last_triggered_event = Some(candidate);
                self.total_triggered = self.total_triggered.saturating_add(1);
                return true;
            }
        }
        if self.should_auto_synth_fallback(cue)
            && let Some(synth_clip) = self.get_or_build_synth_fallback(cue)
            && self
                .engine
                .play_pcm_clip_on_bus_with_priority(synth_clip, gain, 0.0, bus, priority)
        {
            self.arm_cue_cooldown(cue);
            self.last_triggered_event = Some(cue.label());
            self.total_triggered = self.total_triggered.saturating_add(1);
            return true;
        }
        false
    }

    /// Triggers a weapon-fire sound tailored to `profile` (`(family, manufacturer, is_etech)`), falling back to
    /// the generic family cue if a synthetic archive only provides fallback events.
    pub fn trigger_weapon_fire(&mut self, profile: WeaponAudioProfile) -> bool {
        let cue = PlayAudioCue::weapon_fire(profile.family);
        let gain = cue_default_gain(cue);
        let primary = weapon_fire_candidates(profile.family, profile.manufacturer, profile.is_etech);
        self.trigger_candidates_with_fallback(primary, cue, gain)
    }

    /// Triggers a weapon-reload sound tailored to `profile` (`(family, manufacturer)`), falling back to
    /// [`PlayAudioCue::WeaponReload`].
    pub fn trigger_weapon_reload(&mut self, profile: WeaponAudioProfile) -> bool {
        let gain = cue_default_gain(PlayAudioCue::WeaponReload);
        let primary = weapon_reload_candidates(profile.family, profile.manufacturer);
        self.trigger_candidates_with_fallback(primary, PlayAudioCue::WeaponReload, gain)
    }

    /// Triggers a specific reload notify stage (`ClipOut` or `ClipIn`) tailored to `profile`, falling back cleanly
    /// to [`Self::trigger_weapon_reload`] / [`PlayAudioCue::WeaponReload`] if the family cue isn't resolved.
    pub fn trigger_weapon_reload_notify(&mut self, profile: WeaponAudioProfile, notify: ReloadNotifyKind) -> bool {
        let gain = cue_default_gain(PlayAudioCue::WeaponReload);
        let primary = match notify {
            ReloadNotifyKind::ClipOut => weapon_reload_clip_out_candidates(profile.family, profile.manufacturer),
            ReloadNotifyKind::ClipIn => weapon_reload_clip_in_candidates(profile.family, profile.manufacturer),
        };
        let switches = cue_switches(PlayAudioCue::WeaponReload);
        for &candidate in primary {
            if self.engine.play_event_with_switches(candidate, switches, gain) {
                self.last_triggered_event = Some(candidate);
                self.total_triggered = self.total_triggered.saturating_add(1);
                return true;
            }
        }
        self.trigger_weapon_reload(profile)
    }

    /// Returns `true` when the open Wwise store resolves both a `Clip_Out` and a `Clip_In` event for `profile`.
    fn has_two_stage_reload_pair(&self, profile: WeaponAudioProfile) -> bool {
        let Some(store) = self.engine.store() else {
            return false;
        };
        let switches = cue_switches(PlayAudioCue::WeaponReload);
        let has_out = store
            .resolve_first_matching_event(
                weapon_reload_clip_out_candidates(profile.family, profile.manufacturer),
                switches,
            )
            .is_some();
        let has_in = store
            .resolve_first_matching_event(
                weapon_reload_clip_in_candidates(profile.family, profile.manufacturer),
                switches,
            )
            .is_some();
        has_out && has_in
    }

    /// Triggers a weapon-equip sound tailored to `family`, falling back to [`PlayAudioCue::WeaponEquip`].
    pub fn trigger_weapon_equip(&mut self, family: WeaponFamily) -> bool {
        let gain = cue_default_gain(PlayAudioCue::WeaponEquip);
        let primary = weapon_equip_candidates(family);
        self.trigger_candidates_with_fallback(primary, PlayAudioCue::WeaponEquip, gain)
    }

    /// Triggers an empty-magazine dry-fire click tailored to `family`, falling back to [`PlayAudioCue::WeaponDryFire`].
    pub fn trigger_weapon_dry_fire(&mut self, family: WeaponFamily) -> bool {
        let gain = cue_default_gain(PlayAudioCue::WeaponDryFire);
        let primary = weapon_dry_fire_candidates(family);
        self.trigger_candidates_with_fallback(primary, PlayAudioCue::WeaponDryFire, gain)
    }

    /// Triggers a per-family/per-manufacturer reload hand-animation phase (`MagOut`, `MagIn`, or `BoltRack`),
    /// falling back cleanly to the corresponding generic [`PlayAudioCue`] variant (`ReloadMagOut`, `ReloadMagIn`,
    /// `ReloadBoltRack`).
    pub fn trigger_weapon_reload_phase(&mut self, profile: WeaponAudioProfile, phase: ReloadPhase) -> bool {
        let fallback = phase.cue();
        let gain = cue_default_gain(fallback);
        let primary = weapon_reload_phase_candidates(profile.family, profile.manufacturer, phase);
        self.trigger_candidates_with_fallback(primary, fallback, gain)
    }

    /// Triggers scope zoom-in (`true`) or scope zoom-out (`false`) audio feedback.
    pub fn trigger_scope_zoom(&mut self, zooming_in: bool) -> bool {
        if zooming_in {
            self.trigger(PlayAudioCue::ScopeZoomIn)
        } else {
            self.trigger(PlayAudioCue::ScopeZoomOut)
        }
    }

    /// Updates the 3D spatial listener pose (`pos`, `forward`, `right` in Unreal Units, `Z`-up) on both this bridge
    /// and its underlying [`AudioEngine`]. Non-finite inputs are ignored safely.
    pub fn set_listener_pose(&mut self, pos: [f32; 3], forward: [f32; 3], right: [f32; 3]) {
        self.engine.set_listener_pose(pos, forward, right);
        self.last_listener = Some(self.engine.listener_pose());
    }

    /// Plays `cue` spatialized at 3D `world_pos` relative to the engine's stored listener pose using equal-power
    /// stereo panning, smooth inverse-quadratic rolloff, [`VoicePriority`], and wall/doorway `occlusion`
    /// (`0.0..=1.0`, **UNVERIFIED**), preserving async decode compatibility and procedural synth fallbacks.
    pub fn play_cue_3d_occluded(
        &mut self,
        cue: PlayAudioCue,
        world_pos: [f32; 3],
        max_dist_uu: f32,
        gain: f32,
        occlusion: f32,
    ) -> bool {
        if !max_dist_uu.is_finite() || max_dist_uu <= 0.0 || !world_pos.iter().all(|c| c.is_finite()) {
            return false;
        }
        if self.is_cue_on_cooldown(cue) {
            return false;
        }
        let listener = self.engine.listener_pose();
        let inner_radius_uu = DEFAULT_SPATIAL_INNER_RADIUS_UU.min(max_dist_uu * 0.25);
        let mix = compute_spatial_3d(
            &listener,
            [f64::from(world_pos[0]), f64::from(world_pos[1]), f64::from(world_pos[2])],
            inner_radius_uu,
            max_dist_uu,
            gain,
        );
        if !mix.is_audible() {
            return false;
        }
        let switches = cue_switches_for_surface(cue, self.footstep_surface);
        let bus = cue.audio_bus();
        let priority = cue.voice_priority();
        if let Some(&cached) = self.resolved_cues.get(&cue)
            && self.engine.play_event_stereo_gains_occluded(
                cached,
                switches,
                mix.left_gain,
                mix.right_gain,
                bus,
                priority,
                occlusion,
            )
        {
            self.arm_cue_cooldown(cue);
            self.last_triggered_event = Some(cached);
            self.total_triggered = self.total_triggered.saturating_add(1);
            return true;
        }
        for &candidate in cue_candidates(cue) {
            if self.engine.play_event_stereo_gains_occluded(
                candidate,
                switches,
                mix.left_gain,
                mix.right_gain,
                bus,
                priority,
                occlusion,
            ) {
                self.arm_cue_cooldown(cue);
                self.resolved_cues.insert(cue, candidate);
                self.last_triggered_event = Some(candidate);
                self.total_triggered = self.total_triggered.saturating_add(1);
                return true;
            }
        }
        if self.should_auto_synth_fallback(cue)
            && let Some(synth_clip) = self.get_or_build_synth_fallback(cue)
            && self.engine.play_pcm_clip_spatial_occluded(
                synth_clip,
                mix.left_gain,
                mix.right_gain,
                bus,
                priority,
                occlusion,
            )
        {
            self.arm_cue_cooldown(cue);
            self.last_triggered_event = Some(cue.label());
            self.total_triggered = self.total_triggered.saturating_add(1);
            return true;
        }
        false
    }

    /// Plays `cue` spatialized at 3D `world_pos` relative to the engine's stored listener pose using equal-power
    /// stereo panning and smooth inverse-quadratic rolloff (**UNVERIFIED**), preserving async decode compatibility.
    pub fn play_cue_3d(
        &mut self,
        cue: PlayAudioCue,
        world_pos: [f32; 3],
        max_dist_uu: f32,
        gain: f32,
    ) -> bool {
        self.play_cue_3d_occluded(cue, world_pos, max_dist_uu, gain, 0.0)
    }

    /// Convenience wrapper for [`Self::play_cue_3d`] using [`cue_default_gain`].
    pub fn trigger_cue_3d(&mut self, cue: PlayAudioCue, world_pos: [f32; 3], max_dist_uu: f32) -> bool {
        self.play_cue_3d(cue, world_pos, max_dist_uu, cue_default_gain(cue))
    }

    /// Plays `cue` spatialized at 3D `world_pos`, automatically computing wall/doorway occlusion from
    /// the bridge's loaded `WwiseSoundVolume` zones (`SoundVolumeManager::compute_emitter_occlusion`).
    pub fn trigger_cue_3d_with_sound_volumes(
        &mut self,
        cue: PlayAudioCue,
        world_pos: [f32; 3],
        max_dist_uu: f32,
    ) -> bool {
        let listener = self.engine.listener_pose();
        let occlusion = self.sound_volumes.compute_emitter_occlusion(
            listener.eye,
            [f64::from(world_pos[0]), f64::from(world_pos[1]), f64::from(world_pos[2])],
        );
        self.play_cue_3d_occluded(cue, world_pos, max_dist_uu, cue_default_gain(cue), occlusion)
    }

    /// Assigns the dual-slot ambient/exploration and combat music tracks on [`AudioEngine`] without restarting
    /// unchanged tracks (**UNVERIFIED** dual-slot equal-power music layer).
    pub fn set_dual_slot_music_tracks(&mut self, ambient: ZoneMusicTrack, combat_cue: PlayAudioCue) {
        if let Some(amb_cue) = ambient.cue() {
            let _ = self.engine.set_ambient_music_cue(amb_cue);
        } else {
            let _ = self.engine.stop_ambient_music();
        }
        let _ = self.engine.set_combat_music_cue(combat_cue);
    }

    /// Sets the dual-slot combat music crossfade target (`true` -> `1.0` combat, `false` -> `0.0` ambient; **UNVERIFIED**).
    pub fn set_combat_music_active(&mut self, active: bool) {
        self.engine.set_combat_music_active(active);
    }

    /// Sets an explicit dual-slot combat music blend target in `[0.0, 1.0]` (**UNVERIFIED**).
    pub fn set_combat_music_target(&mut self, target_0_to_1: f32) {
        self.engine.set_combat_music_target(target_0_to_1);
    }

    /// Sets the user music volume multiplier (`0.0..=1.0`) for both dual-slot music layers and [`ZoneMusicController`].
    pub fn set_music_volume(&mut self, volume: f32) {
        self.engine.set_music_volume(volume);
        self.sync_zone_music_mixer();
    }

    /// Sets the normalized Master volume (`0.0..=1.0`, matching `HostUserOptions::master_volume`; **UNVERIFIED**).
    pub fn set_master_volume(&mut self, volume: f32) {
        self.engine.set_master_volume(volume);
    }

    /// Sets the independent SFX bus volume (`0.0..=1.0`, matching `HostUserOptions::sfx_volume`; **UNVERIFIED**).
    pub fn set_sfx_volume(&mut self, volume: f32) {
        self.engine.set_sfx_volume(volume);
    }

    /// Sets the independent Dialogue / Voice bus volume (`0.0..=1.0`, matching `HostUserOptions::voice_volume`;
    /// **UNVERIFIED**).
    pub fn set_dialogue_volume(&mut self, volume: f32) {
        self.engine.set_dialogue_volume(volume);
    }

    /// Returns the 4 independent bus volumes (`Master`, `SFX`, `Music`, `Dialogue`).
    pub fn bus_volumes(&self) -> AudioBusVolumes {
        self.engine.bus_volumes()
    }

    /// Atomically applies all 4 independent bus volumes (`Master`, `SFX`, `Music`, `Dialogue`; **UNVERIFIED**).
    pub fn set_bus_volumes(&mut self, volumes: AudioBusVolumes) {
        self.engine.set_bus_volumes(volumes);
        self.sync_zone_music_mixer();
    }

    /// Applies [`crate::pause_movie::HostUserOptions`] (`master_volume`, `sfx_volume`, `music_volume`,
    /// `voice_volume`, `0..=100%`) directly to all 4 independent volume buses (**UNVERIFIED**).
    pub fn apply_user_options(&mut self, options: &crate::pause_movie::HostUserOptions) {
        self.engine.apply_user_options(options);
        self.sync_zone_music_mixer();
    }

    /// Advances the dual-slot ambient <-> combat equal-power crossfade by `dt_sec`, returning `(ambient_gain, combat_gain)`.
    pub fn tick_music_crossfade(&mut self, dt_sec: f32) -> (f32, f32) {
        self.engine.tick_music_crossfade(dt_sec)
    }

    fn trigger_candidates_with_fallback(
        &mut self,
        candidates: &'static [&'static str],
        fallback_cue: PlayAudioCue,
        gain: f32,
    ) -> bool {
        let switches = cue_switches(fallback_cue);
        for &candidate in candidates {
            if self.engine.play_event_with_switches(candidate, switches, gain) {
                self.last_triggered_event = Some(candidate);
                self.total_triggered = self.total_triggered.saturating_add(1);
                return true;
            }
        }
        self.trigger_with_gain(fallback_cue, gain)
    }

    /// Inspects `snap` and frame delta `dt` (seconds), triggering audio cues for shots, edge-detected arms actions,
    /// door cues, world interaction cues (chests, pickups, vendors), Phaselock collapse, and synthesized grounded
    /// footstep/jump/land movement.
    ///
    /// Returns the number of gameplay cues dispatched this frame (also available via [`Self::last_frame_cues`]).
    /// When running without Wwise archives (`cooked_dir == None`), cues are still detected and counted while
    /// playback degrades silently.
    pub fn sync_snapshot(&mut self, snap: &Snapshot, dt: f32) -> usize {
        self.sync_snapshot_with_options(snap, dt, false)
    }

    /// Variant of [`Self::sync_snapshot`] that can suppress generic `WorldAudioCue::ChestOpen`
    /// playback when a per-archetype 3D spatial container open event already played on this frame.
    pub fn sync_snapshot_with_options(
        &mut self,
        snap: &Snapshot,
        dt: f32,
        suppress_generic_chest_open: bool,
    ) -> usize {
        let default_surface = snap.footstep_surface;
        self.sync_snapshot_with_options_and_surfaces(
            snap,
            dt,
            suppress_generic_chest_open,
            |_| default_surface,
        )
    }

    /// Variant of [`Self::sync_snapshot_with_options`] that resolves each moving NPC / enemy /
    /// Claptrap actor's floor surface via `resolve_actor_surface` (single-stepped once per frame;
    /// **UNVERIFIED** host stride/distance/voice-cap tunings).
    pub fn sync_snapshot_with_options_and_surfaces<F>(
        &mut self,
        snap: &Snapshot,
        dt: f32,
        suppress_generic_chest_open: bool,
        resolve_actor_surface: F,
    ) -> usize
    where
        F: FnMut(&StoryActorDrawInstance) -> FootstepSurface,
    {
        let _ = self.poll_async_decodes();
        self.tick_cue_cooldowns(dt);
        self.last_frame_cues.clear();
        self.last_reload_notifies.clear();

        let weapon_profile = WeaponAudioProfile::from_loadout_hud(snap.loadout_hud.as_ref());

        // 1. Weapon fire (per-frame pulse on `snap.shot.this_frame`), routed by (family, manufacturer, is_etech).
        if snap.shot.as_ref().is_some_and(|s| s.this_frame) {
            self.last_frame_cues.push(PlayAudioCue::weapon_fire(weapon_profile.family));
            let _ = self.trigger_weapon_fire(weapon_profile);
        }

        // 2. Edge-detected arms actions (Reload / Equip / PhaselockCast; never machine-guns on held states).
        let current_action = match snap.arms_action {
            Some(ArmsAction::Idle) | None => None,
            other => other,
        };
        let slot_changed = snap.active_weapon_slot != self.last_weapon_slot
            && snap.active_weapon_slot.is_some();
        self.last_weapon_slot = snap.active_weapon_slot;
        let cur_down_phase = if snap.down_phase != DownPhase::Alive {
            snap.down_phase
        } else {
            snap.hud.as_ref().map_or(DownPhase::Alive, |h| h.down_phase)
        };
        let mut started_reload_this_frame = false;

        if let Some(action) = current_action {
            let is_new_edge = Some(action) != self.last_arms_action
                || (action == ArmsAction::Equip && slot_changed);
            if is_new_edge {
                match action {
                    ArmsAction::Reload => {
                        started_reload_this_frame = true;
                        self.last_frame_cues.push(PlayAudioCue::WeaponReload);
                        if self.engine.store().is_none() || self.has_two_stage_reload_pair(weapon_profile) {
                            self.reload_scheduler.start(weapon_profile, RELOAD_NOTIFY_BASE_DURATION_SEC);
                        } else {
                            self.reload_scheduler.cancel();
                            let _ = self.trigger_weapon_reload(weapon_profile);
                        }
                    }
                    ArmsAction::Equip => {
                        self.reload_scheduler.cancel();
                        self.last_frame_cues.push(PlayAudioCue::WeaponEquip);
                        let _ = self.trigger_weapon_equip(weapon_profile.family);
                    }
                    ArmsAction::PhaselockCast => self.dispatch_frame_cue(PlayAudioCue::PhaselockCast),
                    ArmsAction::PhaselockMiss => {
                        if !snap.world_audio_cues.contains(&WorldAudioCue::PhaselockMiss) {
                            self.dispatch_frame_cue(PlayAudioCue::PhaselockMiss);
                        }
                    }
                    ArmsAction::Idle | ArmsAction::Fire | ArmsAction::Melee => {}
                }
            }
        }
        self.last_arms_action = current_action;

        // 2b. Advance scheduled reload `Clip_Out`/`Clip_In` notifies while reloading; cancel immediately on abort.
        if current_action != Some(ArmsAction::Reload) || slot_changed || cur_down_phase != DownPhase::Alive {
            self.reload_scheduler.cancel();
        } else if !started_reload_this_frame && self.reload_scheduler.is_active() {
            let notify_profile = self.reload_scheduler.profile();
            for notify in self.reload_scheduler.advance(dt) {
                self.last_reload_notifies.push(notify);
                let _ = self.trigger_weapon_reload_notify(notify_profile, notify);
            }
        }

        // 3. Door open / close cues emitted by DoorsState.
        for &door_cue in &snap.door_audio_cues {
            match door_cue {
                DoorAudioCue::Open => self.dispatch_frame_cue(PlayAudioCue::DoorOpen),
                DoorAudioCue::Close => self.dispatch_frame_cue(PlayAudioCue::DoorClose),
            }
        }

        // 4. World interaction cues (loot chests, pickups, and vending machines).
        for &world_cue in &snap.world_audio_cues {
            if suppress_generic_chest_open && world_cue == WorldAudioCue::ChestOpen {
                continue;
            }
            let cue = match world_cue {
                WorldAudioCue::ChestOpen => PlayAudioCue::ChestOpen,
                WorldAudioCue::PickupCash => PlayAudioCue::PickupCash,
                WorldAudioCue::PickupAmmo => PlayAudioCue::PickupAmmo,
                WorldAudioCue::PickupHealth => PlayAudioCue::PickupHealth,
                WorldAudioCue::PickupWeapon => PlayAudioCue::PickupWeapon,
                WorldAudioCue::VendorOpen => PlayAudioCue::VendorOpen,
                WorldAudioCue::VendorBuy => PlayAudioCue::VendorBuy,
                WorldAudioCue::VendorSell => PlayAudioCue::VendorSell,
                WorldAudioCue::VendorDenied => PlayAudioCue::VendorDenied,
                WorldAudioCue::VendorClose => PlayAudioCue::VendorClose,
                WorldAudioCue::PhaselockMiss => PlayAudioCue::PhaselockMiss,
                WorldAudioCue::InventoryOpen => PlayAudioCue::InventoryOpen,
                WorldAudioCue::InventoryClose => PlayAudioCue::InventoryClose,
                WorldAudioCue::InventoryEquip => PlayAudioCue::InventoryEquip,
                WorldAudioCue::InventoryDrop => PlayAudioCue::InventoryDrop,
            };
            self.dispatch_frame_cue(cue);
        }

        // 5. Phaselock sustained loop on lock-on (`Ak_Play_FX_Player_Phaselock_Loop`) and collapse on release.
        let phaselock_active = snap.phaselock_orb.is_some();
        if !self.phaselock_was_active && phaselock_active {
            let _ = self.trigger(PlayAudioCue::PhaselockLoop);
        } else if self.phaselock_was_active && !phaselock_active {
            let _ = self.stop_phaselock_loop();
            self.dispatch_frame_cue(PlayAudioCue::PhaselockEnd);
        }
        self.phaselock_was_active = phaselock_active;

        // 6. Grounded footstep cadence + jump / landing detection (UNVERIFIED host stand-in).
        self.update_movement_audio(snap, dt);

        // 7. Shield depletion / recharge start / full chime edge detection (UNVERIFIED host stand-in).
        self.update_shield_audio(snap);

        // 8. FFYL enter, Second Wind revive, and New-U respawn warp edge detection (UNVERIFIED host stand-in).
        self.update_down_respawn_audio(snap);

        // 8b. Live FFYL accelerating heartbeat + critical low-health warning/heartbeat (UNVERIFIED host stand-in).
        self.update_low_health_and_heartbeat_audio(snap, dt);

        // 9. Pause menu open / close edge detection (UNVERIFIED host stand-in).
        let pause_open = snap.pause_menu.is_some();
        if !self.last_pause_open && pause_open {
            self.dispatch_frame_cue(PlayAudioCue::PauseOpen);
        } else if self.last_pause_open && !pause_open {
            self.dispatch_frame_cue(PlayAudioCue::PauseClose);
        }
        self.last_pause_open = pause_open;

        // 10. Player experience level-up fanfare edge detection (UNVERIFIED host stand-in).
        if let Some(cur_level) = snap.hud.as_ref().and_then(|h| h.exp_level)
            && cur_level > 0
        {
            if let Some(prev_level) = self.last_exp_level
                && cur_level > prev_level
            {
                self.dispatch_frame_cue(PlayAudioCue::LevelUp);
            }
            self.last_exp_level = Some(cur_level);
        }

        // 11. Cache listener pose from snapshot view, drive dynamic boss/combat music transitions,
        //     and advance smooth music crossfades (UNVERIFIED).
        if let Some(view) = snap.view
            && view.eye.iter().all(|c| c.is_finite())
        {
            let yaw_rad = f64::from(view.rotation.yaw) * (std::f64::consts::TAU / 65_536.0);
            let pitch_rad = f64::from(view.rotation.pitch) * (std::f64::consts::TAU / 65_536.0);
            let cos_p = cos_f64(pitch_rad);
            let sin_p = sin_f64(pitch_rad);
            let cos_y = cos_f64(yaw_rad);
            let sin_y = sin_f64(yaw_rad);
            let listener = SpatialAudioListener {
                eye: [f64::from(view.eye[0]), f64::from(view.eye[1]), f64::from(view.eye[2])],
                forward: [cos_y * cos_p, sin_y * cos_p, sin_p],
                right: [-sin_y, cos_y, 0.0],
            };
            self.last_listener = Some(listener);
            self.engine.set_listener(listener);
        }
        self.update_combat_music_audio(snap, dt);
        self.update_zone_music(dt);
        let _ = self.engine.tick_music_crossfade(dt);

        // 12. Spatialized surface-matched footsteps for moving story NPCs, Claptrap, and enemies
        //     (distance-culled, voice-capped, teleport-guarded; UNVERIFIED).
        if let Some(listener) = self.last_listener {
            let _ = self.update_npc_footsteps_with_surface(
                &snap.story_actors,
                &listener,
                dt,
                resolve_actor_surface,
            );
        } else {
            self.npc_footsteps.clear();
            self.last_npc_footsteps.clear();
        }

        self.last_frame_cues.len()
    }

    fn update_shield_audio(&mut self, snap: &Snapshot) {
        const SHIELD_EPS: f32 = 1e-3;
        let Some(hud) = snap.hud.as_ref() else {
            return;
        };
        let (Some(cur_shield), Some(max_shield)) = (hud.shield, hud.max_shield) else {
            self.last_shield = None;
            self.shield_was_recharging = false;
            return;
        };
        if !cur_shield.is_finite() || !max_shield.is_finite() || max_shield <= SHIELD_EPS {
            self.last_shield = None;
            self.shield_was_recharging = false;
            return;
        }
        let clamped_shield = cur_shield.clamp(0.0, max_shield);
        let Some(prev_shield) = self.last_shield else {
            self.last_shield = Some(clamped_shield);
            self.shield_was_recharging = false;
            return;
        };
        self.last_shield = Some(clamped_shield);

        if prev_shield > SHIELD_EPS && clamped_shield <= SHIELD_EPS {
            self.shield_was_recharging = false;
            self.dispatch_frame_cue(PlayAudioCue::ShieldDepleted);
        } else if clamped_shield < prev_shield - SHIELD_EPS {
            // Took damage while not fully depleted; re-arm recharge start for after the next recharge delay.
            self.shield_was_recharging = false;
        } else if prev_shield < max_shield - SHIELD_EPS && clamped_shield >= max_shield - SHIELD_EPS {
            self.shield_was_recharging = false;
            self.dispatch_frame_cue(PlayAudioCue::ShieldFull);
        } else if clamped_shield > prev_shield + SHIELD_EPS && prev_shield < max_shield - SHIELD_EPS {
            if !self.shield_was_recharging {
                self.shield_was_recharging = true;
                self.dispatch_frame_cue(PlayAudioCue::ShieldRechargeStart);
            }
        }
    }

    fn update_down_respawn_audio(&mut self, snap: &Snapshot) {
        let cur_phase = if snap.down_phase != DownPhase::Alive {
            snap.down_phase
        } else {
            snap.hud.as_ref().map_or(DownPhase::Alive, |h| h.down_phase)
        };
        if self.last_down_phase == DownPhase::Alive && cur_phase == DownPhase::Downed {
            self.dispatch_frame_cue(PlayAudioCue::FfylEnter);
        } else if self.last_down_phase != DownPhase::Respawning && cur_phase == DownPhase::Respawning {
            self.dispatch_frame_cue(PlayAudioCue::RespawnWarp);
        }
        self.last_down_phase = cur_phase;

        if !self.last_second_wind_active && snap.second_wind_active {
            self.low_health_heartbeat_active = false;
            self.heartbeat_elapsed_sec = 0.0;
            self.last_heartbeat_gain = 0.0;
            self.cue_cooldowns.remove(&PlayAudioCue::FfylHeartbeat);
            self.dispatch_frame_cue(PlayAudioCue::SecondWind);
        } else if self.last_down_phase == DownPhase::Downed && cur_phase == DownPhase::Alive {
            // Cancel any pending FFYL heartbeat accumulator immediately on revive, even if HUD
            // health is omitted or sits inside the 25..30% hysteresis band.
            self.low_health_heartbeat_active = false;
            self.heartbeat_elapsed_sec = 0.0;
            self.last_heartbeat_gain = 0.0;
            self.cue_cooldowns.remove(&PlayAudioCue::FfylHeartbeat);
        }
        self.last_second_wind_active = snap.second_wind_active;
    }

    /// Returns `true` while dynamic boss/combat music is currently engaged or holding its
    /// post-combat cooldown (**UNVERIFIED** host state).
    pub fn is_combat_music_engaged(&self) -> bool {
        self.combat_music_engaged
    }

    /// Current dynamic music intensity state (`Explore`, `AmbientTension`, `Combat`, `BossFight`,
    /// `VictoryStinger`; **UNVERIFIED** host state).
    pub fn music_intensity_state(&self) -> MusicIntensityState {
        self.music_intensity.state()
    }

    /// Shared access to the underlying [`DynamicMusicStateMachine`].
    pub fn music_intensity_machine(&self) -> &DynamicMusicStateMachine {
        &self.music_intensity
    }

    /// Mutable access to the underlying [`DynamicMusicStateMachine`].
    pub fn music_intensity_machine_mut(&mut self) -> &mut DynamicMusicStateMachine {
        &mut self.music_intensity
    }

    /// Remaining post-combat cooldown hold (seconds) before [`PlayAudioCue::CombatMusic`] fades
    /// back to exploration ambience (`0.0` when idle; **UNVERIFIED** host state).
    pub fn combat_music_cooldown_remaining_sec(&self) -> f32 {
        self.combat_music_cooldown_remaining_sec
    }

    /// Immediately clears dynamic boss/combat music engagement and stops any active `Combat` music
    /// loop (used on map reset, front-end return, or player respawn; **UNVERIFIED** host state).
    pub fn reset_combat_music_state(&mut self) {
        self.stop_combat_music_immediately(None);
    }

    fn stop_combat_music_immediately(&mut self, fallback_track: Option<ZoneMusicTrack>) {
        let was_combat_zone = self.zone_music.active_track() == ZoneMusicTrack::Combat
            || self.zone_music.desired_track() == ZoneMusicTrack::Combat
            || self.zone_music_loop_track == ZoneMusicTrack::Combat;
        self.combat_music_engaged = false;
        self.combat_music_cooldown_remaining_sec = 0.0;
        self.music_intensity.reset();
        self.last_boss_active = false;
        let saved_pre = self.pre_combat_zone_music.take();
        self.set_combat_music_active(false);
        if was_combat_zone {
            let fade_sec = self.zone_music.crossfade_seconds();
            self.zone_music = ZoneMusicController::with_crossfade_seconds(fade_sec);
            self.sync_zone_music_mixer();
            let restore = fallback_track
                .or(saved_pre)
                .filter(|&t| t != ZoneMusicTrack::Combat && t != ZoneMusicTrack::None);
            if let Some(track) = restore {
                self.set_zone_music(track);
            }
        }
    }

    fn update_combat_music_audio(&mut self, snap: &Snapshot, dt: f32) {
        let cur_phase = if snap.down_phase != DownPhase::Alive {
            snap.down_phase
        } else {
            snap.hud.as_ref().map_or(DownPhase::Alive, |h| h.down_phase)
        };

        // Immediately stop/duck combat music when entering front-end menus or respawning.
        if snap.front_end_menu.is_some() {
            let menu_track = (snap.zone_music_track == ZoneMusicTrack::Menumap)
                .then_some(ZoneMusicTrack::Menumap);
            self.stop_combat_music_immediately(menu_track);
            return;
        }
        if cur_phase == DownPhase::Respawning {
            let explore = self
                .pre_combat_zone_music
                .or(Some(self.map_exploration_music))
                .filter(|&t| t != ZoneMusicTrack::Combat && t != ZoneMusicTrack::None);
            self.stop_combat_music_immediately(explore);
            return;
        }

        // While paused, freeze combat-music transitions and cooldown without retriggering.
        if snap.pause_menu.is_some() || snap.pause_options_open {
            return;
        }

        let boss_active = snap
            .hud
            .as_ref()
            .and_then(|h| h.boss_enemy_hud.as_ref())
            .is_some_and(|b| b.health_frac.is_finite() && b.health_frac > 0.0)
            || snap.boss_intro_card.is_some();

        let enemy_bar_engaged = snap.enemy_health_bars.iter().any(|e| {
            e.health_frac.is_finite()
                && e.health_frac > 0.0
                && (e.health_frac < 0.999
                    || e.phaselocked
                    || e.slagged
                    || e.burning
                    || e.electrocuted
                    || e.corroding)
        });
        let target_engaged = snap
            .hud
            .as_ref()
            .and_then(|h| h.target_enemy_hud.as_ref())
            .is_some_and(|t| t.health_frac.is_finite() && t.health_frac > 0.0 && t.health_frac < 0.999);
        let damage_dealt = !snap.floating_damage.is_empty();
        let damage_taken = snap
            .directional_damage
            .iter()
            .any(|d| d.alpha.is_finite() && d.alpha > 0.0);
        let sim_combat_track = snap.zone_music_track == ZoneMusicTrack::Combat;

        let tension_active = cur_phase == DownPhase::Alive
            && !snap.enemy_health_bars.is_empty()
            && !boss_active;

        let combat_active_now = cur_phase == DownPhase::Alive
            && (boss_active
                || enemy_bar_engaged
                || target_engaged
                || damage_dealt
                || damage_taken
                || sim_combat_track);

        let boss_defeated =
            cur_phase == DownPhase::Alive && self.last_boss_active && !boss_active;
        self.last_boss_active = cur_phase == DownPhase::Alive && boss_active;
        let _ = self.music_intensity.update(
            MusicIntensitySignals {
                tension_active,
                combat_active: combat_active_now && !boss_active,
                boss_active: cur_phase == DownPhase::Alive && boss_active,
                boss_defeated,
            },
            dt,
        );

        if combat_active_now {
            self.combat_music_cooldown_remaining_sec = COMBAT_MUSIC_COOLDOWN_SEC;
            if !self.combat_music_engaged {
                self.combat_music_engaged = true;
                let current_desired = self.zone_music.desired_track();
                let pre_track = if current_desired != ZoneMusicTrack::Combat
                    && current_desired != ZoneMusicTrack::None
                {
                    current_desired
                } else {
                    self.map_exploration_music
                };
                self.pre_combat_zone_music = Some(pre_track);
                self.set_zone_music(ZoneMusicTrack::Combat);
                self.set_combat_music_active(true);
                self.last_frame_cues.push(PlayAudioCue::CombatMusic);
            }
            return;
        }

        if !self.combat_music_engaged {
            return;
        }

        let safe_dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
        self.combat_music_cooldown_remaining_sec =
            (self.combat_music_cooldown_remaining_sec - safe_dt).max(0.0);
        if self.combat_music_cooldown_remaining_sec <= 0.0 {
            self.combat_music_engaged = false;
            self.combat_music_cooldown_remaining_sec = 0.0;
            self.set_combat_music_active(false);
            let restore = self
                .pre_combat_zone_music
                .take()
                .unwrap_or(self.map_exploration_music);
            if self.zone_music.desired_track() == ZoneMusicTrack::Combat {
                self.set_zone_music(restore);
            }
        }
    }

    /// Resets low-health warning hysteresis and FFYL / critical-health heartbeat timers (e.g. on map reset).
    pub fn reset_health_audio_state(&mut self) {
        self.last_health_ratio = None;
        self.low_health_warning_armed = true;
        self.low_health_heartbeat_active = false;
        self.heartbeat_elapsed_sec = 0.0;
        self.last_heartbeat_gain = 0.0;
    }

    /// Shared access to the ECHO `StatusMenu` open/close audio edge tracker
    /// (**UNVERIFIED** host UI transition cadence).
    pub fn echo_menu_edge_tracker(&self) -> &EchoMenuAudioEdgeTracker {
        &self.echo_menu_edge
    }

    /// Updates the deduped ECHO `StatusMenu` open/close edge tracker and returns the transition cue
    /// without triggering playback (**UNVERIFIED** host UI transition cadence).
    ///
    /// Fires `Some(PlayAudioCue::EchoOpen)` only on `false -> true`,
    /// `Some(PlayAudioCue::EchoClose)` only on `true -> false`, and `None` when remaining open
    /// (e.g. cycling `Tab` / `I` / `K` / `M` / `L` / `B` tabs inside ECHO) or remaining closed.
    pub fn sync_echo_status_menu_open(&mut self, is_open: bool) -> Option<PlayAudioCue> {
        self.echo_menu_edge.update(is_open)
    }

    /// Edge-triggers and plays [`PlayAudioCue::EchoOpen`] or [`PlayAudioCue::EchoClose`] when the
    /// ECHO `StatusMenu` transitions between closed and open (**UNVERIFIED** host UI transition cadence).
    ///
    /// Returns `Some(cue)` when a transition edge occurred, or `None` when unchanged.
    pub fn play_echo_status_menu_transition(&mut self, is_open: bool) -> Option<PlayAudioCue> {
        let cue = self.sync_echo_status_menu_open(is_open)?;
        let _ = self.trigger(cue);
        Some(cue)
    }

    /// Resets the ECHO `StatusMenu` open/close edge tracker to closed (e.g. on map travel or reload)
    /// without emitting a spurious [`PlayAudioCue::EchoClose`] cue.
    pub fn reset_echo_status_menu_audio_state(&mut self) {
        self.echo_menu_edge.reset();
    }

    /// Returns the linear gain used for the most recently emitted [`PlayAudioCue::FfylHeartbeat`] pulse
    /// (`0.0` if none has been emitted since creation or reset).
    pub fn last_heartbeat_gain(&self) -> f32 {
        self.last_heartbeat_gain
    }

    fn update_low_health_and_heartbeat_audio(&mut self, snap: &Snapshot, dt: f32) {
        let cur_phase = if snap.down_phase != DownPhase::Alive {
            snap.down_phase
        } else {
            snap.hud.as_ref().map_or(DownPhase::Alive, |h| h.down_phase)
        };
        let in_menu = snap.pause_menu.is_some()
            || snap.front_end_menu.is_some()
            || snap.pause_options_open;

        if in_menu {
            self.low_health_heartbeat_active = false;
            self.heartbeat_elapsed_sec = 0.0;
            return;
        }

        if matches!(cur_phase, DownPhase::BleedingOut | DownPhase::Respawning) {
            self.reset_health_audio_state();
            return;
        }

        let safe_dt = if dt.is_finite() && dt > 0.0 {
            dt.min(0.5)
        } else {
            0.0
        };
        if !self.heartbeat_elapsed_sec.is_finite() || self.heartbeat_elapsed_sec < 0.0 {
            self.heartbeat_elapsed_sec = 0.0;
        }

        if cur_phase == DownPhase::Downed {
            self.low_health_heartbeat_active = false;
            let bleed_ratio = snap
                .ffyl_remaining_ratio
                .filter(|r| r.is_finite())
                .unwrap_or(1.0)
                .clamp(0.0, 1.0);
            let interval = ffyl_heartbeat_interval_sec(bleed_ratio);
            self.heartbeat_elapsed_sec += safe_dt;
            if self.heartbeat_elapsed_sec >= interval {
                self.heartbeat_elapsed_sec =
                    (self.heartbeat_elapsed_sec - interval).min(interval * 0.5);
                let gain = cue_default_gain(PlayAudioCue::FfylHeartbeat);
                self.last_heartbeat_gain = gain;
                self.dispatch_frame_cue_with_gain(PlayAudioCue::FfylHeartbeat, gain);
            }
            return;
        }

        // Alive outside FFYL: evaluate health ratio for LowHealthWarning (25%/35% hysteresis)
        // and softer critical low-health heartbeat (< 25% enter, >= 30% immediate stop).
        let hp_ratio = snap.hud.as_ref().and_then(|h| {
            let (cur, max) = (h.health?, h.max_health?);
            if cur.is_finite() && max.is_finite() && max > 1e-3 {
                Some((cur / max).clamp(0.0, 1.0))
            } else {
                None
            }
        });
        let Some(hp_ratio) = hp_ratio else {
            self.low_health_heartbeat_active = false;
            self.heartbeat_elapsed_sec = 0.0;
            return;
        };
        if hp_ratio <= 0.0 {
            self.low_health_heartbeat_active = false;
            self.heartbeat_elapsed_sec = 0.0;
            self.last_health_ratio = Some(0.0);
            return;
        }

        let prev_ratio = self.last_health_ratio;
        self.last_health_ratio = Some(hp_ratio);

        if hp_ratio >= LOW_HEALTH_WARNING_RESET_RATIO {
            self.low_health_warning_armed = true;
        } else if hp_ratio < LOW_HEALTH_WARNING_ENTER_RATIO
            && self.low_health_warning_armed
            && prev_ratio.is_some_and(|prev| prev >= LOW_HEALTH_WARNING_ENTER_RATIO)
        {
            self.low_health_warning_armed = false;
            self.dispatch_frame_cue(PlayAudioCue::LowHealthWarning);
        }

        if hp_ratio < LOW_HEALTH_WARNING_ENTER_RATIO {
            if !self.low_health_heartbeat_active {
                self.low_health_heartbeat_active = true;
                self.heartbeat_elapsed_sec = 0.0;
            }
        } else if hp_ratio >= LOW_HEALTH_HEARTBEAT_STOP_RATIO {
            self.low_health_heartbeat_active = false;
            self.heartbeat_elapsed_sec = 0.0;
        }

        if self.low_health_heartbeat_active {
            self.heartbeat_elapsed_sec += safe_dt;
            if self.heartbeat_elapsed_sec >= LOW_HEALTH_HEARTBEAT_CADENCE_SEC {
                self.heartbeat_elapsed_sec = (self.heartbeat_elapsed_sec
                    - LOW_HEALTH_HEARTBEAT_CADENCE_SEC)
                    .min(LOW_HEALTH_HEARTBEAT_CADENCE_SEC * 0.5);
                let gain = cue_default_gain(PlayAudioCue::FfylHeartbeat)
                    * LOW_HEALTH_HEARTBEAT_GAIN_SCALE;
                self.last_heartbeat_gain = gain;
                self.dispatch_frame_cue_with_gain(PlayAudioCue::FfylHeartbeat, gain);
            }
        }
    }

    fn update_movement_audio(&mut self, snap: &Snapshot, dt: f32) {
        let Some(view) = snap.view else {
            self.reset_movement_state();
            return;
        };
        if !view.eye.iter().all(|c| c.is_finite()) || view.fly {
            self.reset_movement_state();
            return;
        }
        let Some(prev) = self.last_eye else {
            self.last_eye = Some(view.eye);
            self.bob_time = 0.0;
            self.last_bob_step = INITIAL_BOB_STEP;
            self.was_rising = false;
            self.was_falling = false;
            return;
        };
        self.last_eye = Some(view.eye);

        if !dt.is_finite() || dt <= 1e-5 || dt >= 1.0 {
            self.bob_time = 0.0;
            self.last_bob_step = INITIAL_BOB_STEP;
            self.was_rising = false;
            self.was_falling = false;
            return;
        }

        let dt_f64 = f64::from(dt);
        let dx = f64::from(view.eye[0]) - f64::from(prev[0]);
        let dy = f64::from(view.eye[1]) - f64::from(prev[1]);
        let dz = f64::from(view.eye[2]) - f64::from(prev[2]);
        let horiz_speed = sqrt_f64(dx * dx + dy * dy) / dt_f64;
        let vz = dz / dt_f64;

        if !horiz_speed.is_finite()
            || !vz.is_finite()
            || horiz_speed > TELEPORT_SPEED_GUARD_UU
            || vz.abs() > TELEPORT_SPEED_GUARD_UU
        {
            self.bob_time = 0.0;
            self.last_bob_step = INITIAL_BOB_STEP;
            self.was_rising = false;
            self.was_falling = false;
            return;
        }

        let grounded = vz.abs() < GROUNDED_MAX_VZ_UU;
        if vz > JUMP_MIN_VZ_UU {
            if !self.was_rising && !self.was_falling {
                self.dispatch_frame_cue(PlayAudioCue::Jump);
            }
            self.was_rising = true;
            self.was_falling = false;
            self.bob_time = 0.0;
            self.last_bob_step = INITIAL_BOB_STEP;
        } else if vz < -FALL_MIN_SPEED_UU || (self.was_rising && vz < -GROUNDED_MAX_VZ_UU) {
            self.was_falling = true;
            self.was_rising = false;
            self.bob_time = 0.0;
            self.last_bob_step = INITIAL_BOB_STEP;
        } else if grounded {
            if self.was_falling {
                self.dispatch_frame_cue(PlayAudioCue::Land);
                self.was_falling = false;
                self.was_rising = false;
                self.bob_time = 0.0;
                self.last_bob_step = INITIAL_BOB_STEP;
            } else {
                self.was_rising = false;
                if horiz_speed >= FOOTSTEP_MIN_HORIZ_SPEED_UU {
                    let bob_speed = if snap.player_sprinting {
                        horiz_speed.max(FOOTSTEP_SPRINT_SPEED_UU)
                    } else {
                        horiz_speed
                    };
                    let bob_rate = ((bob_speed * 0.7) / FOOTSTEP_GROUND_SPEED_UU + 0.3).clamp(0.2, 3.0);
                    self.bob_time += dt_f64 * bob_rate;
                    let step_idx = bob_step_index(self.bob_time);
                    if step_idx != self.last_bob_step {
                        self.last_bob_step = step_idx;
                        self.dispatch_footstep(snap.player_sprinting);
                    }
                } else {
                    self.bob_time = 0.0;
                    self.last_bob_step = INITIAL_BOB_STEP;
                }
            }
        }
    }

    fn dispatch_footstep(&mut self, sprinting: bool) {
        let surface_cue = footstep_cue_for_surface(self.footstep_surface);
        if sprinting {
            self.last_frame_cues.push(surface_cue);
            let switches = surface_movement_switches(self.footstep_surface);
            let gain = cue_default_gain(surface_cue);
            if self
                .engine
                .play_event_with_switches(SPRINT_FOOTSTEP_EVENT, switches, gain)
            {
                self.last_triggered_event = Some(SPRINT_FOOTSTEP_EVENT);
                self.total_triggered = self.total_triggered.saturating_add(1);
            } else {
                let _ = self.trigger(surface_cue);
            }
        } else {
            self.dispatch_frame_cue(surface_cue);
        }
    }

    fn reset_movement_state(&mut self) {
        self.last_eye = None;
        self.bob_time = 0.0;
        self.last_bob_step = INITIAL_BOB_STEP;
        self.was_rising = false;
        self.was_falling = false;
    }

    fn dispatch_frame_cue(&mut self, cue: PlayAudioCue) {
        self.last_frame_cues.push(cue);
        let _ = self.trigger(cue);
    }

    fn dispatch_frame_cue_with_gain(&mut self, cue: PlayAudioCue, gain: f32) {
        self.last_frame_cues.push(cue);
        let _ = self.trigger_with_gain(cue, gain);
    }

    /// Returns diagnostic statistics for this audio bridge.
    pub fn stats(&self) -> AudioBridgeStats {
        AudioBridgeStats {
            has_output_device: self.engine.has_output_device(),
            resolved_cues: self.resolved_cues.len(),
            prewarmed_clips: self
                .prewarmed_clips
                .saturating_add(self.engine.async_prewarmed_clip_count()),
            ambience_active: self.ambience_active,
            total_triggered: self.total_triggered,
        }
    }

    /// Returns the cached winning BL2 Wwise event name for `cue`, if already resolved.
    pub fn resolved_event_name(&self, cue: PlayAudioCue) -> Option<&'static str> {
        self.resolved_cues.get(&cue).copied()
    }

    /// Returns the most recently triggered BL2 Wwise event name (including per-weapon overrides).
    pub fn last_triggered_event(&self) -> Option<&'static str> {
        self.last_triggered_event
    }

    /// Cues dispatched during the most recent [`Self::sync_snapshot`] call.
    pub fn last_frame_cues(&self) -> &[PlayAudioCue] {
        &self.last_frame_cues
    }

    /// Shared access to the underlying [`AudioEngine`] (for diagnostics and headless PCM inspection).
    pub fn engine(&self) -> &AudioEngine {
        &self.engine
    }

    /// Returns the decoded PCM duration (seconds, computed directly from `samples.len() / (channels * sample_rate)`)
    /// of the currently active Wwise dialogue clip when available, or `None` when no decoded dialogue clip is playing.
    pub fn active_dialog_clip_duration_sec(&self) -> Option<f32> {
        if let Some(clip) = self.engine.dialog_queue().active_clip() {
            let secs = clip.duration_seconds() as f32;
            if secs.is_finite() && secs > 0.0 {
                return Some(secs);
            }
        }
        self.engine
            .active_dialog()
            .filter(|line| line.has_audio && line.total_duration_sec.is_finite() && line.total_duration_sec > 0.0)
            .map(|line| line.total_duration_sec)
    }

    /// Resolves and decodes `event_name` through the attached Wwise store (if present) and returns its
    /// decoded PCM clip duration in seconds (`sample_frames / sample_rate`), or `None` when unavailable.
    pub fn clip_duration_sec(&mut self, event_name: &str) -> Option<f32> {
        let trimmed = event_name.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(active) = self.engine.active_dialog()
            && active
                .event_name
                .as_deref()
                .is_some_and(|ev| ev.eq_ignore_ascii_case(trimmed))
            && let Some(secs) = self.active_dialog_clip_duration_sec()
        {
            return Some(secs);
        }
        let store_arc = self.engine.store_arc();
        let vo_catalog = self.engine.vo_catalog_arc();
        let sample_rate = self.engine.output_sample_rate();
        let src = if let Some(ref store) = store_arc {
            store
                .resolve_event_sources_with_switches(trimmed, &[])
                .into_iter()
                .next()
        } else {
            None
        }
        .or_else(|| vo_catalog.resolve_event_sources(trimmed).into_iter().next())?;
        let clip = decode_clip_from_sources(store_arc.as_deref(), &vo_catalog, src, sample_rate, false)?;
        let secs = clip.duration_seconds() as f32;
        (secs.is_finite() && secs > 0.0).then_some(secs)
    }

    /// Computes the audio-synced subtitle display duration (seconds) for the currently active
    /// dialogue line, falling back to reading-rate scaling when no decoded clip duration is present.
    pub fn subtitle_duration_for_active_dialog(&self, line: &str) -> f32 {
        subtitle_duration_for_dialog_line(line, self.active_dialog_clip_duration_sec())
    }

    /// Active footstep surface (initialized from map name, dynamically overridable per floor material; **UNVERIFIED**).
    pub fn footstep_surface(&self) -> FootstepSurface {
        self.footstep_surface
    }

    /// Overrides the active runtime footstep surface (e.g. `FootstepSurface::Wood` on Sanctuary / Liar's Berg bridges).
    pub fn set_footstep_surface(&mut self, surface: FootstepSurface) {
        self.footstep_surface = surface;
    }

    /// Classifies `material_or_mesh_name` via [`try_classify_footstep_surface`], falling back to the map's default
    /// footstep surface when unrecognized, and updates the active runtime footstep surface.
    pub fn set_footstep_surface_from_material(&mut self, material_or_mesh_name: &str) -> FootstepSurface {
        let surface = try_classify_footstep_surface(material_or_mesh_name)
            .unwrap_or(self.map_default_footstep_surface);
        self.footstep_surface = surface;
        surface
    }

    /// Resets the active runtime footstep surface back to the map's default inferred from `map_name`.
    pub fn reset_footstep_surface_to_map_default(&mut self) {
        self.footstep_surface = self.map_default_footstep_surface;
    }

    /// Mutable access to the underlying [`AudioEngine`] (for master gain control or custom event triggers).
    pub fn engine_mut(&mut self) -> &mut AudioEngine {
        &mut self.engine
    }

    /// Real-time normalized RMS level (`0.0..=1.0`) of the [`crate::audio::VoiceOverBus`] over
    /// the most recently mixed audio block (**UNVERIFIED** host metering).
    pub fn voice_over_rms(&self) -> f32 {
        self.engine.voice_over_rms()
    }

    /// Replaces the map's 3D `AkAmbientSound` placements managed by [`crate::audio::SpatialAmbientLoopManager`].
    pub fn set_ambient_sound_placements(
        &mut self,
        placements: Vec<ow_assets::scene::AmbientSoundPlacement>,
    ) {
        self.spatial_ambient.stop_all(&mut self.engine);
        self.spatial_ambient.set_placements(placements);
    }

    /// Updates nearest 6–8 3D spatial `AkAmbientSound` loops around `listener` with smooth fades.
    pub fn update_spatial_ambient_loops(
        &mut self,
        listener: &SpatialAudioListener,
        dt_sec: f32,
    ) -> usize {
        self.spatial_ambient.update(listener, &mut self.engine, dt_sec)
    }

    /// Stops all active 3D spatial ambient loops cleanly.
    pub fn stop_spatial_ambient_loops(&mut self) {
        self.spatial_ambient.stop_all(&mut self.engine);
    }

    /// Read-only access to the bounded 3D spatial ambient emitter manager.
    pub fn spatial_ambient_manager(&self) -> &crate::audio::SpatialAmbientLoopManager {
        &self.spatial_ambient
    }

    /// Replaces the map's `WillowReplicatedAmbientSound` and `WwiseSoundVolume` zones managed by
    /// [`crate::audio::SoundVolumeManager`].
    pub fn set_soundscape(&mut self, soundscape: ow_assets::sound_volumes::MapSoundscapeExtraction) {
        self.sound_volumes.stop_all(&mut self.engine);
        self.sound_volumes.set_soundscape(soundscape);
        self.cancel_ffyl_heartbeat_prewarm();
        self.reset_health_audio_state();
        self.last_down_phase = DownPhase::Alive;
        self.last_second_wind_active = false;
        self.cue_cooldowns.remove(&PlayAudioCue::FfylHeartbeat);
        self.reset_combat_music_state();
    }

    /// Updates multi-layer replicated ambient sounds and interior/exterior `WwiseSoundVolume` crossfades
    /// around `listener` using `weather_exposure` (`1.0` outdoors -> `0.0` sheltered indoors).
    pub fn update_sound_volumes(
        &mut self,
        listener: &SpatialAudioListener,
        weather_exposure: f32,
        dt_sec: f32,
    ) -> usize {
        self.sound_volumes
            .update(listener, weather_exposure, &mut self.engine, dt_sec)
    }

    /// Stops all active `WwiseSoundVolume` and `WillowReplicatedAmbientSound` voices cleanly.
    pub fn stop_sound_volumes(&mut self) {
        self.sound_volumes.stop_all(&mut self.engine);
    }

    /// Read-only access to the acoustic sound-volume & multi-layer ambient bed manager.
    pub fn sound_volume_manager(&self) -> &crate::audio::SoundVolumeManager {
        &self.sound_volumes
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod southern_shelf_tests {
    use super::*;

    #[test]
    fn southern_shelf_music_cue_metadata_and_titlecard_event_table() {
        assert!(PlayAudioCue::ALL_CH2.contains(&PlayAudioCue::SouthernShelfMusic));
        assert!(PlayAudioCue::ALL.iter().all(|c| c.label() != PlayAudioCue::SouthernShelfMusic.label()));
        assert!(PlayAudioCue::SouthernShelfMusic.is_zone_music());
        assert!(!PlayAudioCue::SouthernShelfMusic.is_npc_voice());
        assert_eq!(PlayAudioCue::SouthernShelfMusic.label(), "southern_shelf_music");
        assert!(cue_switches(PlayAudioCue::SouthernShelfMusic).is_empty());
        let gain = cue_default_gain(PlayAudioCue::SouthernShelfMusic);
        assert!(gain.is_finite() && gain > 0.0 && gain <= 1.0);

        let cands = cue_candidates(PlayAudioCue::SouthernShelfMusic);
        assert_eq!(cands[0], "Ak_Play_Music_Act1_Southern_Shelf");
        assert!(cands.contains(&"Ak_Play_Music_Act1_Glacial"));
        assert!(cands.contains(&"Ak_Play_Map_Southern_Shelf_Oceanic_02"));

        assert_eq!(ZoneMusicTrack::SouthernShelf.cue(), Some(PlayAudioCue::SouthernShelfMusic));
        assert_eq!(ZoneMusicTrack::SouthernShelf.label(), "southern_shelf");

        // Chapter 1 & Chapter 2 titlecard sting lookup (case- and separator-insensitive).
        assert_eq!(
            titlecard_sfx_events("sir_hammerlock"),
            Some((TITLECARD_SFX_HAMMERLOCK, TITLECARD_FLAVORTEXT_SFX_HAMMERLOCK))
        );
        assert_eq!(
            titlecard_sfx_events("Hammerlock"),
            Some((TITLECARD_SFX_HAMMERLOCK, TITLECARD_FLAVORTEXT_SFX_HAMMERLOCK))
        );
        assert_eq!(
            titlecard_sfx_events("boom_bewm"),
            Some((TITLECARD_SFX_BOOM_BEWM, TITLECARD_FLAVORTEXT_SFX_BOOM_BEWM))
        );
        assert_eq!(
            titlecard_sfx_events("BoomBoom"),
            Some((TITLECARD_SFX_BOOM_BEWM, TITLECARD_FLAVORTEXT_SFX_BOOM_BEWM))
        );
        assert_eq!(
            titlecard_sfx_events("captain_flynt"),
            Some((TITLECARD_SFX_FLYNT, TITLECARD_FLAVORTEXT_SFX_FLYNT))
        );
        assert_eq!(
            titlecard_sfx_events("knuckle_dragger"),
            Some((TITLECARD_SFX_KNUCKLE_DRAGGER, TITLECARD_FLAVORTEXT_SFX_KNUCKLE_DRAGGER))
        );
        assert_eq!(titlecard_sfx_events("unknown_boss"), None);
    }

    #[test]
    fn zone_music_controller_transitions_cleanly_to_southern_shelf_track() {
        let mut ctrl = ZoneMusicController::with_crossfade_seconds(1.0);
        assert!(ctrl.set_desired_track(ZoneMusicTrack::SouthernShelf));
        assert_eq!(ctrl.active_track(), ZoneMusicTrack::SouthernShelf);
        assert_eq!(
            ctrl.update(0.5),
            ZoneMusicAction::SetGain {
                track: ZoneMusicTrack::SouthernShelf,
                gain: 0.5,
            }
        );
        assert_eq!(
            ctrl.update(0.5),
            ZoneMusicAction::SetGain {
                track: ZoneMusicTrack::SouthernShelf,
                gain: 1.0,
            }
        );
        // Requesting SouthernShelf again is a no-op (zero duplicate restart).
        assert!(!ctrl.set_desired_track(ZoneMusicTrack::SouthernShelf));
        // Transition to Combat fades out SouthernShelf then starts Combat.
        assert!(ctrl.set_desired_track(ZoneMusicTrack::Combat));
        let action = ctrl.update(1.5);
        assert_eq!(
            action,
            ZoneMusicAction::Start {
                track: ZoneMusicTrack::Combat,
                gain: 0.5,
            }
        );
        assert_eq!(ctrl.active_track(), ZoneMusicTrack::Combat);
    }

    #[test]
    fn prewarm_catalog_covers_hot_gameplay_cues_and_all_loot_container_and_story_events() {
        let core_cues: Vec<PlayAudioCue> = CORE_PREWARM_CUES.iter().map(|&(c, _)| c).collect();
        for required in [
            PlayAudioCue::LevelUp,
            PlayAudioCue::ChestOpen,
            PlayAudioCue::MeleeSwing,
            PlayAudioCue::MeleeImpact,
            PlayAudioCue::HitmarkerNormal,
            PlayAudioCue::HitmarkerCrit,
        ] {
            assert!(
                core_cues.contains(&required),
                "CORE_PREWARM_CUES must include {required:?}"
            );
        }

        let bg_events: Vec<&str> = CONTAINER_AND_STORY_PREWARM_EVENTS
            .iter()
            .map(|&(ev, _)| ev)
            .collect();
        use crate::interact::LootContainerMeshHint as Hint;
        for hint in [
            Hint::BullymongPile,
            Hint::CardboardBox,
            Hint::CashBox,
            Hint::StrongBox,
            Hint::Mailbox,
            Hint::DahlAmmo,
            Hint::Dumpster,
            Hint::HyperionAmmo,
            Hint::HyperionChest,
            Hint::HyperionMinibox,
            Hint::HyperionSmallBox,
            Hint::StorageLocker,
            Hint::Toilet,
            Hint::TreasureChest,
        ] {
            let ev = hint.open_wwise_event();
            assert!(
                bg_events.contains(&ev),
                "CONTAINER_AND_STORY_PREWARM_EVENTS missing container open event {ev} for {hint:?}"
            );
        }
        assert!(bg_events.contains(&"Ak_Play_Cin_Claptrap_Eye_Stolen"));
        assert!(bg_events.contains(&"Ak_Play_UI_HUD_Initialize_Sequence"));
        assert!(is_cinematic_2d_event_name("Ak_Play_Cin_Claptrap_Eye_Stolen"));
    }

    #[test]
    fn background_prewarm_populates_hot_cues_container_and_cinematic_clips_off_main_thread() {
        let dir = std::env::temp_dir().join(format!(
            "ow-host-bg-prewarm-w7-4-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let synth_wav = |samples_i16: &[i16]| -> Vec<u8> {
            let rate = 48_000u32;
            let mut fmt_body = Vec::new();
            fmt_body.extend_from_slice(&1u16.to_le_bytes());
            fmt_body.extend_from_slice(&1u16.to_le_bytes());
            fmt_body.extend_from_slice(&rate.to_le_bytes());
            fmt_body.extend_from_slice(&(rate * 2).to_le_bytes());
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
        };

        let entries: &[(&str, &[i16])] = &[
            ("Play_UI_Alert_Level_Up", &[18_000, -18_000, 18_000, -18_000]),
            ("Play_wep_melee_Maya_swing", &[16_000, -16_000, 16_000, -16_000]),
            ("Play_Obj_BullyMong_Pile_Open", &[20_000, -20_000, 20_000, -20_000]),
            ("Play_Cin_Claptrap_Eye_Stolen", &[22_000, -22_000, 22_000, -22_000]),
            ("Play_UI_HUD_Initialize_Sequence", &[14_000, -14_000, 14_000, -14_000]),
        ];
        let bank_id = ow_assets::wwise::fnv1_32("Synth_BgPrewarm_Bank");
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
            let source_id = 9_100u32 + idx as u32;
            let sound_id = 91_000u32 + idx as u32;
            let action_id = 92_000u32 + idx as u32;
            let wav = synth_wav(pcm);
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
        std::fs::write(dir.join("Audio_Banks.pck"), &pck).unwrap();

        let engine = AudioEngine::new_headless(Some(&dir), 48_000).with_async_decode(true);
        let mut bridge = PlayAudioBridge::from_engine_internal(engine, "Glacial_P", false);
        assert_eq!(bridge.engine().cached_clip_count(), 0);
        assert!(bridge.start_background_prewarm());
        assert!(!bridge.start_background_prewarm(), "duplicate start must be ignored");

        let drained = bridge.drain_background_prewarm();
        assert_eq!(drained, 5, "expected all 5 synthetic clips prewarmed off main thread");
        assert!(bridge.is_background_prewarm_finished());
        assert_eq!(bridge.engine().cached_clip_count(), 5);
        assert_eq!(bridge.stats().prewarmed_clips, 5);
        assert_eq!(
            bridge.resolved_event_name(PlayAudioCue::LevelUp),
            Some("Ak_Play_UI_Alert_Level_Up")
        );
        assert_eq!(
            bridge.resolved_event_name(PlayAudioCue::MeleeSwing),
            Some("Ak_Play_wep_melee_Maya_swing")
        );

        // Triggering prewarmed container & cinematic events hits cache immediately (zero async decode wait).
        assert!(bridge.engine_mut().play_event("Ak_Play_Obj_BullyMong_Pile_Open", 0.7));
        assert!(bridge.engine_mut().play_event("Ak_Play_Cin_Claptrap_Eye_Stolen", 0.9));
        assert_eq!(bridge.engine().pending_async_decode_count(), 0);
        assert_eq!(bridge.engine().active_voice_count(), 2);

        drop(bridge);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod p5_13_cues_tests {
    use super::*;
    use std::time::Instant;

    fn synth_pcm16_wav_mono(samples_i16: &[i16]) -> Vec<u8> {
        let rate = 48_000u32;
        let mut fmt_body = Vec::new();
        fmt_body.extend_from_slice(&1u16.to_le_bytes());
        fmt_body.extend_from_slice(&1u16.to_le_bytes());
        fmt_body.extend_from_slice(&rate.to_le_bytes());
        fmt_body.extend_from_slice(&(rate * 2).to_le_bytes());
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

    fn build_flat_pck(entries: &[(&str, &[i16])]) -> Vec<u8> {
        let bank_id = ow_assets::wwise::fnv1_32("Synth_P5_13_Bank");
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
            let source_id = 31_000u32 + idx as u32;
            let sound_id = 131_000u32 + idx as u32;
            let action_id = 231_000u32 + idx as u32;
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
    fn p5_13_eye_rip_loot_ui_combat_cues_have_unique_labels_gains_buses_and_switches() {
        assert_eq!(SWITCH_PM_FLESH, ow_assets::wwise::fnv1_32("PM_Flesh"));
        assert_eq!(SWITCH_PM_ARMOR, ow_assets::wwise::fnv1_32("PM_Armor"));
        assert_eq!(SWITCH_PM_SHIELD, ow_assets::wwise::fnv1_32("PM_Shield"));

        let mut labels = BTreeSet::new();
        for &cue in PlayAudioCue::ALL
            .iter()
            .chain(PlayAudioCue::ALL_CH2.iter())
            .chain(PlayAudioCue::ALL_WD6.iter())
            .chain(PlayAudioCue::ALL_P5_13.iter())
        {
            assert!(labels.insert(cue.label()), "duplicate cue label {:?}", cue.label());
            assert!(!cue_candidates(cue).is_empty(), "missing candidates for {cue:?}");
            let g = cue_default_gain(cue);
            assert!(g.is_finite() && g > 0.0 && g <= 1.0, "bad default gain {g:?} for {cue:?}");
        }

        assert_eq!(PlayAudioCue::ALL_P5_13.len(), 21);
        for cue in [
            PlayAudioCue::EyeRipCinematic,
            PlayAudioCue::BullymongRoar,
            PlayAudioCue::BullymongIceSmash,
            PlayAudioCue::BullymongGrabTear,
            PlayAudioCue::ClaptrapPanicSparks,
            PlayAudioCue::BossIntroFreezeStinger,
        ] {
            assert!(cue.is_eye_rip());
            assert_eq!(cue.audio_bus(), AudioBus::Sfx);
            assert!(cue_switches(cue).is_empty());
        }

        assert_eq!(cue_switches(PlayAudioCue::EnemyHit), &[SWITCH_FIRST_PERSON, SWITCH_PM_FLESH]);
        assert_eq!(cue_switches(PlayAudioCue::BulletImpactFlesh), &[SWITCH_FIRST_PERSON, SWITCH_PM_FLESH]);
        assert_eq!(cue_switches(PlayAudioCue::BulletImpactMetal), &[SWITCH_FIRST_PERSON, SWITCH_PM_METAL_SOLID]);
        assert_eq!(cue_switches(PlayAudioCue::BulletImpactSnow), &[SWITCH_FIRST_PERSON, SWITCH_PM_SNOW]);
        assert_eq!(cue_switches(PlayAudioCue::BulletImpactIce), &[SWITCH_FIRST_PERSON, SWITCH_PM_ICE]);
        assert!(PlayAudioCue::BulletImpactFlesh.is_bullet_impact());
        assert!(PlayAudioCue::BulletImpactIce.is_bullet_impact());

        assert_eq!(PlayAudioCue::MenumapMusic.audio_bus(), AudioBus::Music);
        assert_eq!(PlayAudioCue::CombatMusic.audio_bus(), AudioBus::Music);
        assert_eq!(PlayAudioCue::NpcVoiceClaptrap.audio_bus(), AudioBus::Dialogue);
        assert_eq!(PlayAudioCue::LootIcePileBreak.audio_bus(), AudioBus::Sfx);
        assert!(PlayAudioCue::EchoOpen.is_ui_menu());
        assert!(PlayAudioCue::EchoClose.is_ui_menu());
        assert!(PlayAudioCue::EchoChirp.is_ui_menu());
    }

    #[test]
    fn p5_13_dynamic_token_routers_for_eye_rip_loot_containers_and_bullet_impacts() {
        assert_eq!(eye_rip_cue_for_token("Ak_Play_Cin_Claptrap_Eye_Stolen"), Some(PlayAudioCue::EyeRipCinematic));
        assert_eq!(eye_rip_cue_for_token("kd_roar"), Some(PlayAudioCue::BullymongRoar));
        assert_eq!(eye_rip_cue_for_token("bullymong_ice_break_slam"), Some(PlayAudioCue::BullymongIceSmash));
        assert_eq!(eye_rip_cue_for_token("bullymong_grab_tear_eye_pop"), Some(PlayAudioCue::BullymongGrabTear));
        assert_eq!(eye_rip_cue_for_token("claptrap_panic_servo_sparks"), Some(PlayAudioCue::ClaptrapPanicSparks));
        assert_eq!(eye_rip_cue_for_token("boss_intro_freeze_stinger"), Some(PlayAudioCue::BossIntroFreezeStinger));
        assert_eq!(eye_rip_cue_for_token("Titlecard_Knuckledragger"), Some(PlayAudioCue::BossIntroFreezeStinger));
        assert_eq!(eye_rip_cue_for_token("unrelated_prop"), None);

        assert_eq!(loot_container_cue_for_token("Skel_BullymongPile"), PlayAudioCue::LootIcePileBreak);
        assert_eq!(loot_container_cue_for_token("Ice_Pile_03"), PlayAudioCue::LootIcePileBreak);
        assert_eq!(loot_container_cue_for_token("Ep1_WeaponLocker"), PlayAudioCue::LootLockerOpen);
        assert_eq!(loot_container_cue_for_token("InteractiveObj_Cashbox"), PlayAudioCue::LootCrateOpen);
        assert_eq!(loot_container_cue_for_token("Cardboard_Box_01"), PlayAudioCue::LootCrateOpen);
        assert_eq!(loot_container_cue_for_token("Red_Weapon_Chest"), PlayAudioCue::ChestOpen);

        assert_eq!(bullet_impact_cue_for_surface("PM_Flesh"), PlayAudioCue::BulletImpactFlesh);
        assert_eq!(bullet_impact_cue_for_surface("WillowAIPawn_Bullymong"), PlayAudioCue::BulletImpactFlesh);
        assert_eq!(bullet_impact_cue_for_surface("Hyperion_Loader_Metal"), PlayAudioCue::BulletImpactMetal);
        assert_eq!(bullet_impact_cue_for_surface("Glacial_Snow_Bank"), PlayAudioCue::BulletImpactSnow);
        assert_eq!(bullet_impact_cue_for_surface("Frozen_Ice_Sheet"), PlayAudioCue::BulletImpactIce);
        assert_eq!(bullet_impact_cue_for_surface("Generic_Wall"), PlayAudioCue::EnemyHit);

        // End-to-end synthetic bank trigger verification across Eye-Rip, loot, UI, and combat cues.
        let dir = std::env::temp_dir().join(format!("ow-host-p5-13-tokens-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let pck = build_flat_pck(&[
            ("Play_Cin_Claptrap_Eye_Stolen", &[20_000, -20_000]),
            ("Play_Mon_BMong_Vox_Roar", &[18_000, -18_000]),
            ("Play_Seq_Ep01_Bullymong_Ice_Break", &[19_000, -19_000]),
            ("Play_Mon_BMong_Grab_IcePick", &[16_000, -16_000]),
            ("Play_CT_ServoShort_HighPerc", &[15_000, -15_000]),
            ("Play_Cin_Titlecard_Knuckledragger", &[22_000, -22_000]),
            ("Play_Obj_BullyMong_Pile_Open", &[17_000, -17_000]),
            ("Play_Locker_Open", &[14_000, -14_000]),
            ("Play_Metal_Crate_Open", &[13_000, -13_000]),
            ("Play_Obj_Pickup_Eridium", &[16_000, -16_000]),
            ("Play_UI_HUD_Token_Unlocked", &[12_000, -12_000]),
            ("Play_UI_Alert_Level_Up", &[21_000, -21_000]),
            ("Play_UI_BackMenu_Open_Main", &[11_000, -11_000]),
            ("Play_UI_BackMenu_Close_Main", &[10_000, -10_000]),
            ("Play_UI_Alert_CoOp_Ding", &[12_000, -12_000]),
            ("Play_Portal_Enter", &[19_000, -19_000]),
            ("Play_UI_Shield_Impact", &[18_000, -18_000]),
            ("Play_Imp_Bullets", &[16_000, -16_000]),
            ("Play_FX_Player_Down_State", &[15_000, -15_000]),
        ]);
        std::fs::write(dir.join("Audio_Banks.pck"), &pck).unwrap();

        let mut bridge = PlayAudioBridge::new_headless(Some(&dir), 48_000, "Glacial_P");
        assert!(bridge.trigger_eye_rip_token("eye_stolen"));
        assert_eq!(bridge.last_triggered_event(), Some(EYE_RIP_STOLEN_SFX));
        assert!(bridge.trigger_eye_rip_token("kd_roar"));
        assert_eq!(bridge.last_triggered_event(), Some(BULLYMONG_ROAR_SFX));
        assert!(bridge.trigger_eye_rip_token("ice_smash"));
        assert_eq!(bridge.last_triggered_event(), Some(BULLYMONG_ICE_BREAK_SFX));
        assert!(bridge.trigger_eye_rip_token("grab_tear"));
        assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_Mon_BMong_Grab_IcePick"));
        assert!(bridge.trigger_eye_rip_token("claptrap_panic_sparks"));
        assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_CT_ServoShort_HighPerc"));
        assert!(bridge.trigger_eye_rip_token("boss_intro_freeze_stinger"));
        assert_eq!(bridge.last_triggered_event(), Some(TITLECARD_SFX_KNUCKLE_DRAGGER));

        assert!(bridge.trigger_loot_container_token("BullymongPile"));
        assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_Obj_BullyMong_Pile_Open"));
        assert!(bridge.trigger_loot_container_token("WeaponLocker"));
        assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_Locker_Open"));
        assert!(bridge.trigger_loot_container_token("Cashbox"));
        assert_eq!(bridge.last_triggered_event(), Some("Ak_Play_Metal_Crate_Open"));

        assert!(bridge.trigger_bullet_impact_surface("PM_Flesh"));
        assert!(bridge.trigger_bullet_impact_surface("PM_Metal_Solid"));
        assert!(bridge.trigger_bullet_impact_surface("PM_Snow"));
        assert!(bridge.trigger_bullet_impact_surface("PM_Ice"));
        assert!(bridge.trigger(PlayAudioCue::PickupEridium));
        assert!(bridge.trigger(PlayAudioCue::XpGain));
        assert!(bridge.trigger(PlayAudioCue::LevelUp));
        assert!(bridge.trigger(PlayAudioCue::EchoOpen));
        assert!(bridge.trigger(PlayAudioCue::EchoClose));
        assert!(bridge.trigger(PlayAudioCue::EchoChirp));
        assert!(bridge.trigger(PlayAudioCue::FastTravelWarp));
        assert!(bridge.trigger(PlayAudioCue::ShieldHit));
        assert!(bridge.trigger(PlayAudioCue::FfylHeartbeat));

        drop(bridge);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn p5_13_glacial_background_prewarm_warms_eye_rip_loot_and_vo_without_blocking() {
        let dir = std::env::temp_dir().join(format!("ow-host-p5-13-glacial-prewarm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let en_dir = dir.join("English(US)");
        std::fs::create_dir_all(&en_dir).unwrap();

        let pck = build_flat_pck(&[
            ("Play_Cin_Claptrap_Eye_Stolen", &[22_000, -22_000, 22_000, -22_000]),
            ("Play_Mon_BMong_Vox_Roar", &[19_000, -19_000]),
            ("Play_Seq_Ep01_Bullymong_Ice_Break", &[18_000, -18_000]),
            ("Play_Cin_Titlecard_Knuckledragger", &[21_000, -21_000]),
            ("Play_Obj_BullyMong_Pile_Open", &[17_000, -17_000]),
            ("Play_UI_Alert_Level_Up", &[20_000, -20_000]),
        ]);
        std::fs::write(dir.join("Audio_Banks.pck"), &pck).unwrap();

        let vo_pck = build_flat_pck(&[
            ("Play_VO_Ep17_Pt1_09g_EchoX_Claptrap_01", &[16_000, -16_000, 16_000, -16_000]),
        ]);
        std::fs::write(en_dir.join("Audio_Banks.pck"), &vo_pck).unwrap();

        let engine = AudioEngine::new_headless(Some(&dir), 48_000).with_async_decode(true);
        let mut bridge = PlayAudioBridge::from_engine_internal(engine, "Glacial_P", false);
        let t0 = Instant::now();
        assert!(bridge.start_background_prewarm());
        let spawn_ms = t0.elapsed().as_millis();
        assert!(spawn_ms < 50, "start_background_prewarm blocked main thread for {spawn_ms:?} ms");

        let drained = bridge.drain_background_prewarm();
        assert!(drained >= 6, "expected >= 6 prewarmed Glacial clips, got {drained:?}");
        assert!(bridge.is_background_prewarm_finished());

        // Prewarmed Eye-Rip, loot, and level-up cues hit cache immediately with zero async decode submissions.
        assert!(bridge.trigger(PlayAudioCue::EyeRipCinematic));
        assert!(bridge.trigger(PlayAudioCue::BullymongRoar));
        assert!(bridge.trigger(PlayAudioCue::BullymongIceSmash));
        assert!(bridge.trigger(PlayAudioCue::BossIntroFreezeStinger));
        assert!(bridge.trigger(PlayAudioCue::LootIcePileBreak));
        assert!(bridge.trigger(PlayAudioCue::LevelUp));
        assert_eq!(bridge.engine().pending_async_decode_count(), 0);
        assert_eq!(bridge.engine().deferred_decode_count(), 0);

        // Prewarmed Eye-Rip Claptrap VO hits cache immediately on enqueue_dialog!
        let outcome = bridge.engine_mut().enqueue_dialog(crate::audio::DialogLineRequest {
            line_id: 701,
            speaker: "Claptrap".to_string(),
            subtitle_text: "Synthetic panic line".to_string(),
            portrait_hint: Some("Claptrap".to_string()),
            wem_source_id: None,
            ak_event_id: None,
            event_name: Some(EYE_RIP_VO_CLAPTRAP_PANIC.to_string()),
            is_echo: false,
            priority: 96,
            fallback_duration_sec: 2.0,
        });
        assert_eq!(outcome, crate::audio::DialogEnqueueOutcome::StartedImmediately);
        assert!(
            bridge.engine().active_dialog().is_some_and(|d| d.has_audio),
            "prewarmed Eye-Rip VO must attach immediately from vo_clip_cache"
        );
        assert!(!bridge.engine().has_pending_dialog_audio());

        drop(bridge);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
