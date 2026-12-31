//! Mega Wave 17C–20C Live Integration Glue (`PlayWorld` & bridge side tables).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Wires all merged Wave 16–20 systems cleanly into live `--play` using bounded, ABA-safe,
//! `Weak`-liveness-pruned per-world and per-bridge side tables (`UNVERIFIED` host stand-in
//! tunings unless backed by recorded real-game ground truth):
//! - **#1419**: Dual Boss Health/Shield/Status Bar (`BossHealthBarView`), Maya 10-Skill Buff
//!   Strip (`HudBuffIconEntry`), and XP Gain Pulse (`XpBarGainPulse`).
//! - **#1403 / #1416 / #1420**: Maya Phaselock Capstones (`ImmuneBossBlast`, Converge pull,
//!   Helios, Ruin, Sweet Release orbs, Cloud Kill, Sub-Sequence chain-seek, Thoughtlock) +
//!   Wave 20 Phaselock/Barrel/Pile/Psycho VFX spawners & audio cues.
//! - **#1397**: Elemental Barrels (`BarrelFieldState`), Hazard Pools (`ElementalHazardField`),
//!   and Destructible Piles (`DestructiblePileState`).
//! - **#1389**: Nomad Door-Shield zones, Suicide Psycho live-grenade drops & fuse beeps,
//!   Badass elemental auras & spawn horn.
//! - **#1414**: 8-Manufacturer Weapon Quirks (Jakobs crit, Maliwan elemental splash, Torgue
//!   gyrojet, Tediore throw bonus, Dahl SMG 4-round ADS burst, Hyperion, Vladof, Bandit).
//! - **#1402 / #1399 / #1404 / #1401 / #1413 / #1392 / #1390 / #1420**: Quick-Change Station,
//!   Pause Graphics Toggles & `KeybindMap`, Vendor 20:00 IOTD Countdown + Sell-All-Trash
//!   Preview + Refill-All-Ammo, Fast Travel Zone Badges & Kiosk Animator, 3D Inspect Presets
//!   & Rim Lights + Thumb LRU Guard, `profile.owpf` Cross-Character Profile Store, Dynamic
//!   Music State Machine + `-4.5 dB` ECHO/Dialogue Ducking, and 4-Map `sanitize_for_reload()`
//!   + Chapter 3D Mission Markers.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::rc::Rc;

use ow_core::num::sqrt_f64;

use super::{ActionBridge, MissionTurnInHandle, PlayWorld, wave5_bridge_key};
use crate::ai::{BadassModifier, ElementalDotKind, SuicideDetonationEvent, WorldEnemyKind};
use crate::audio::cues::{MusicIntensitySignals, PlayAudioCue};
use crate::char_select_movie::{
    QuickChangeApplyResult, QuickChangeSession, QuickChangeTab, SkillRespecOutcome,
};
use crate::fast_travel_movie::{FastTravelZoneBadge, fast_travel_zone_badge_for_location};
use crate::fast_travel_station::{FastTravelKioskAnimator, FastTravelKioskVisualOutput, FastTravelKioskVisualState};
use crate::interact::{
    BarrelBlastDescriptor, BarrelFieldState, DestructiblePileKind, DestructiblePileState,
    ElementalBarrelKind, PileLootDropKind, PileLootPopDescriptor, PileSmashSource,
};
use crate::inventory_scene::{InspectFocusPreset, InspectPresetRig, InspectRimLight, inspect_rarity_rim_light};
use crate::inventory_thumbs::{
    BoundedThumbCacheGuard, MAX_THUMB_BUDGET_BYTES, MAX_THUMB_CACHE_CAPACITY,
    ThumbElementBadge, ThumbManufacturerBadge,
};
use crate::loadout::{PlayLoadout, WeaponFamily};
use crate::loot::LootPickupKind;
use crate::overlay::{
    BossHealthBarView, HudBuffIconEntry, HudBuffSkillKind, MAX_BOSS_HEALTH_BARS,
    MAX_HUD_BUFF_ICONS, XpBarGainPulse,
};
use crate::pause_movie::{
    KeybindAction, KeybindCode, KeybindMap, KeybindRebindOutcome, ShadowQualityPreset,
    VaultHunterClass,
};
use crate::projectiles::ElementalHazardField;
use crate::skill_effects::{
    CloudKillTracker, ConvergeStaggerPullEvent, HeliosDetonationDescriptor, PhaselockOutcome,
    RuinSimultaneousDetonation, SubSequenceChainTracker, SweetReleaseHomingOrbBurst,
    ThoughtlockAggroState, eval_converge_stagger_pull, eval_helios_detonation,
    eval_ruin_simultaneous_detonation, eval_sweet_release_homing_orbs, eval_thoughtlock_aggro,
};
use crate::vendor_movie::{
    AmmoRefillAllSummary, AmmoRefillPoolSpec, IotdUrgencyTier, SellAllTrashPreview,
    SellTrashCandidate, VendorAmmoKind, VendorIotdCountdown, VendorIotdFrameStyle,
};
use crate::vfx::VfxElement;
use crate::weapon_firing_data::TorgueGyrojetDescriptor;

/// Hard upper bound on queued Wave 20 VFX events per bridge frame (`UNVERIFIED`).
pub(super) const MAX_WAVE17_VFX_EVENTS: usize = 64;
/// Hard upper bound on Wave 17C–20C bridge side-channel entries across live [`ActionBridge`]s.
const MAX_WAVE17_BRIDGE_ENTRIES: usize = 128;
/// Hard upper bound on tracked Badass / Suicide Psycho entity IDs per world (`UNVERIFIED`).
const MAX_TRACKED_ELITE_IDS: usize = 128;
/// Proximity distance (uu) at which a Fast Travel kiosk transitions from `Idle` to
/// `PlayerProximityGlow` (`UNVERIFIED` host stand-in).
const FAST_TRAVEL_KIOSK_GLOW_RADIUS_UU: f64 = 480.0;
/// Maximum distance (uu) for player splash damage from barrels or Suicide Psycho drops (`UNVERIFIED`).
const PLAYER_HAZARD_VERTICAL_HALF_HEIGHT_UU: f64 = 96.0;

/// Bounded Wave 20 VFX event routed from [`PlayWorld`] to [`PlayDrawer`]'s [`crate::vfx::VfxState`]
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Wave17VfxEvent {
    PhaselockOrb {
        origin: [f32; 3],
        scale: f32,
    },
    ConvergeSingularity {
        origin: [f32; 3],
        radius_uu: f32,
    },
    HeliosFireball {
        origin: [f32; 3],
        scale: f32,
    },
    RuinTriElement {
        origin: [f32; 3],
        scale: f32,
    },
    SweetReleaseOrb {
        origin: [f32; 3],
        target_hint: Option<[f32; 3]>,
    },
    CloudKillAcid {
        origin: [f32; 3],
        radius_uu: f32,
    },
    BarrelLeakJet {
        origin: [f32; 3],
        dir: [f32; 3],
        element: VfxElement,
    },
    BarrelDetonation {
        origin: [f32; 3],
        radius_uu: f32,
        element: VfxElement,
    },
    PileSmashDebris {
        origin: [f32; 3],
        pile_kind_idx: u8,
    },
    SuicidePsychoFuse {
        origin: [f32; 3],
    },
}

/// Summary of the active weapon's Wave 19B manufacturer quirk state (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct ActiveWeaponQuirkSummary {
    pub manufacturer: String,
    pub crit_bonus_mult: f64,
    pub maliwan_splash_scale: f64,
    pub torgue_gyrojet: Option<TorgueGyrojetDescriptor>,
    pub dahl_ads_burst_count: i32,
    pub tediore_throw_ready: bool,
    pub hyperion_reverse_recoil: bool,
    pub vladof_spin_up: bool,
    pub bandit_extended_mag: bool,
}

/// Compact snapshot of the live 20:00 Vendor Item of the Day countdown (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct LiveVendorIotdStatus {
    pub remaining_secs: f32,
    pub formatted_mm_ss: String,
    pub urgency: IotdUrgencyTier,
    pub frame_style: VendorIotdFrameStyle,
    pub restock_count: u64,
}

/// Outcome of executing live `"Refill All Ammo"` at an open vendor (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveAmmoRefillOutcome {
    pub packs_bought: u32,
    pub total_spent: u32,
    pub pools_refilled: usize,
    pub succeeded: bool,
    pub toast: String,
}

/// Read-only Maya Phaselock capstone evaluation snapshot for HUD / E2E inspection (`UNVERIFIED`).
#[derive(Debug, Clone, Default)]
pub struct MayaPhaselockCapstoneState {
    pub last_converge: Option<ConvergeStaggerPullEvent>,
    pub last_helios: Option<HeliosDetonationDescriptor>,
    pub last_ruin: Option<RuinSimultaneousDetonation>,
    pub last_sweet_release: Option<SweetReleaseHomingOrbBurst>,
    pub active_thoughtlock: Option<ThoughtlockAggroState>,
    pub last_sub_sequence_target_id: Option<u32>,
    pub sub_sequence_chains_used: u8,
    pub active_cloud_kill_zones: usize,
    pub boss_blast_count: u32,
}

/// Per-frame Wave 17C–20C bridge payload transferred from [`PlayWorld::step`] to
/// [`PlayDrawer::snapshot`] via [`wave5_bridge_key`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Default)]
pub(super) struct Wave17BridgeFrame {
    pub boss_bars: Vec<BossHealthBarView>,
    pub skill_buffs: Vec<HudBuffIconEntry>,
    pub xp_gain_pulse: XpBarGainPulse,
    pub player_level: u32,
    pub vfx_events: Vec<Wave17VfxEvent>,
    pub music_signals: MusicIntensitySignals,
    pub dialogue_duck_hint: bool,
    pub kiosk_visual: Option<FastTravelKioskVisualOutput>,
    pub inspect_rim_light: Option<InspectRimLight>,
    pub ssao_enabled: bool,
    pub bloom_enabled: bool,
    pub ink_outlines_enabled: bool,
    pub shadow_quality: ShadowQualityPreset,
}

struct Wave17WorldEntry {
    owner: std::rc::Weak<RefCell<crate::missions_movie::MissionTurnInState>>,
    map_label_hash: u64,
    prev_sim_time_sec: f32,
    // #1419 HUD Boss Bars, Maya Buff Strip & XP Pulse
    boss_bar_tracks: BTreeMap<String, BossHealthBarView>,
    last_boss_bars: Vec<BossHealthBarView>,
    last_skill_buffs: Vec<HudBuffIconEntry>,
    xp_gain_pulse: XpBarGainPulse,
    // #1403 Maya Phaselock Capstones
    cloud_kill_tracker: CloudKillTracker,
    sub_sequence_tracker: SubSequenceChainTracker,
    capstone_state: MayaPhaselockCapstoneState,
    // #1397 Barrels, Hazard Pools & Destructible Piles
    barrel_field: BarrelFieldState,
    hazard_field: ElementalHazardField,
    pile_state: DestructiblePileState,
    // #1389 Elite & Suicide Psycho Tracking
    announced_badass_ids: BTreeSet<u64>,
    armed_suicide_psycho_ids: BTreeSet<u64>,
    last_suicide_detonations: Vec<SuicideDetonationEvent>,
    // #1416 Wave 20 VFX queue
    pending_vfx_events: VecDeque<Wave17VfxEvent>,
    // #1402 Quick-Change Station
    quick_change: Option<QuickChangeSession>,
    // #1404 Vendor 20:00 IOTD Countdown
    vendor_iotd: VendorIotdCountdown,
    // #1401 Fast Travel Kiosk Animator
    ft_kiosk_animator: FastTravelKioskAnimator,
    last_kiosk_output: FastTravelKioskVisualOutput,
    // #1413 3D Inspect Presets, Rim Light & Bounded Thumb Guard
    inspect_rig: InspectPresetRig,
    thumb_cache_guard: BoundedThumbCacheGuard<String>,
    // #1392 Cross-character profile.owpf
    profile: ow_save::PlayerProfile,
    // #1420 Dynamic Music Tracking
    had_boss_active_prev_step: bool,
    pending_boss_defeated_signal: bool,
    last_music_signals: MusicIntensitySignals,
    // #1390 Reload Sanitize Count
    last_reload_sanitized_count: usize,
}

fn fnv1a_wave17(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

impl Wave17WorldEntry {
    fn new(handle: &MissionTurnInHandle, map_label_hash: u64, sim_time_sec: f32) -> Self {
        let mut profile = ow_save::PlayerProfile::new();
        profile.golden_keys = 1;
        let mut kiosk = FastTravelKioskAnimator::new(FastTravelKioskVisualState::Idle);
        let initial_kiosk = kiosk.advance(0.0);
        Self {
            owner: Rc::downgrade(handle),
            map_label_hash,
            prev_sim_time_sec: if sim_time_sec.is_finite() { sim_time_sec } else { 0.0 },
            boss_bar_tracks: BTreeMap::new(),
            last_boss_bars: Vec::new(),
            last_skill_buffs: Vec::new(),
            xp_gain_pulse: XpBarGainPulse::new(),
            cloud_kill_tracker: CloudKillTracker::new(),
            sub_sequence_tracker: SubSequenceChainTracker::new(),
            capstone_state: MayaPhaselockCapstoneState::default(),
            barrel_field: BarrelFieldState::new(),
            hazard_field: ElementalHazardField::new(),
            pile_state: DestructiblePileState::new(),
            announced_badass_ids: BTreeSet::new(),
            armed_suicide_psycho_ids: BTreeSet::new(),
            last_suicide_detonations: Vec::new(),
            pending_vfx_events: VecDeque::new(),
            quick_change: None,
            vendor_iotd: VendorIotdCountdown::new(),
            ft_kiosk_animator: kiosk,
            last_kiosk_output: initial_kiosk,
            inspect_rig: InspectPresetRig::new(),
            thumb_cache_guard: BoundedThumbCacheGuard::new(
                MAX_THUMB_CACHE_CAPACITY,
                MAX_THUMB_BUDGET_BYTES,
            ),
            profile,
            had_boss_active_prev_step: false,
            pending_boss_defeated_signal: false,
            last_music_signals: MusicIntensitySignals::default(),
            last_reload_sanitized_count: 0,
        }
    }

    fn is_live_for(&self, handle: &MissionTurnInHandle) -> bool {
        self.owner.strong_count() > 0 && std::ptr::eq(self.owner.as_ptr(), Rc::as_ptr(handle))
    }

    fn reset_transient_for_map_or_rewind(&mut self, map_label_hash: u64, sim_time_sec: f32) {
        self.map_label_hash = map_label_hash;
        self.prev_sim_time_sec = if sim_time_sec.is_finite() { sim_time_sec } else { 0.0 };
        self.boss_bar_tracks.clear();
        self.last_boss_bars.clear();
        self.cloud_kill_tracker = CloudKillTracker::new();
        self.sub_sequence_tracker.reset();
        self.capstone_state = MayaPhaselockCapstoneState::default();
        self.barrel_field.clear();
        self.hazard_field.clear();
        self.pile_state.clear();
        self.announced_badass_ids.clear();
        self.armed_suicide_psycho_ids.clear();
        self.last_suicide_detonations.clear();
        self.pending_vfx_events.clear();
        self.had_boss_active_prev_step = false;
        self.pending_boss_defeated_signal = false;
    }

    fn push_vfx(&mut self, ev: Wave17VfxEvent) {
        if self.pending_vfx_events.len() >= MAX_WAVE17_VFX_EVENTS {
            self.pending_vfx_events.pop_front();
        }
        self.pending_vfx_events.push_back(ev);
    }
}

thread_local! {
    static WAVE17_WORLD_STATE_MAP: RefCell<BTreeMap<usize, Wave17WorldEntry>> =
        const { RefCell::new(BTreeMap::new()) };
    static WAVE17_BRIDGE_MAP: RefCell<BTreeMap<usize, Wave17BridgeFrame>> =
        const { RefCell::new(BTreeMap::new()) };
}

/// Publishes one frame's Wave 17C–20C bridge payload onto the thread-local side channel keyed
/// by `wave5_bridge_key(bridge)` (`UNVERIFIED` host stand-in).
pub(super) fn publish_wave17_bridge_frame(bridge: &ActionBridge, frame: Wave17BridgeFrame) {
    let key = wave5_bridge_key(bridge);
    WAVE17_BRIDGE_MAP.with(|map| {
        let mut guard = map.borrow_mut();
        if guard.len() >= MAX_WAVE17_BRIDGE_ENTRIES && !guard.contains_key(&key) {
            if let Some(oldest) = guard.keys().next().copied() {
                guard.remove(&oldest);
            }
        }
        guard.insert(key, frame);
    });
}

/// Drains the latest Wave 17C–20C bridge payload published for `bridge` (`UNVERIFIED`).
pub(super) fn take_wave17_bridge_frame(bridge: &ActionBridge) -> Option<Wave17BridgeFrame> {
    let key = wave5_bridge_key(bridge);
    WAVE17_BRIDGE_MAP.with(|map| map.borrow_mut().remove(&key))
}

const fn pile_kind_to_vfx_idx(kind: DestructiblePileKind) -> u8 {
    match kind {
        DestructiblePileKind::IcePile => 0,
        DestructiblePileKind::BullymongPile => 1,
        DestructiblePileKind::SkagPile => 2,
    }
}

fn first_hour_boss_display_name(
    boss_id: Option<&str>,
    display_override: Option<&str>,
    archetype: WorldEnemyKind,
) -> Option<(String, String)> {
    if let Some(override_name) = display_override
        && !override_name.trim().is_empty()
    {
        let key = boss_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(override_name)
            .to_ascii_lowercase();
        return Some((key, override_name.trim().to_string()));
    }
    if let Some(id) = boss_id {
        let lower = id.trim().to_ascii_lowercase();
        let pretty = match lower.as_str() {
            "knuckle_dragger" => "Knuckle Dragger",
            "boom" => "Boom",
            "bewm" => "Bewm",
            "boom_bewm" => "Boom Bewm",
            "captain_flynt" => "Captain Flynt",
            "bad_maw" => "Bad Maw",
            "savage_lee" => "Savage Lee",
            "boll" => "Boll",
            "midgemong" | "midge_mong" => "Midgemong",
            "doc_mercy" => "Doc Mercy",
            other if !other.is_empty() => id.trim(),
            _ => "",
        };
        if !pretty.is_empty() {
            return Some((lower, pretty.to_string()));
        }
    }
    match archetype {
        WorldEnemyKind::BossKnuckleDragger => {
            Some(("knuckle_dragger".to_string(), "Knuckle Dragger".to_string()))
        }
        WorldEnemyKind::BossBoomBewm => Some(("boom_bewm".to_string(), "Boom Bewm".to_string())),
        WorldEnemyKind::BossCaptainFlynt => {
            Some(("captain_flynt".to_string(), "Captain Flynt".to_string()))
        }
        _ => None,
    }
}

fn ammo_kind_to_reserve_index(kind: VendorAmmoKind) -> Option<usize> {
    match kind {
        VendorAmmoKind::Pistol => Some(0),
        VendorAmmoKind::Smg => Some(1),
        VendorAmmoKind::Ar => Some(2),
        VendorAmmoKind::Shotgun => Some(3),
        VendorAmmoKind::Sniper => Some(4),
        VendorAmmoKind::Launcher => Some(5),
        VendorAmmoKind::Grenade => None,
    }
}

const ALL_RESERVE_AMMO_KINDS: [VendorAmmoKind; 6] = [
    VendorAmmoKind::Pistol,
    VendorAmmoKind::Smg,
    VendorAmmoKind::Ar,
    VendorAmmoKind::Shotgun,
    VendorAmmoKind::Sniper,
    VendorAmmoKind::Launcher,
];

fn ammo_pack_size_and_cost(kind: VendorAmmoKind, player_level: u32) -> (u32, u32) {
    let lv = player_level.clamp(1, 80);
    let scale = 1u32.saturating_add(lv / 4);
    match kind {
        VendorAmmoKind::Pistol => (54, 15u32.saturating_mul(scale)),
        VendorAmmoKind::Ar => (54, 24u32.saturating_mul(scale)),
        VendorAmmoKind::Shotgun => (20, 26u32.saturating_mul(scale)),
        VendorAmmoKind::Smg => (72, 22u32.saturating_mul(scale)),
        VendorAmmoKind::Sniper => (12, 34u32.saturating_mul(scale)),
        VendorAmmoKind::Launcher => (3, 95u32.saturating_mul(scale)),
        VendorAmmoKind::Grenade => (1, 42u32.saturating_mul(scale)),
    }
}

impl PlayWorld {
    #[inline]
    fn wave17_state_key(&self) -> usize {
        self as *const PlayWorld as usize
    }

    fn with_wave17_state_mut<R>(&mut self, f: impl FnOnce(&mut Wave17WorldEntry) -> R) -> R {
        let key = self.wave17_state_key();
        let map_hash = fnv1a_wave17(&self.map_label);
        let sim_time = if self.sim_time_sec.is_finite() {
            self.sim_time_sec
        } else {
            0.0
        };
        let handle = self.mission_turn_in.clone();
        WAVE17_WORLD_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            let entry = guard
                .entry(key)
                .or_insert_with(|| Wave17WorldEntry::new(&handle, map_hash, sim_time));
            if !entry.is_live_for(&handle) {
                *entry = Wave17WorldEntry::new(&handle, map_hash, sim_time);
            } else if entry.map_label_hash != map_hash || sim_time + 1e-4 < entry.prev_sim_time_sec
            {
                entry.reset_transient_for_map_or_rewind(map_hash, sim_time);
            }
            entry.prev_sim_time_sec = sim_time;
            f(entry)
        })
    }

    fn with_wave17_state_ref<R>(&self, f: impl FnOnce(Option<&Wave17WorldEntry>) -> R) -> R {
        let key = self.wave17_state_key();
        WAVE17_WORLD_STATE_MAP.with(|map| {
            let guard = map.borrow();
            let live = guard
                .get(&key)
                .filter(|entry| entry.is_live_for(&self.mission_turn_in));
            f(live)
        })
    }

    /// Number of live per-world Wave 17C–20C side-table entries after pruning dead `Weak` owners
    /// (`UNVERIFIED` diagnostic helper).
    pub fn live_wave17_world_state_entries() -> usize {
        WAVE17_WORLD_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            guard.len()
        })
    }

    pub(super) fn push_wave17_vfx_event(&mut self, ev: Wave17VfxEvent) {
        self.with_wave17_state_mut(|entry| entry.push_vfx(ev));
    }

    // -----------------------------------------------------------------------------------------
    // #1419 Dual Boss Health/Shield/Status Bar + Maya 10-Skill Buff Strip + XP Gain Pulse
    // -----------------------------------------------------------------------------------------

    /// Triggers the live HUD XP bar gain pulse & optional golden level-up flash (`#1419`;
    /// `UNVERIFIED` host stand-in).
    pub(super) fn notify_wave17_xp_gain(
        &mut self,
        prev_frac: f32,
        new_frac: f32,
        xp_amount: u32,
        crossed_level_up: bool,
        new_level: u32,
    ) {
        self.with_wave17_state_mut(|entry| {
            entry
                .xp_gain_pulse
                .trigger_gain(prev_frac, new_frac, xp_amount, crossed_level_up, new_level);
        });
    }

    /// Returns a snapshot of the active [`XpBarGainPulse`] (`#1419`; `UNVERIFIED`).
    pub fn active_xp_bar_gain_pulse(&self) -> XpBarGainPulse {
        self.with_wave17_state_ref(|e| {
            e.map_or_else(XpBarGainPulse::new, |st| st.xp_gain_pulse.clone())
        })
    }

    /// Updates live Maya skill modifiers and syncs the action skill runtime (`UNVERIFIED`).
    pub fn set_live_maya_skill_modifiers(
        &mut self,
        mods: crate::skill_effects::LiveMayaSkillModifiers,
    ) {
        self.live_skill_mods = mods;
        self.sync_skill_runtime_profile();
    }

    /// Sets an active ECHO/story dialogue subtitle for live HUD & `-4.5 dB` ducking (`UNVERIFIED`).
    pub fn set_active_dialog_subtitle(
        &mut self,
        speaker: impl Into<String>,
        line: impl Into<String>,
        duration_sec: f32,
    ) {
        let dur = if duration_sec.is_finite() && duration_sec > 0.0 {
            duration_sec.clamp(0.1, 30.0)
        } else {
            3.0
        };
        self.dialog_subtitle = Some(crate::overlay::DialogSubtitleView {
            speaker: speaker.into(),
            line: line.into(),
            remaining_sec: dur,
        });
    }

    /// Returns the live Dual Boss Health/Shield/Status bars (`#1419`; `UNVERIFIED`).
    pub fn active_boss_health_bars(&self) -> Vec<BossHealthBarView> {
        self.with_wave17_state_ref(|e| e.map_or_else(Vec::new, |st| st.last_boss_bars.clone()))
    }

    /// Returns Maya's live 10-skill buff strip (`#1419`; `UNVERIFIED`).
    pub fn active_skill_buff_strip(&self) -> Vec<HudBuffIconEntry> {
        self.with_wave17_state_ref(|e| e.map_or_else(Vec::new, |st| st.last_skill_buffs.clone()))
    }

    /// Recomputes live dual boss bars (`BossHealthBarView`) from `world_encounters` and
    /// `early_campaign` bosses, stepping smooth damage trails by `dt_sec` (`#1419`; `UNVERIFIED`).
    ///
    /// Mirrors BL2's engaged-boss visibility rules (`select_enemy_hud_bars`): suppresses cutscene
    /// bosses (`EyeRipAmbush`) and requires the boss to be within `BOSS_ENEMY_MAX_DIST_UU` (`2800`
    /// uu) AND either have clear world LOS, be recently damaged, or already missing health so a
    /// distant unengaged boss (e.g., Knuckle Dragger outside Claptrap's Place) never pops up a
    /// premature health bar indoors.
    pub(super) fn sync_and_step_boss_health_bars(&mut self, dt_sec: f32) -> Vec<BossHealthBarView> {
        let mut live_boss_samples: Vec<(String, String, u32, f32, f32, bool, bool, bool, bool, bool, bool)> =
            Vec::new();
        let eye_rip_active = self
            .early_campaign
            .as_ref()
            .is_some_and(|ec| ec.active_eye_rip_cutscene().is_some());
        let eye = [
            self.mover.location[0],
            self.mover.location[1],
            self.mover.location[2] + 64.0,
        ];
        let eye_valid = eye.iter().all(|c| c.is_finite());
        if let Some(director) = self.world_encounters.as_ref() {
            for (&entity_id, enemy) in director.enemies() {
                let is_named_boss = enemy.is_boss
                    || enemy.boss_id.is_some()
                    || matches!(
                        enemy.archetype,
                        WorldEnemyKind::BossKnuckleDragger
                            | WorldEnemyKind::BossBoomBewm
                            | WorldEnemyKind::BossCaptainFlynt
                    );
                if !is_named_boss || !enemy.is_alive() {
                    continue;
                }
                let is_knuckle_dragger = enemy.archetype == WorldEnemyKind::BossKnuckleDragger
                    || enemy
                        .boss_id
                        .as_deref()
                        .is_some_and(|id| id.eq_ignore_ascii_case("knuckle_dragger"));
                if eye_rip_active && is_knuckle_dragger {
                    continue;
                }
                if eye_valid && enemy.location.iter().all(|c| c.is_finite()) {
                    let dx = enemy.location[0] - eye[0];
                    let dy = enemy.location[1] - eye[1];
                    let dz = enemy.location[2] - eye[2];
                    let dist = super::sqrt_f64(dx * dx + dy * dy + dz * dz);
                    if !dist.is_finite() || dist > super::BOSS_ENEMY_MAX_DIST_UU {
                        continue;
                    }
                    let recently_damaged = self.last_damaged_boss_id == Some(entity_id)
                        && self.last_damaged_boss_linger_sec > 0.0;
                    let already_damaged = enemy.max_hp.is_finite()
                        && enemy.max_hp > 0.0
                        && enemy.hp < enemy.max_hp - 0.5;
                    let boss_chest = [enemy.location[0], enemy.location[1], enemy.location[2] + 56.0];
                    let has_los = self.has_clear_los_to_point(eye, boss_chest);
                    if !has_los && !recently_damaged && !already_damaged {
                        continue;
                    }
                }
                let Some((base_key, name)) = first_hour_boss_display_name(
                    enemy.boss_id.as_deref(),
                    enemy.scripted_id.as_deref().filter(|_| enemy.boss_id.is_none()),
                    enemy.archetype,
                ) else {
                    continue;
                };
                // Distinct key per entity so dual bosses (e.g., Boom & Bewm) keep independent bars.
                let track_key = format!("{base_key}#{entity_id}");
                let hp_frac = if enemy.max_hp.is_finite() && enemy.max_hp > 0.0 {
                    (enemy.hp / enemy.max_hp).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let has_shield = enemy.max_shield.is_finite() && enemy.max_shield > 0.0;
                let sh_frac = if has_shield {
                    (enemy.shield / enemy.max_shield).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let burning = enemy
                    .active_dots
                    .iter()
                    .any(|d| d.kind == ElementalDotKind::Fire && d.remaining_sec > 0.0);
                let shocked = enemy
                    .active_dots
                    .iter()
                    .any(|d| d.kind == ElementalDotKind::Shock && d.remaining_sec > 0.0);
                let corroded = enemy
                    .active_dots
                    .iter()
                    .any(|d| d.kind == ElementalDotKind::Corrosive && d.remaining_sec > 0.0);
                let slagged = enemy
                    .active_dots
                    .iter()
                    .any(|d| d.kind == ElementalDotKind::Slag && d.remaining_sec > 0.0);
                let phaselocked = enemy.phaselock_remaining_sec > 0.0;
                live_boss_samples.push((
                    track_key,
                    name,
                    enemy.enemy_level.max(1),
                    hp_frac,
                    sh_frac,
                    has_shield,
                    burning,
                    shocked,
                    corroded,
                    slagged,
                    phaselocked,
                ));
            }
        }
        self.with_wave17_state_mut(|entry| {
            let mut active_keys = BTreeSet::new();
            for (
                key,
                name,
                level,
                hp_frac,
                sh_frac,
                has_shield,
                burning,
                shocked,
                corroded,
                slagged,
                phaselocked,
            ) in live_boss_samples
            {
                active_keys.insert(key.clone());
                let bar = entry
                    .boss_bar_tracks
                    .entry(key)
                    .or_insert_with(|| BossHealthBarView::new(name.clone(), level, hp_frac, sh_frac, has_shield));
                bar.level = level.max(1);
                bar.apply_health_shield(hp_frac, sh_frac, has_shield);
                bar.burning = burning;
                bar.electrocuted = shocked;
                bar.corroding = corroded;
                bar.slagged = slagged;
                bar.phaselocked = phaselocked;
                bar.step_trail(dt_sec);
            }
            entry.boss_bar_tracks.retain(|k, v| active_keys.contains(k) && v.is_alive());
            let mut out: Vec<BossHealthBarView> = entry
                .boss_bar_tracks
                .values()
                .take(MAX_BOSS_HEALTH_BARS)
                .map(BossHealthBarView::sanitized)
                .collect();
            out.truncate(MAX_BOSS_HEALTH_BARS);
            entry.last_boss_bars = out.clone();
            out
        })
    }

    /// Recomputes Maya's 10-skill HUD buff strip (`HudBuffIconEntry`) from live skill ranks,
    /// active Phaselock state, kill-skill timers, and `CloudKillTracker` (`#1419`; `UNVERIFIED`).
    pub(super) fn collect_maya_skill_buff_strip(&mut self) -> Vec<HudBuffIconEntry> {
        if self.front_end_menu.selected_class != VaultHunterClass::Siren {
            self.with_wave17_state_mut(|entry| entry.last_skill_buffs.clear());
            return Vec::new();
        }
        let mods = self.live_skill_mods;
        let phaselock_active = self.phaselock_play.is_active()
            || self.skill_runtime.phase() == crate::skill_effects::ActionSkillPhase::Active;
        let kill_skill_rem = self.skill_runtime.kill_skill_remaining_sec();
        let kill_skill_frac = if kill_skill_rem.is_finite() && kill_skill_rem > 0.0 {
            (kill_skill_rem / crate::skill_effects::MAYA_KILL_SKILL_DURATION_SEC.max(0.1))
                .clamp(0.0, 1.0)
        } else {
            0.0
        };
        let phaselock_frac = if phaselock_active {
            let rem = self.skill_runtime.active_remaining_sec();
            let dur = self
                .live_skill_mods
                .phaselock_duration(crate::loadout::PHASELOCK_DURATION_SECONDS)
                .max(0.1);
            if rem.is_finite() && rem > 0.0 {
                (rem / dur).clamp(0.05, 1.0)
            } else {
                1.0
            }
        } else {
            0.0
        };
        let cloud_kill_frac = self.with_wave17_state_ref(|e| {
            e.and_then(|st| {
                st.cloud_kill_tracker
                    .active_clouds()
                    .iter()
                    .map(|c| c.remaining_sec / crate::skill_effects::CLOUD_KILL_WAVE17_DURATION_SEC)
                    .fold(None, |acc: Option<f32>, v| {
                        Some(acc.map_or(v, |prev| prev.max(v)))
                    })
            })
            .unwrap_or(0.0)
            .clamp(0.0, 1.0)
        });

        let mut buffs: Vec<HudBuffIconEntry> = Vec::new();
        let mut push_if = |kind: HudBuffSkillKind, rank: u8, frac: f32, stacks: u32| {
            if rank > 0 && frac > 0.0 && buffs.len() < MAX_HUD_BUFF_ICONS {
                buffs.push(HudBuffIconEntry::new(kind, frac, stacks, u32::from(rank)));
            }
        };
        // Phaselock-active skills
        push_if(
            HudBuffSkillKind::Wreck,
            mods.effective_rank(crate::skill_effects::MayaSkillId::Wreck),
            phaselock_frac,
            0,
        );
        push_if(
            HudBuffSkillKind::Elated,
            mods.effective_rank(crate::skill_effects::MayaSkillId::Elated),
            phaselock_frac,
            0,
        );
        push_if(
            HudBuffSkillKind::ChainReaction,
            mods.effective_rank(crate::skill_effects::MayaSkillId::ChainReaction),
            phaselock_frac,
            0,
        );
        // Kill skills (7 s timer)
        push_if(
            HudBuffSkillKind::Inertia,
            mods.effective_rank(crate::skill_effects::MayaSkillId::Inertia),
            kill_skill_frac,
            0,
        );
        push_if(
            HudBuffSkillKind::KineticReflection,
            mods.effective_rank(crate::skill_effects::MayaSkillId::KineticReflection),
            kill_skill_frac,
            0,
        );
        push_if(
            HudBuffSkillKind::LifeTap,
            mods.effective_rank(crate::skill_effects::MayaSkillId::LifeTap),
            kill_skill_frac,
            0,
        );
        push_if(
            HudBuffSkillKind::BlightPhoenix,
            mods.effective_rank(crate::skill_effects::MayaSkillId::BlightPhoenix),
            kill_skill_frac,
            0,
        );
        // Active Cloud Kill acid zone
        push_if(
            HudBuffSkillKind::CloudKill,
            mods.effective_rank(crate::skill_effects::MayaSkillId::CloudKill),
            cloud_kill_frac,
            self.with_wave17_state_ref(|e| {
                e.map_or(0, |st| st.cloud_kill_tracker.active_cloud_count() as u32)
            }),
        );
        // Always-on ranked passives (shown while in active combat or ranked when slots remain)
        if phaselock_active || kill_skill_frac > 0.0 {
            push_if(
                HudBuffSkillKind::Accelerate,
                mods.effective_rank(crate::skill_effects::MayaSkillId::Accelerate),
                1.0,
                0,
            );
            push_if(
                HudBuffSkillKind::Reaper,
                mods.effective_rank(crate::skill_effects::MayaSkillId::Reaper),
                1.0,
                0,
            );
        }
        buffs.sort_by_key(|b| b.skill.sort_order());
        buffs.truncate(MAX_HUD_BUFF_ICONS);
        self.with_wave17_state_mut(|entry| entry.last_skill_buffs = buffs.clone());
        buffs
    }

    // -----------------------------------------------------------------------------------------
    // #1403 + #1416 + #1420 Maya Phaselock Capstones + VFX + Audio
    // -----------------------------------------------------------------------------------------

    /// Returns a snapshot of Maya's active Phaselock capstone evaluation state (`#1403`; `UNVERIFIED`).
    pub fn maya_phaselock_capstone_state(&self) -> MayaPhaselockCapstoneState {
        self.with_wave17_state_ref(|e| {
            e.map_or_else(MayaPhaselockCapstoneState::default, |st| {
                st.capstone_state.clone()
            })
        })
    }

    /// Evaluates Wave 17 Maya Phaselock capstones (`Converge`, `Helios`, `Ruin`, `Thoughtlock`)
    /// at `center_pos` for `primary_target_id`, applying live enemy damage/pull/DoTs and emitting
    /// Wave 20 VFX + audio cues (`#1403`, `#1416`, `#1420`; `UNVERIFIED` host stand-in).
    pub(super) fn trigger_maya_phaselock_capstones_at(
        &mut self,
        primary_target_id: Option<u32>,
        center_pos: [f32; 3],
        is_immune_boss: bool,
        charmed: bool,
    ) {
        if !center_pos.iter().all(|c| c.is_finite()) {
            return;
        }
        let samples = self.collect_phaselock_detailed_samples();
        let mods = self.live_skill_mods;
        let player_level = self.player_level.clamp(1, 80) as u8;

        // Always spawn the Wave 20 Phaselock orb burst VFX at the cast center.
        self.push_wave17_vfx_event(Wave17VfxEvent::PhaselockOrb {
            origin: center_pos,
            scale: if is_immune_boss { 1.45 } else { 1.0 },
        });
        if is_immune_boss {
            self.with_wave17_state_mut(|entry| {
                entry.capstone_state.boss_blast_count =
                    entry.capstone_state.boss_blast_count.saturating_add(1);
            });
        }

        // 1. Converge singularity pull + stagger + shock damage.
        let converge = eval_converge_stagger_pull(
            &mods,
            primary_target_id,
            center_pos,
            player_level,
            &samples,
        );
        if let Some(ref cv) = converge {
            self.push_wave17_vfx_event(Wave17VfxEvent::ConvergeSingularity {
                origin: cv.center,
                radius_uu: cv.radius_uu,
            });
            self.push_audio_cue(PlayAudioCue::PhaselockConvergePull);
            self.push_wave14_spatial_audio_cue(
                PlayAudioCue::PhaselockConvergePull,
                cv.center,
                1_800.0,
            );
            for tgt in &cv.targets {
                if (tgt.target_id & super::SKILL_RANGE_TARGET_ID_BIT) == 0 {
                    let eid = u64::from(tgt.target_id);
                    if let Some(director) = self.world_encounters.as_mut() {
                        let _ = director.trigger_hit_flinch(
                            eid,
                            [
                                f64::from(tgt.pull_velocity_uu_s[0]),
                                f64::from(tgt.pull_velocity_uu_s[1]),
                            ],
                            220.0 * f64::from(tgt.stagger_impulse.clamp(0.1, 1.0)),
                            0.45,
                        );
                    }
                    if tgt.damage.is_finite() && tgt.damage > 0.0 {
                        let _ = self.damage_world_enemy(
                            eid,
                            tgt.damage,
                            Some(ElementalDotKind::Shock),
                            false,
                            0.0,
                            0.0,
                            None,
                        );
                    }
                }
            }
        }

        // 2. Helios fiery explosion + Burn DoT.
        let helios = eval_helios_detonation(&mods, center_pos, player_level, &samples);
        if let Some(ref hl) = helios {
            self.push_wave17_vfx_event(Wave17VfxEvent::HeliosFireball {
                origin: hl.center,
                scale: 1.0 + 0.12 * f32::from(hl.effective_rank.saturating_sub(1)),
            });
            for hit in &hl.hits {
                if (hit.target_id & super::SKILL_RANGE_TARGET_ID_BIT) == 0 {
                    let _ = self.damage_world_enemy(
                        u64::from(hit.target_id),
                        hl.blast_damage * hit.falloff_scale.clamp(0.0, 1.0),
                        Some(ElementalDotKind::Fire),
                        false,
                        hl.burn_dps,
                        hl.burn_duration_sec,
                        None,
                    );
                }
            }
        }

        // 3. Ruin simultaneous Slag + Shock + Corrosive detonation.
        let ruin = eval_ruin_simultaneous_detonation(&mods, center_pos, player_level, &samples);
        if let Some(ref rn) = ruin {
            self.push_wave17_vfx_event(Wave17VfxEvent::RuinTriElement {
                origin: rn.center,
                scale: 1.15,
            });
            self.push_audio_cue(PlayAudioCue::PhaselockRuinBurst);
            self.push_wave14_spatial_audio_cue(
                PlayAudioCue::PhaselockRuinBurst,
                rn.center,
                2_000.0,
            );
            for hit in &rn.hits {
                if (hit.target_id & super::SKILL_RANGE_TARGET_ID_BIT) == 0 {
                    for app in rn.applications() {
                        let dot_kind = match app.element {
                            crate::weapon_firing_data::DamageElement::Slag => ElementalDotKind::Slag,
                            crate::weapon_firing_data::DamageElement::Shock => ElementalDotKind::Shock,
                            crate::weapon_firing_data::DamageElement::Corrosive => {
                                ElementalDotKind::Corrosive
                            }
                            _ => ElementalDotKind::Fire,
                        };
                        let _ = self.damage_world_enemy(
                            u64::from(hit.target_id),
                            app.burst_damage * hit.falloff_scale.clamp(0.0, 1.0),
                            Some(dot_kind),
                            false,
                            app.status_dps,
                            app.status_duration_sec,
                            None,
                        );
                    }
                }
            }
        }

        // 4. Thoughtlock aggro redirection state.
        let thoughtlock = if charmed
            && let Some(pid) = primary_target_id
            && let Some(&primary_sample) = samples.iter().find(|s| s.id == pid)
        {
            eval_thoughtlock_aggro(&mods, primary_sample, &samples)
        } else {
            None
        };

        self.with_wave17_state_mut(|entry| {
            entry.sub_sequence_tracker.reset();
            entry.capstone_state.last_converge = converge;
            entry.capstone_state.last_helios = helios;
            entry.capstone_state.last_ruin = ruin;
            entry.capstone_state.active_thoughtlock = thoughtlock;
            entry.capstone_state.sub_sequence_chains_used = 0;
        });
    }

    /// Executes Maya's Wave 17 [`crate::skill_effects::ActionSkillRuntime::activate_phaselock_outcome`]
    /// directly (handling `ImmuneBossBlast`, `Thoughtlocked`, `Lifted`, `Whiffed`, `NotReady`) and
    /// triggering all capstones, VFX, and audio cues (`#1403`, `#1416`, `#1420`; `UNVERIFIED`).
    pub fn activate_maya_phaselock_wave17(&mut self) -> PhaselockOutcome {
        let level_u8 = self.player_level.clamp(1, 80) as u8;
        if !crate::skill_effects::is_maya_phaselock_unlocked_at_level(level_u8, 1) {
            let cue = self.active_action_skill_hud_cue();
            self.set_status_toast(cue.prompt_label);
            return PhaselockOutcome::NotReady;
        }
        self.sync_skill_runtime_profile();
        let player_pos = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            self.mover.location[2] as f32,
        ];
        let samples = self.collect_phaselock_detailed_samples();
        let outcome = self.skill_runtime.activate_phaselock_outcome(
            player_pos,
            &samples,
            Some(&self.live_skill_mods),
        );
        match &outcome {
            PhaselockOutcome::Lifted(plan) => {
                let target_pos = samples
                    .iter()
                    .find(|s| s.id == plan.target_id)
                    .map(|s| s.position)
                    .unwrap_or(player_pos);
                let motion = crate::skill_effects::evaluate_phaselock_orb_position(
                    target_pos,
                    0.0,
                    plan.hold_duration_sec,
                );
                self.phaselock_lift_anchor = Some((
                    plan.target_id,
                    target_pos,
                    0.0,
                    plan.hold_duration_sec.max(0.5),
                ));
                self.last_phaselock_orb_motion = Some(motion);
                if (plan.target_id & super::SKILL_RANGE_TARGET_ID_BIT) == 0
                    && let Some(director) = self.world_encounters.as_mut()
                {
                    let _ = director.apply_phaselock(
                        u64::from(plan.target_id),
                        plan.hold_duration_sec,
                        f64::from(crate::skill_effects::PHASELOCK_LIFT_HEIGHT_UU),
                    );
                }
                self.trigger_maya_phaselock_capstones_at(
                    Some(plan.target_id),
                    target_pos,
                    false,
                    false,
                );
                let mut stats = self.stats.borrow_mut();
                stats.phaselock_casts = stats.phaselock_casts.saturating_add(1);
            }
            PhaselockOutcome::Thoughtlocked { plan, .. } => {
                let target_pos = samples
                    .iter()
                    .find(|s| s.id == plan.target_id)
                    .map(|s| s.position)
                    .unwrap_or(player_pos);
                self.phaselock_lift_anchor = None;
                self.last_phaselock_orb_motion = None;
                self.set_status_toast("Thoughtlock!");
                self.trigger_maya_phaselock_capstones_at(
                    Some(plan.target_id),
                    target_pos,
                    false,
                    true,
                );
                let mut stats = self.stats.borrow_mut();
                stats.phaselock_casts = stats.phaselock_casts.saturating_add(1);
            }
            PhaselockOutcome::ImmuneBossBlast {
                plan,
                blast_damage,
                ..
            } => {
                let target_pos = samples
                    .iter()
                    .find(|s| s.id == plan.target_id)
                    .map(|s| s.position)
                    .unwrap_or(player_pos);
                self.phaselock_lift_anchor = None;
                self.last_phaselock_orb_motion = None;
                if blast_damage.is_finite()
                    && *blast_damage > 0.0
                    && (plan.target_id & super::SKILL_RANGE_TARGET_ID_BIT) == 0
                {
                    let _ = self.damage_world_enemy(
                        u64::from(plan.target_id),
                        *blast_damage,
                        None,
                        false,
                        0.0,
                        0.0,
                        None,
                    );
                }
                self.set_status_toast("Phaselock: Boss Blast!");
                self.trigger_maya_phaselock_capstones_at(
                    Some(plan.target_id),
                    target_pos,
                    true,
                    false,
                );
                let mut stats = self.stats.borrow_mut();
                stats.phaselock_casts = stats.phaselock_casts.saturating_add(1);
            }
            PhaselockOutcome::Whiffed { .. } => {
                self.phaselock_lift_anchor = None;
                self.last_phaselock_orb_motion = None;
                self.push_audio_cue(PlayAudioCue::PhaselockMiss);
            }
            PhaselockOutcome::NotReady => {}
        }
        outcome
    }

    /// Triggers Wave 17 `CloudKillTracker::on_gun_hit` + Wave 20 Cloud Kill VFX & audio (`#1403`,
    /// `#1416`, `#1420`; `UNVERIFIED` host stand-in).
    pub(super) fn trigger_wave17_cloud_kill_on_hit(&mut self, impact_pos: [f32; 3]) -> bool {
        if self.front_end_menu.selected_class != VaultHunterClass::Siren
            || self.live_skill_mods.cloud_kill_rank == 0
            || !impact_pos.iter().all(|c| c.is_finite())
        {
            return false;
        }
        let mods = self.live_skill_mods;
        let level = self.player_level.clamp(1, 80) as u8;
        let spawned = self.with_wave17_state_mut(|entry| {
            let ok = entry.cloud_kill_tracker.on_gun_hit(impact_pos, &mods, level);
            if ok {
                entry.capstone_state.active_cloud_kill_zones =
                    entry.cloud_kill_tracker.active_cloud_count();
                entry.push_vfx(Wave17VfxEvent::CloudKillAcid {
                    origin: impact_pos,
                    radius_uu: 180.0,
                });
            }
            ok
        });
        if spawned {
            self.push_audio_cue(PlayAudioCue::CloudKillAcid);
            self.push_wave14_spatial_audio_cue(PlayAudioCue::CloudKillAcid, impact_pos, 1_400.0);
        }
        spawned
    }

    /// Steps active `CloudKillTracker` acid zones and applies corrosive DoT ticks to enemies inside
    /// (`#1403`; `UNVERIFIED`).
    pub(super) fn step_wave17_cloud_kill(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        let has_clouds_or_cd = self.with_wave17_state_ref(|e| {
            e.is_some_and(|st| {
                st.cloud_kill_tracker.active_cloud_count() > 0
                    || st.cloud_kill_tracker.cooldown_remaining_sec() > 0.0
            })
        });
        if !has_clouds_or_cd {
            return;
        }
        let samples = self.collect_phaselock_detailed_samples();
        let bursts = self.with_wave17_state_mut(|entry| {
            let evs = entry.cloud_kill_tracker.tick(dt_sec, &samples);
            entry.capstone_state.active_cloud_kill_zones =
                entry.cloud_kill_tracker.active_cloud_count();
            evs
        });
        for burst in bursts {
            let burst_dmg: f32 = burst
                .applications
                .iter()
                .map(|a| a.burst_damage)
                .filter(|d| d.is_finite() && *d > 0.0)
                .sum();
            if !burst_dmg.is_finite() || burst_dmg <= 0.0 {
                continue;
            }
            for hit in &burst.hits {
                if (hit.target_id & super::SKILL_RANGE_TARGET_ID_BIT) != 0 {
                    continue;
                }
                let _ = self.damage_world_enemy(
                    u64::from(hit.target_id),
                    burst_dmg * hit.falloff_scale.clamp(0.0, 1.0),
                    Some(ElementalDotKind::Corrosive),
                    false,
                    0.0,
                    0.0,
                    None,
                );
            }
        }
    }

    /// Evaluates Wave 17 `Sweet Release` healing orbs + `Sub-Sequence` chain-seek when a
    /// Phaselocked enemy dies (`#1403`, `#1416`, `#1420`; `UNVERIFIED` host stand-in).
    pub(super) fn on_wave17_phaselocked_enemy_killed(
        &mut self,
        dead_entity_id: u64,
        dead_pos: [f32; 3],
    ) {
        if self.front_end_menu.selected_class != VaultHunterClass::Siren
            || !dead_pos.iter().all(|c| c.is_finite())
        {
            return;
        }
        let mods = self.live_skill_mods;
        let player_pos = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            self.mover.location[2] as f32,
        ];

        // 1. Sweet Release homing heal orbs.
        if let Some(burst) = eval_sweet_release_homing_orbs(
            &mods,
            dead_pos,
            player_pos,
            self.host_health,
            self.host_max_health,
        ) {
            if burst.effective_heal.is_finite() && burst.effective_heal > 0.0 {
                self.heal_host_player(burst.effective_heal);
            }
            self.push_audio_cue(PlayAudioCue::SweetReleaseHealOrb);
            self.push_wave14_spatial_audio_cue(
                PlayAudioCue::SweetReleaseHealOrb,
                dead_pos,
                1_400.0,
            );
            self.with_wave17_state_mut(|entry| {
                entry.push_vfx(Wave17VfxEvent::SweetReleaseOrb {
                    origin: dead_pos,
                    target_hint: Some(player_pos),
                });
                entry.capstone_state.last_sweet_release = Some(burst);
            });
        }

        // 2. Sub-Sequence chain-seek onto nearest living target within 1200 uu.
        let rem_dur = self.skill_runtime.active_remaining_sec();
        let effective_rem = if rem_dur.is_finite() && rem_dur > 0.05 {
            rem_dur
        } else {
            self.phaselock_lift_anchor
                .map_or(0.0, |(_, _, elapsed, dur)| (dur - elapsed).max(0.0))
        };
        if mods.sub_sequence_rank > 0 && effective_rem > 0.05 {
            let samples = self.collect_phaselock_detailed_samples();
            let roll = ow_core::rand::frand_f32(self.loadout_rng.engine_seeded()).clamp(0.0, 1.0);
            let dead_masked = (dead_entity_id as u32) & !super::SKILL_RANGE_TARGET_ID_BIT;
            let chain_opt = self.with_wave17_state_mut(|entry| {
                let res = entry.sub_sequence_tracker.try_chain_seek(
                    &mods,
                    dead_masked,
                    dead_pos,
                    effective_rem,
                    roll,
                    &samples,
                );
                if let Some(ref ch) = res {
                    entry.capstone_state.last_sub_sequence_target_id = Some(ch.next_target_id);
                    entry.capstone_state.sub_sequence_chains_used =
                        entry.sub_sequence_tracker.chains_used();
                }
                res
            });
            if let Some(chain) = chain_opt {
                if (chain.next_target_id & super::SKILL_RANGE_TARGET_ID_BIT) == 0
                    && let Some(director) = self.world_encounters.as_mut()
                {
                    let _ = director.apply_phaselock(
                        u64::from(chain.next_target_id),
                        chain.transferred_duration_sec,
                        f64::from(crate::skill_effects::PHASELOCK_LIFT_HEIGHT_UU),
                    );
                }
                if let Some(next_pos) = samples
                    .iter()
                    .find(|s| s.id == chain.next_target_id)
                    .map(|s| s.position)
                {
                    self.phaselock_lift_anchor = Some((
                        chain.next_target_id,
                        next_pos,
                        0.0,
                        chain.transferred_duration_sec.max(0.5),
                    ));
                    self.push_wave17_vfx_event(Wave17VfxEvent::PhaselockOrb {
                        origin: next_pos,
                        scale: 1.05,
                    });
                }
            }
        }
    }

    /// Evaluates Wave 17 `skills_movie` rank badge & Phaselock preview HTML (`#1403`; `UNVERIFIED`).
    pub fn maya_skills_ui_rank_badge(
        &self,
        rank: u8,
        bonus: u8,
        max_rank: u8,
    ) -> crate::skills_movie::SkillRankBadgeDisplay {
        crate::skills_movie::evaluate_rank_badge(rank, bonus, max_rank)
    }

    /// Formats Maya's live Phaselock duration/cooldown/capstone preview HTML (`#1403`; `UNVERIFIED`).
    pub fn maya_phaselock_preview_html(&self) -> String {
        let tree = crate::inventory_movie::MayaSkillTreeState::new_maya_fallback(
            self.player_level.clamp(1, 80),
        );
        crate::skills_movie::format_phaselock_preview_html(&tree)
    }

    // -----------------------------------------------------------------------------------------
    // #1397 + #1416 + #1420 Elemental Barrels + Hazard Pools + Destructible Piles
    // -----------------------------------------------------------------------------------------

    /// Spawns a live elemental barrel into `BarrelFieldState` (`#1397`; `UNVERIFIED`).
    pub fn spawn_elemental_barrel(
        &mut self,
        kind: ElementalBarrelKind,
        pos: [f32; 3],
    ) -> Option<u64> {
        self.with_wave17_state_mut(|entry| entry.barrel_field.spawn_barrel(kind, pos))
    }

    /// Applies weapon/melee hit damage to a live elemental barrel, triggering leak hiss VFX/SFX
    /// or immediate detonation + chain reactions + residual hazard pool (`#1397`, `#1416`, `#1420`;
    /// `UNVERIFIED`).
    pub fn hit_elemental_barrel(
        &mut self,
        barrel_id: u64,
        damage: f32,
        is_crit: bool,
    ) -> Vec<BarrelBlastDescriptor> {
        let was_intact = self.with_wave17_state_ref(|e| {
            e.and_then(|st| st.barrel_field.get(barrel_id))
                .is_some_and(|b| b.state.is_intact())
        });
        let (blasts, leak_info) = self.with_wave17_state_mut(|entry| {
            let blasts = entry.barrel_field.apply_hit(barrel_id, damage, is_crit);
            let leak = if was_intact && blasts.is_empty() {
                entry
                    .barrel_field
                    .get(barrel_id)
                    .filter(|b| b.state.is_leaking())
                    .map(|b| (b.pos, b.kind.vfx_element()))
            } else {
                None
            };
            (blasts, leak)
        });
        if let Some((pos, elem)) = leak_info {
            self.push_audio_cue(PlayAudioCue::BarrelLeakHiss);
            self.push_wave14_spatial_audio_cue(PlayAudioCue::BarrelLeakHiss, pos, 1_400.0);
            self.push_wave17_vfx_event(Wave17VfxEvent::BarrelLeakJet {
                origin: [pos[0], pos[1], pos[2] + 36.0],
                dir: [0.0, 0.0, 1.0],
                element: elem,
            });
        }
        self.resolve_barrel_blasts(&blasts);
        blasts
    }

    /// Applies barrel blast damage, knockback, VFX, spatial audio, camera trauma, and residual
    /// floor hazard pool spawns for every [`BarrelBlastDescriptor`] (`#1397`, `#1416`, `#1420`).
    fn resolve_barrel_blasts(&mut self, blasts: &[BarrelBlastDescriptor]) {
        for blast in blasts {
            if !blast.pos.iter().all(|c| c.is_finite()) {
                continue;
            }
            let vfx_elem = blast.kind.vfx_element();
            self.push_audio_cue(PlayAudioCue::BarrelDetonateElemental);
            self.push_wave14_spatial_audio_cue(
                PlayAudioCue::BarrelDetonateElemental,
                blast.pos,
                2_400.0,
            );
            self.push_wave17_vfx_event(Wave17VfxEvent::BarrelDetonation {
                origin: blast.pos,
                radius_uu: blast.radius_uu,
                element: vfx_elem,
            });
            // Spawn residual elemental hazard pool on the floor for elemental barrels.
            if blast.kind.spawns_hazard_pool() {
                let origin_v3 = [
                    f64::from(blast.pos[0]),
                    f64::from(blast.pos[1]),
                    f64::from(blast.pos[2]),
                ];
                let dmg_elem = blast.kind.damage_element();
                let bid = blast.barrel_id;
                self.with_wave17_state_mut(|entry| {
                    let _ = entry
                        .hazard_field
                        .spawn_from_element(dmg_elem, origin_v3, Some(bid));
                });
            }
            // Camera trauma scaled by player distance.
            let dx_p = f64::from(blast.pos[0]) - self.mover.location[0];
            let dy_p = f64::from(blast.pos[1]) - self.mover.location[1];
            let dz_p = f64::from(blast.pos[2]) - self.mover.location[2];
            let d2_p = dx_p * dx_p + dy_p * dy_p + dz_p * dz_p;
            if d2_p.is_finite() {
                let dist_p = sqrt_f64(d2_p) as f32;
                self.add_wave14_explosion_trauma(dist_p, blast.radius_uu.max(200.0), 0.72);
            }
            // Damage nearby world enemies inside blast radius.
            let world_dot = match blast.kind {
                ElementalBarrelKind::Incendiary => Some(ElementalDotKind::Fire),
                ElementalBarrelKind::Shock => Some(ElementalDotKind::Shock),
                ElementalBarrelKind::Corrosive => Some(ElementalDotKind::Corrosive),
                ElementalBarrelKind::Slag => Some(ElementalDotKind::Slag),
                ElementalBarrelKind::Explosive => None,
            };
            let enemy_targets: Vec<(u64, [f32; 3], f32)> = self
                .world_encounters
                .as_ref()
                .map(|d| {
                    d.enemies()
                        .iter()
                        .filter_map(|(&id, e)| {
                            if !e.is_alive() || !e.location.iter().all(|c| c.is_finite()) {
                                return None;
                            }
                            let ep = [e.location[0] as f32, e.location[1] as f32, e.location[2] as f32];
                            let dx = f64::from(ep[0] - blast.pos[0]);
                            let dy = f64::from(ep[1] - blast.pos[1]);
                            let dz = f64::from(ep[2] - blast.pos[2]);
                            let d2 = dx * dx + dy * dy + dz * dz;
                            if !d2.is_finite() {
                                return None;
                            }
                            let dist = sqrt_f64(d2) as f32;
                            (dist <= blast.radius_uu).then_some((id, ep, dist))
                        })
                        .collect()
                })
                .unwrap_or_default();
            for (eid, ep, dist) in enemy_targets {
                let dmg = blast.damage_at_distance(dist);
                if dmg.is_finite() && dmg > 0.0 {
                    let _ = self.damage_world_enemy_from_origin(
                        eid,
                        dmg,
                        world_dot,
                        false,
                        dmg * 0.25,
                        4.0,
                        Some([f64::from(ep[0]), f64::from(ep[1]), f64::from(ep[2])]),
                        [
                            f64::from(blast.pos[0]),
                            f64::from(blast.pos[1]),
                            f64::from(blast.pos[2]),
                        ],
                        true,
                    );
                }
            }
        }
    }

    /// Spawns a live destructible pile (Bullymong / Ice / Skag pile) (`#1397`; `UNVERIFIED`).
    pub fn spawn_destructible_pile(
        &mut self,
        kind: DestructiblePileKind,
        pos: [f32; 3],
        seed: u64,
    ) -> Option<u64> {
        self.with_wave17_state_mut(|entry| entry.pile_state.spawn_pile(kind, pos, seed))
    }

    /// Smashes a live destructible pile via Interact/Melee/WeaponHit, spawning live
    /// [`LootWorldState`] pickups, Wave 20 debris VFX, and [`PlayAudioCue::PileSmash`]
    /// (`#1397`, `#1416`, `#1420`; `UNVERIFIED`).
    pub fn smash_destructible_pile(
        &mut self,
        pile_id: u64,
        source: PileSmashSource,
    ) -> Vec<PileLootPopDescriptor> {
        let pile_info = self.with_wave17_state_ref(|e| {
            e.and_then(|st| st.pile_state.get(pile_id))
                .map(|p| (p.kind, p.pos))
        });
        let drops = self.with_wave17_state_mut(|entry| entry.pile_state.smash(pile_id, source));
        if !drops.is_empty()
            && let Some((kind, pos)) = pile_info
        {
            self.push_audio_cue(PlayAudioCue::PileSmash);
            self.push_wave14_spatial_audio_cue(PlayAudioCue::PileSmash, pos, 1_400.0);
            self.push_wave17_vfx_event(Wave17VfxEvent::PileSmashDebris {
                origin: pos,
                pile_kind_idx: pile_kind_to_vfx_idx(kind),
            });
            for pop in &drops {
                if !pop.origin.iter().all(|c| c.is_finite()) {
                    continue;
                }
                let pickup_kind = match pop.kind {
                    PileLootDropKind::AmmoPack { family, amount } => LootPickupKind::Ammo {
                        family,
                        amount: i32::from(amount).max(1),
                    },
                    PileLootDropKind::CashStack { amount } => LootPickupKind::Cash {
                        amount: amount.max(1),
                    },
                    PileLootDropKind::HealthVial { amount } => LootPickupKind::Health {
                        amount: if amount.is_finite() && amount > 0.0 {
                            amount
                        } else {
                            25.0
                        },
                    },
                    PileLootDropKind::EridiumShard { amount } => LootPickupKind::Eridium {
                        amount: u32::from(amount).max(1),
                    },
                };
                let _ = self.loot.spawn_pickup(pop.origin, pickup_kind, None);
            }
        }
        drops
    }

    /// Diagnostic counts `(intact_barrels, leaking_barrels, active_hazard_pools, intact_piles)`
    /// (`#1397`; `UNVERIFIED`).
    pub fn wave17_destructible_counts(&self) -> (usize, usize, usize, usize) {
        self.with_wave17_state_ref(|e| {
            e.map_or((0, 0, 0, 0), |st| {
                (
                    st.barrel_field.intact_count(),
                    st.barrel_field.leaking_count(),
                    st.hazard_field.active_count(),
                    st.pile_state.intact_count(),
                )
            })
        })
    }

    // -----------------------------------------------------------------------------------------
    // #1389 Nomad Door-Shield + Suicide Psycho Live-Grenade Drop + Badass Elemental Auras
    // -----------------------------------------------------------------------------------------

    /// Processes Wave 16 Suicide Psycho detonations, armed fuse VFX/beeps, and Badass enemy
    /// spawn horns emitted during [`crate::ai::WorldEncounterDirector::step_with_collision`]
    /// (`#1389`, `#1416`, `#1420`; `UNVERIFIED` host stand-in).
    pub(super) fn process_wave16_ai_events(
        &mut self,
        suicide_detonations: Vec<SuicideDetonationEvent>,
    ) {
        let mut newly_armed_psychos: Vec<(u64, [f32; 3])> = Vec::new();
        let mut newly_badass_enemies: Vec<(u64, [f32; 3])> = Vec::new();
        if let Some(director) = self.world_encounters.as_ref() {
            for (&entity_id, enemy) in director.enemies() {
                if !enemy.is_alive() || !enemy.location.iter().all(|c| c.is_finite()) {
                    continue;
                }
                let pos = [
                    enemy.location[0] as f32,
                    enemy.location[1] as f32,
                    enemy.location[2] as f32,
                ];
                if enemy.is_suicide_fuse_armed() {
                    newly_armed_psychos.push((entity_id, pos));
                }
                if enemy.badass_modifier.is_some() {
                    newly_badass_enemies.push((entity_id, pos));
                }
            }
        }

        let (emit_beeps, emit_horns) = self.with_wave17_state_mut(|entry| {
            let mut beeps = Vec::new();
            for (eid, pos) in newly_armed_psychos {
                if !entry.armed_suicide_psycho_ids.contains(&eid) {
                    if entry.armed_suicide_psycho_ids.len() >= MAX_TRACKED_ELITE_IDS
                        && let Some(&oldest) = entry.armed_suicide_psycho_ids.iter().next()
                    {
                        entry.armed_suicide_psycho_ids.remove(&oldest);
                    }
                    entry.armed_suicide_psycho_ids.insert(eid);
                    beeps.push(pos);
                    entry.push_vfx(Wave17VfxEvent::SuicidePsychoFuse {
                        origin: [pos[0], pos[1], pos[2] + 54.0],
                    });
                }
            }
            let mut horns = Vec::new();
            for (eid, pos) in newly_badass_enemies {
                if !entry.announced_badass_ids.contains(&eid) {
                    if entry.announced_badass_ids.len() >= MAX_TRACKED_ELITE_IDS
                        && let Some(&oldest) = entry.announced_badass_ids.iter().next()
                    {
                        entry.announced_badass_ids.remove(&oldest);
                    }
                    entry.announced_badass_ids.insert(eid);
                    horns.push(pos);
                }
            }
            if !suicide_detonations.is_empty() {
                entry.last_suicide_detonations = suicide_detonations.clone();
            }
            (beeps, horns)
        });

        for pos in emit_beeps {
            self.push_audio_cue(PlayAudioCue::SuicidePsychoBeep);
            self.push_wave14_spatial_audio_cue(PlayAudioCue::SuicidePsychoBeep, pos, 1_600.0);
        }
        for pos in emit_horns {
            self.push_audio_cue(PlayAudioCue::BadassEnemySpawnHorn);
            self.push_wave14_spatial_audio_cue(PlayAudioCue::BadassEnemySpawnHorn, pos, 2_600.0);
        }

        for det in suicide_detonations {
            if !det.origin_uu.iter().all(|c| c.is_finite()) {
                continue;
            }
            let vfx_elem = match det.element {
                Some(ElementalDotKind::Fire) => VfxElement::Fire,
                Some(ElementalDotKind::Shock) => VfxElement::Shock,
                Some(ElementalDotKind::Corrosive) => VfxElement::Corrosive,
                Some(ElementalDotKind::Slag) => VfxElement::Slag,
                None => VfxElement::Explosive,
            };
            self.push_audio_cue(PlayAudioCue::BarrelDetonateElemental);
            self.push_wave14_spatial_audio_cue(
                PlayAudioCue::BarrelDetonateElemental,
                det.origin_uu,
                2_400.0,
            );
            self.push_wave17_vfx_event(Wave17VfxEvent::BarrelDetonation {
                origin: det.origin_uu,
                radius_uu: det.blast_radius_uu,
                element: vfx_elem,
            });
            if det.player_hit && det.damage.is_finite() && det.damage > 0.0 {
                self.apply_incoming_ai_enemy_damage(
                    det.damage,
                    [
                        f64::from(det.origin_uu[0]),
                        f64::from(det.origin_uu[1]),
                        f64::from(det.origin_uu[2]),
                    ],
                    "suicide_psycho",
                    "suicide_detonation",
                    false,
                );
            }
        }
    }

    /// Applies a [`BadassModifier`] directly onto a live `world_encounters` enemy and arms its
    /// elemental aura & spawn horn (`#1389`; `UNVERIFIED`).
    pub fn apply_badass_modifier_live(&mut self, entity_id: u64, modifier: BadassModifier) -> bool {
        let Some(director) = self.world_encounters.as_mut() else {
            return false;
        };
        let applied = director.apply_badass_modifier(entity_id, modifier);
        if applied {
            if let Some(pos) = director.enemy(entity_id).map(|e| {
                [
                    e.location[0] as f32,
                    e.location[1] as f32,
                    e.location[2] as f32,
                ]
            }) {
                self.with_wave17_state_mut(|entry| {
                    entry.announced_badass_ids.insert(entity_id);
                });
                self.push_audio_cue(PlayAudioCue::BadassEnemySpawnHorn);
                self.push_wave14_spatial_audio_cue(
                    PlayAudioCue::BadassEnemySpawnHorn,
                    pos,
                    2_600.0,
                );
            }
        }
        applied
    }

    /// Returns the most recent Suicide Psycho detonation events processed (`#1389`; `UNVERIFIED`).
    pub fn last_suicide_psycho_detonations(&self) -> Vec<SuicideDetonationEvent> {
        self.with_wave17_state_ref(|e| {
            e.map_or_else(Vec::new, |st| st.last_suicide_detonations.clone())
        })
    }

    // -----------------------------------------------------------------------------------------
    // #1414 8-Manufacturer Weapon Quirks
    // -----------------------------------------------------------------------------------------

    /// Inspects the active weapon's live Wave 19B manufacturer quirks (Jakobs crit bonus,
    /// Maliwan elemental splash bonus, Torgue accelerating gyrojet, Tediore throw, Dahl ADS
    /// burst, Hyperion reverse recoil, Vladof spin-up, Bandit large mag; `#1414`, `UNVERIFIED`).
    pub fn active_weapon_manufacturer_quirks(&self) -> ActiveWeaponQuirkSummary {
        let mfr_name = self
            .loadout
            .as_ref()
            .and_then(PlayLoadout::active_slot)
            .map(|s| s.manufacturer.clone())
            .unwrap_or_default();
        let profile = self.gun.effective_firing_profile();
        let family = self.active_weapon_family();
        let lower = mfr_name.to_ascii_lowercase();
        let dahl_burst = if lower.contains("dahl") {
            if family == WeaponFamily::Smg {
                crate::weapon_firing_data::DEFAULT_DAHL_SMG_ADS_BURST_COUNT
            } else {
                crate::weapon_firing_data::DEFAULT_DAHL_ADS_BURST_COUNT
            }
        } else {
            0
        };
        ActiveWeaponQuirkSummary {
            manufacturer: mfr_name,
            crit_bonus_mult: self.gun.manufacturer_crit_bonus_mult(),
            maliwan_splash_scale: self.gun.manufacturer_elemental_splash_bonus_scale(),
            torgue_gyrojet: self.gun.torgue_gyrojet_descriptor(),
            dahl_ads_burst_count: dahl_burst,
            tediore_throw_ready: profile.quirks.tediore_reload_throw.enabled
                || lower.contains("tediore"),
            hyperion_reverse_recoil: lower.contains("hyperion"),
            vladof_spin_up: profile.spin_up.spin_up_duration > 0.0 || lower.contains("vladof"),
            bandit_extended_mag: lower.contains("bandit") || lower.contains("scav"),
        }
    }

    // -----------------------------------------------------------------------------------------
    // #1402 Quick-Change Station
    // -----------------------------------------------------------------------------------------

    /// Opens a live [`QuickChangeSession`] seeded from the player's current cash, skill points,
    /// and `profile.owpf` unlocked cosmetics (`#1402`, `#1392`; `UNVERIFIED` host stand-in).
    pub fn open_quick_change_station(&mut self, station_name: &str) {
        let mut session = QuickChangeSession::synthetic_default(station_name);
        session.cash = self.player_money;
        let spent: u32 = self
            .saved_skill_allocations
            .iter()
            .map(|a| u32::from(a.grade))
            .sum();
        session.spent_skill_points = spent;
        session.available_skill_points = self.saved_skill_points_unspent;
        self.with_wave17_state_mut(|entry| {
            if !entry.profile.unlocked_cosmetics.is_empty() {
                let unlocked: BTreeSet<String> =
                    entry.profile.unlocked_cosmetics.iter().cloned().collect();
                session.set_unlocked_cosmetics(Some(unlocked.clone()), Some(unlocked));
            }
            entry.quick_change = Some(session);
        });
        self.push_audio_cue(PlayAudioCue::QuickChangeChime);
        self.set_status_toast(format!("QUICK-CHANGE: {station_name}"));
    }

    /// Returns `true` when a live [`QuickChangeSession`] is currently open (`#1402`).
    pub fn is_quick_change_open(&self) -> bool {
        self.with_wave17_state_ref(|e| e.is_some_and(|st| st.quick_change.is_some()))
    }

    /// Selects a tab on the open [`QuickChangeSession`] (`#1402`).
    pub fn quick_change_set_tab(&mut self, tab: QuickChangeTab) -> bool {
        self.with_wave17_state_mut(|entry| {
            let Some(qc) = entry.quick_change.as_mut() else {
                return false;
            };
            qc.set_tab(tab);
            true
        })
    }

    /// Cycles the previewed head or skin on the open [`QuickChangeSession`] (`#1402`).
    pub fn quick_change_cycle_head(&mut self, delta: i32) -> bool {
        self.with_wave17_state_mut(|entry| {
            entry
                .quick_change
                .as_mut()
                .is_some_and(|qc| qc.cycle_head(delta))
        })
    }

    /// Cycles the previewed skin on the open [`QuickChangeSession`] (`#1402`).
    pub fn quick_change_cycle_skin(&mut self, delta: i32) -> bool {
        self.with_wave17_state_mut(|entry| {
            entry
                .quick_change
                .as_mut()
                .is_some_and(|qc| qc.cycle_skin(delta))
        })
    }

    /// Updates the draft character name on the open [`QuickChangeSession`] (`#1402`).
    pub fn quick_change_set_name(&mut self, raw: &str) -> bool {
        self.with_wave17_state_mut(|entry| {
            let Some(qc) = entry.quick_change.as_mut() else {
                return false;
            };
            qc.set_draft_name(raw);
            true
        })
    }

    /// Executes live Skill Respec inside the open [`QuickChangeSession`], deducting cash,
    /// refunding all spent skill points, recomputing Maya skill modifiers, and playing
    /// [`PlayAudioCue::SkillRespecWhoosh`] (`#1402`, `#1420`; `UNVERIFIED`).
    pub fn quick_change_execute_skill_respec(&mut self) -> Option<SkillRespecOutcome> {
        let outcome = self.with_wave17_state_mut(|entry| {
            let qc = entry.quick_change.as_mut()?;
            Some(qc.execute_skill_respec())
        })?;
        if outcome.applied {
            self.player_money = outcome.new_cash;
            self.saved_skill_allocations.clear();
            self.live_skill_mods = crate::skill_effects::LiveMayaSkillModifiers::default();
            self.saved_skill_points_unspent = outcome.new_available_points;
            self.sync_skill_runtime_profile();
            self.push_audio_cue(PlayAudioCue::SkillRespecWhoosh);
            self.set_status_toast(format!(
                "SKILLS RESPEC'D (+{} pts, -${})",
                outcome.refunded_points, outcome.cost
            ));
        } else {
            self.push_audio_cue(PlayAudioCue::VendorDenied);
        }
        Some(outcome)
    }

    /// Applies pending Quick-Change customizations, plays [`PlayAudioCue::QuickChangeChime`],
    /// and closes the station (`#1402`, `#1420`; `UNVERIFIED`).
    pub fn quick_change_apply(&mut self) -> Option<QuickChangeApplyResult> {
        let result = self.with_wave17_state_mut(|entry| {
            let mut qc = entry.quick_change.take()?;
            let res = qc.apply();
            Some(res)
        })?;
        self.push_audio_cue(PlayAudioCue::QuickChangeChime);
        self.set_status_toast(format!("QUICK-CHANGE APPLIED: {}", result.player_name));
        Some(result)
    }

    /// Cancels and reverts the open [`QuickChangeSession`] without mutating live state (`#1402`).
    pub fn quick_change_cancel(&mut self) -> bool {
        self.with_wave17_state_mut(|entry| {
            if let Some(mut qc) = entry.quick_change.take() {
                qc.cancel();
                true
            } else {
                false
            }
        })
    }

    // -----------------------------------------------------------------------------------------
    // #1399 Pause Graphics Toggles (`ssao`/`bloom`/`ink_outlines`/`shadow_quality`) & KeybindMap
    // -----------------------------------------------------------------------------------------

    /// Toggles SSAO on live `user_options`, updates pause options menu, and broadcasts to
    /// [`PlayDrawer`] (`#1399`; `UNVERIFIED`).
    pub fn toggle_pause_ssao(&mut self) -> bool {
        let mut opts = self.user_options;
        let _ = opts.toggle_ssao();
        self.apply_user_options(opts);
        self.user_options.ssao_enabled
    }

    /// Toggles Bloom on live `user_options`, updates pause options menu, and broadcasts to
    /// [`PlayDrawer`] (`#1399`; `UNVERIFIED`).
    pub fn toggle_pause_bloom(&mut self) -> bool {
        let mut opts = self.user_options;
        let _ = opts.toggle_bloom();
        self.apply_user_options(opts);
        self.user_options.bloom_enabled
    }

    /// Toggles Ink Outlines on live `user_options`, updates pause options menu, and broadcasts
    /// to [`PlayDrawer`] (`#1399`; `UNVERIFIED`).
    pub fn toggle_pause_ink_outlines(&mut self) -> bool {
        let mut opts = self.user_options;
        let _ = opts.toggle_ink_outlines();
        self.apply_user_options(opts);
        self.user_options.ink_outlines_enabled
    }

    /// Cycles Shadow Quality (`Off`/`Low`/`Medium`/`High`) on live `user_options` (`#1399`).
    pub fn cycle_pause_shadow_quality(&mut self, delta: i32) -> ShadowQualityPreset {
        let mut opts = self.user_options;
        let _ = opts.cycle_shadow_quality(delta);
        self.apply_user_options(opts);
        self.user_options.shadow_quality
    }

    /// Rebinds an action in live [`KeybindMap`] with automatic conflict-swap (`#1399`).
    pub fn rebind_pause_key(
        &mut self,
        action: KeybindAction,
        new_key: KeybindCode,
    ) -> KeybindRebindOutcome {
        let mut opts = self.user_options;
        let outcome = opts.rebind_key(action, new_key);
        self.apply_user_options(opts);
        outcome
    }

    /// Resets all 20 actions in live [`KeybindMap`] back to defaults (`#1399`).
    pub fn reset_pause_keybinds(&mut self) -> bool {
        let mut opts = self.user_options;
        let changed = opts.reset_keybinds();
        self.apply_user_options(opts);
        changed
    }

    /// Read-only access to the active live [`KeybindMap`] (`#1399`).
    pub fn active_keybinds(&self) -> &KeybindMap {
        &self.user_options.keybinds
    }

    // -----------------------------------------------------------------------------------------
    // #1404 Vendor 20:00 IOTD Countdown + Sell-All-Trash Preview + Refill-All-Ammo
    // -----------------------------------------------------------------------------------------

    /// Returns the live 20:00 Vendor Item of the Day countdown, formatted `MM:SS`, urgency tier,
    /// frame style, and restock count (`#1404`; `UNVERIFIED`).
    pub fn vendor_iotd_countdown_status(&self, featured_selected: bool) -> LiveVendorIotdStatus {
        self.with_wave17_state_ref(|e| {
            let cd = e.map_or_else(VendorIotdCountdown::new, |st| st.vendor_iotd);
            LiveVendorIotdStatus {
                remaining_secs: cd.remaining_secs(),
                formatted_mm_ss: cd.formatted_mm_ss(),
                urgency: cd.urgency_tier(),
                frame_style: cd.frame_style(featured_selected),
                restock_count: cd.restock_count(),
            }
        })
    }

    /// Sets the remaining seconds on the live Vendor IOTD countdown (for deterministic testing or
    /// save restore; `#1404`, `UNVERIFIED`).
    pub fn set_vendor_iotd_remaining_secs(&mut self, remaining_secs: f32) {
        self.with_wave17_state_mut(|entry| {
            entry.vendor_iotd = VendorIotdCountdown::with_remaining(remaining_secs);
        });
    }

    /// Computes live [`SellAllTrashPreview`] across backpack weapons & gear (strictly protecting
    /// Favorite & unmarked items; `#1404`, `UNVERIFIED`).
    pub fn vendor_sell_all_trash_preview(&self) -> SellAllTrashPreview {
        let candidates = self.inventory.backpack.iter().map(|item| {
            let is_trash = item.mark() == crate::inventory::ItemMark::Junk;
            let is_fav = item.mark() == crate::inventory::ItemMark::Favorite;
            let monetary_value = match item {
                crate::inventory::BackpackItem::Weapon { slot, .. } => {
                    crate::vendors::vendor_level_scaled_price_u32(60, slot.level.max(1)) as i32
                }
                crate::inventory::BackpackItem::Gear(gear) => gear.monetary_value.max(1),
            };
            let sell_price = crate::vendors::bl2_sell_price_for_value(monetary_value).max(1) as u32;
            SellTrashCandidate::new(is_trash, is_fav, sell_price)
        });
        SellAllTrashPreview::from_candidates(candidates)
    }

    /// Builds [`AmmoRefillPoolSpec`] entries from live player ammo reserves & grenade pool (`#1404`).
    fn build_live_ammo_refill_specs(&self) -> Vec<AmmoRefillPoolSpec> {
        let mut specs = Vec::with_capacity(7);
        for (idx, kind) in ALL_RESERVE_AMMO_KINDS.into_iter().enumerate() {
            let current = self.ammo_reserves.get(idx).copied().unwrap_or(0).max(0) as u32;
            let max = self.ammo_caps.get(idx).copied().unwrap_or(0).max(0) as u32;
            let (pack_rounds, pack_cost) = ammo_pack_size_and_cost(kind, self.player_level);
            specs.push(AmmoRefillPoolSpec::new(
                kind,
                max > 0,
                current,
                max,
                pack_rounds,
                pack_cost,
            ));
        }
        let (g_rounds, g_cost) = ammo_pack_size_and_cost(VendorAmmoKind::Grenade, self.player_level);
        specs.push(AmmoRefillPoolSpec::new(
            VendorAmmoKind::Grenade,
            self.grenade_max > 0,
            self.grenade_count,
            self.grenade_max,
            g_rounds,
            g_cost,
        ));
        specs
    }

    /// Computes the live [`AmmoRefillAllSummary`] across all unlocked ammo & grenade pools (`#1404`).
    pub fn vendor_ammo_refill_all_summary(&self) -> AmmoRefillAllSummary {
        let specs = self.build_live_ammo_refill_specs();
        AmmoRefillAllSummary::compute(&specs, self.player_money)
    }

    /// Executes live `"Refill All Ammo"` across all unlocked ammo & grenade pools up to player
    /// cash, crediting exact packs and emitting [`PlayAudioCue::VendorBuy`] / `VendorDenied`
    /// (`#1404`; `UNVERIFIED`).
    pub fn execute_vendor_refill_all_ammo(&mut self) -> LiveAmmoRefillOutcome {
        let specs = self.build_live_ammo_refill_specs();
        let summary = AmmoRefillAllSummary::compute(&specs, self.player_money);
        if summary.total_packs_needed == 0 {
            self.set_status_toast("All Ammo Full");
            return LiveAmmoRefillOutcome {
                packs_bought: 0,
                total_spent: 0,
                pools_refilled: 0,
                succeeded: false,
                toast: "All Ammo Full".to_string(),
            };
        }
        if summary.affordable_packs == 0 {
            self.push_audio_cue(PlayAudioCue::VendorDenied);
            self.set_status_toast("Insufficient Funds for Ammo Refill");
            return LiveAmmoRefillOutcome {
                packs_bought: 0,
                total_spent: 0,
                pools_refilled: 0,
                succeeded: false,
                toast: "Insufficient Funds for Ammo Refill".to_string(),
            };
        }

        let mut packs_bought = 0u32;
        let mut total_spent = 0u32;
        let mut pools_refilled = 0usize;
        for spec in &specs {
            let needed = spec.packs_needed();
            if needed == 0 {
                continue;
            }
            let affordable = if spec.pack_cost == 0 {
                needed
            } else {
                (self.player_money / spec.pack_cost).min(needed)
            };
            if affordable == 0 {
                continue;
            }
            let cost = affordable.saturating_mul(spec.pack_cost);
            self.player_money = self.player_money.saturating_sub(cost);
            total_spent = total_spent.saturating_add(cost);
            packs_bought = packs_bought.saturating_add(affordable);
            pools_refilled = pools_refilled.saturating_add(1);
            let add_rounds = affordable.saturating_mul(spec.rounds_per_pack.max(1));
            if let Some(idx) = ammo_kind_to_reserve_index(spec.kind) {
                if let Some(cur) = self.ammo_reserves.get_mut(idx) {
                    let cap = self.ammo_caps.get(idx).copied().unwrap_or(0).max(0);
                    let next = (*cur).max(0).saturating_add(add_rounds.min(i32::MAX as u32) as i32);
                    *cur = next.min(cap);
                }
            } else {
                self.grenade_count = self
                    .grenade_count
                    .saturating_add(add_rounds)
                    .min(self.grenade_max);
            }
        }
        let toast = format!(
            "Refilled {packs_bought} Ammo Pack(s) for ${}",
            crate::vendor_movie::format_u32_with_commas(total_spent)
        );
        self.push_audio_cue(PlayAudioCue::VendorBuy);
        self.set_status_toast(toast.clone());
        LiveAmmoRefillOutcome {
            packs_bought,
            total_spent,
            pools_refilled,
            succeeded: packs_bought > 0,
            toast,
        }
    }

    // -----------------------------------------------------------------------------------------
    // #1401 Fast Travel Zone Badges & Kiosk Animator
    // -----------------------------------------------------------------------------------------

    /// Computes Wave 18B [`FastTravelZoneBadge`]s (level range, biome tag, mission priority
    /// counts) for every destination in the live [`FastTravelMenuState`] (`#1401`; `UNVERIFIED`).
    pub fn fast_travel_zone_badges(&self) -> Vec<(String, FastTravelZoneBadge)> {
        self.fast_travel_menu
            .locations
            .iter()
            .map(|loc| {
                (
                    loc.display_name.clone(),
                    fast_travel_zone_badge_for_location(loc),
                )
            })
            .collect()
    }

    /// Returns the most recent live [`FastTravelKioskVisualOutput`] sampled by
    /// [`FastTravelKioskAnimator`] (`#1401`; `UNVERIFIED`).
    pub fn fast_travel_kiosk_visual_output(&self) -> FastTravelKioskVisualOutput {
        self.with_wave17_state_ref(|e| {
            e.map(|st| st.last_kiosk_output)
                .unwrap_or_else(|| FastTravelKioskAnimator::default().advance(0.0))
        })
    }

    /// Returns the current [`FastTravelKioskVisualState`] (`#1401`; `UNVERIFIED`).
    pub fn fast_travel_kiosk_visual_state(&self) -> FastTravelKioskVisualState {
        self.with_wave17_state_ref(|e| {
            e.map_or(FastTravelKioskVisualState::Idle, |st| {
                st.ft_kiosk_animator.state()
            })
        })
    }

    // -----------------------------------------------------------------------------------------
    // #1413 3D Inspect Presets, 8-Tier Rim Lights & Thumb Badges / Bounded LRU Guard
    // -----------------------------------------------------------------------------------------

    /// Selects a 3D Inspect camera focus preset (`FullWeapon`, `BarrelAndMuzzle`,
    /// `ScopeAndReceiver`, `GripAndStock`) with smooth transition (`#1413`; `UNVERIFIED`).
    pub fn select_inspect_preset(&mut self, preset: InspectFocusPreset) {
        self.with_wave17_state_mut(|entry| entry.inspect_rig.select_preset(preset));
    }

    /// Cycles the active 3D Inspect focus preset forward or backward (`#1413`).
    pub fn cycle_inspect_preset(&mut self, forward: bool) -> InspectFocusPreset {
        self.with_wave17_state_mut(|entry| {
            let next = if forward {
                entry.inspect_rig.active_preset().next()
            } else {
                entry.inspect_rig.active_preset().prev()
            };
            entry.inspect_rig.select_preset(next);
            next
        })
    }

    /// Resets 3D Inspect focus preset back to `FullWeapon` (`#1413`).
    pub fn reset_inspect_preset(&mut self) -> bool {
        self.with_wave17_state_mut(|entry| entry.inspect_rig.on_reset_key())
    }

    /// Registers a click timestamp in 3D Inspect mode, triggering double-click reset inside
    /// `INSPECT_DOUBLE_CLICK_RESET_WINDOW_SEC` (`0.35 s`; `#1413`).
    pub fn register_inspect_click(&mut self, now_sec: f64) -> bool {
        self.with_wave17_state_mut(|entry| entry.inspect_rig.register_click(now_sec))
    }

    /// Returns `(active_preset, view_params, is_transitioning)` for 3D Inspect (`#1413`).
    pub fn active_inspect_preset_view(
        &self,
    ) -> (InspectFocusPreset, crate::inventory_thumbs::InspectViewParams, bool) {
        self.with_wave17_state_ref(|e| match e {
            Some(st) => (
                st.inspect_rig.active_preset(),
                st.inspect_rig.view_params(),
                st.inspect_rig.is_transitioning(),
            ),
            None => {
                let rig = InspectPresetRig::new();
                (rig.active_preset(), rig.view_params(), rig.is_transitioning())
            }
        })
    }

    /// Computes the rarity-matched 3D Inspect [`InspectRimLight`] for `rarity_name` (or the
    /// active weapon's rarity when `None`; `#1413`, `UNVERIFIED`).
    pub fn active_inspect_rim_light(&self, rarity_override: Option<&str>) -> InspectRimLight {
        let rarity = rarity_override
            .map(str::to_string)
            .or_else(|| {
                self.loadout
                    .as_ref()
                    .and_then(PlayLoadout::active_slot)
                    .map(|s| s.rarity_name.clone())
            })
            .unwrap_or_else(|| "Common".to_string());
        inspect_rarity_rim_light(&rarity)
    }

    /// Resolves Wave 19B `(ThumbElementBadge, ThumbManufacturerBadge)` for a given element &
    /// manufacturer string (`#1413`).
    pub fn resolve_thumb_badges(
        element_name: &str,
        manufacturer_name: &str,
    ) -> (ThumbElementBadge, ThumbManufacturerBadge) {
        (
            ThumbElementBadge::from_name(element_name),
            ThumbManufacturerBadge::from_name(manufacturer_name),
        )
    }

    /// Admits a thumbnail key `(width x height)` into the live bounded LRU guard, returning
    /// `(resident_len, evictions)` (`#1413`; `UNVERIFIED`).
    pub fn record_thumb_cache_admission(
        &mut self,
        key: String,
        width: u32,
        height: u32,
    ) -> (usize, u64) {
        self.with_wave17_state_mut(|entry| {
            let _ = entry.thumb_cache_guard.insert_bytes(key, width, height);
            (
                entry.thumb_cache_guard.len(),
                entry.thumb_cache_guard.evictions(),
            )
        })
    }

    // -----------------------------------------------------------------------------------------
    // #1392 `profile.owpf` Cross-Character Profile (Golden Keys / Secret Stash / Badass Toggle)
    // -----------------------------------------------------------------------------------------

    /// Attaches a [`ow_save::PlayerProfile`] and synchronizes Golden Keys, Badass Rank toggle,
    /// and unlocked cosmetics into live `--play` state (`#1392`; `UNVERIFIED`).
    pub fn attach_player_profile(&mut self, mut profile: ow_save::PlayerProfile) {
        profile.normalize_for_load();
        let keys = u32::from(profile.golden_keys);
        let badass_enabled = profile.badass_bonuses_enabled;
        let badass_rank = profile.badass_rank;
        let stat_tenths = profile.badass_stat_bonus_tenths;
        self.with_wave17_state_mut(|entry| {
            entry.profile = profile;
        });
        self.set_golden_keys(keys);
        self.badass_rank.enabled = badass_enabled;
        if badass_rank > u64::from(self.badass_rank.rank) {
            self.badass_rank.rank = badass_rank.min(u64::from(u32::MAX)) as u32;
        }
        for (i, stat) in crate::loadout::BadassStat::ALL.iter().enumerate() {
            if i < stat_tenths.len() && stat_tenths[i] > 0 {
                *self.badass_rank.tokens_spent.get_pct_mut(*stat) =
                    ((stat_tenths[i] as f32) * 0.1).clamp(0.0, 500.0);
            }
        }
        self.recompute_equipped_gear_stats(false);
    }

    /// Returns a clone of the live [`ow_save::PlayerProfile`] synchronized with current Golden
    /// Keys & Badass toggle (`#1392`).
    pub fn player_profile_snapshot(&self) -> ow_save::PlayerProfile {
        let live_keys = self.golden_keys().min(u32::from(ow_save::MAX_GOLDEN_KEYS)) as u16;
        let badass_enabled = self.badass_rank.enabled;
        self.with_wave17_state_ref(|e| {
            let mut p = e
                .map(|st| st.profile.clone())
                .unwrap_or_else(ow_save::PlayerProfile::new);
            p.golden_keys = live_keys;
            p.badass_bonuses_enabled = badass_enabled;
            p
        })
    }

    /// Persists the live [`ow_save::PlayerProfile`] atomically to `path` (`profile.owpf`; `#1392`).
    pub fn save_player_profile_to_path(&self, path: &Path) -> Result<(), ow_save::SaveError> {
        let snap = self.player_profile_snapshot();
        ow_save::write_profile_file(path, &snap)
    }

    /// Loads [`ow_save::PlayerProfile`] from `path` (`profile.owpf`) and applies it live (`#1392`).
    pub fn load_player_profile_from_path(
        &mut self,
        path: &Path,
    ) -> Result<ow_save::PlayerProfile, ow_save::SaveError> {
        let loaded = ow_save::read_profile_file(path)?;
        self.attach_player_profile(loaded.clone());
        Ok(loaded)
    }

    /// Adds Golden Keys to `profile.owpf` and syncs Sanctuary's live Golden Chest balance (`#1392`).
    pub fn profile_add_golden_keys(&mut self, delta: u16) -> u16 {
        let live_keys = self.golden_keys().min(u32::from(ow_save::MAX_GOLDEN_KEYS)) as u16;
        let next = self.with_wave17_state_mut(|entry| {
            entry.profile.golden_keys = live_keys;
            entry.profile.add_golden_keys(delta)
        });
        self.set_golden_keys(u32::from(next));
        next
    }

    /// Spends one Golden Key from `profile.owpf` and syncs Sanctuary's Golden Chest (`#1392`).
    pub fn profile_spend_golden_key(&mut self) -> bool {
        let live_keys = self.golden_keys().min(u32::from(ow_save::MAX_GOLDEN_KEYS)) as u16;
        let (spent, next) = self.with_wave17_state_mut(|entry| {
            entry.profile.golden_keys = live_keys;
            let ok = entry.profile.spend_golden_key();
            (ok, entry.profile.golden_keys)
        });
        self.set_golden_keys(u32::from(next));
        spent
    }

    /// Deposits an item into the cross-character 4-slot Secret Stash in `profile.owpf` (`#1392`).
    pub fn profile_deposit_secret_stash(
        &mut self,
        item: ow_save::model::HostStoredItem,
    ) -> Result<(), ow_save::SaveError> {
        self.with_wave17_state_mut(|entry| entry.profile.deposit_stash_item(item))
    }

    /// Withdraws an item from the cross-character Secret Stash in `profile.owpf` (`#1392`).
    pub fn profile_withdraw_secret_stash(
        &mut self,
        index: usize,
    ) -> Option<ow_save::model::HostStoredItem> {
        self.with_wave17_state_mut(|entry| entry.profile.withdraw_stash_item(index))
    }

    /// Toggles Badass Rank bonuses in `profile.owpf`, updates live `self.badass_rank.enabled`,
    /// and recomputes equipped gear stats immediately (`#1392`).
    pub fn profile_toggle_badass_bonuses(&mut self) -> bool {
        let cur_enabled = self.badass_rank.enabled;
        let enabled = self.with_wave17_state_mut(|entry| {
            entry.profile.badass_bonuses_enabled = cur_enabled;
            entry.profile.toggle_badass_bonuses()
        });
        self.badass_rank.enabled = enabled;
        self.badass_rank_revision = self.badass_rank_revision.wrapping_add(1);
        self.recompute_equipped_gear_stats(false);
        enabled
    }

    /// Unlocks a cosmetic ID in `profile.owpf` (used by Quick-Change Station; `#1392`, `#1402`).
    pub fn profile_unlock_cosmetic(&mut self, id: &str) -> Result<bool, ow_save::SaveError> {
        self.with_wave17_state_mut(|entry| entry.profile.unlock_cosmetic(id))
    }

    // -----------------------------------------------------------------------------------------
    // #1390 4-Map `sanitize_for_reload()` + First-Hour Transition Readiness
    // -----------------------------------------------------------------------------------------

    /// Runs Wave 16's 4-map anti-softlock reload guard (`EarlyCampaignController::sanitize_for_reload`)
    /// against `self.doors`, returning the number of repaired door/flag invariants (`#1390`).
    pub fn sanitize_active_campaign_for_reload(&mut self) -> usize {
        let repaired = if let Some(ec) = self.early_campaign.as_mut() {
            ec.sanitize_for_reload(&mut self.doors)
        } else {
            0
        };
        self.with_wave17_state_mut(|entry| {
            entry.last_reload_sanitized_count = repaired;
        });
        repaired
    }

    /// Returns the repair count from the most recent `sanitize_for_reload` pass (`#1390`).
    pub fn last_reload_sanitized_count(&self) -> usize {
        self.with_wave17_state_ref(|e| e.map_or(0, |st| st.last_reload_sanitized_count))
    }

    /// Evaluates Wave 16 First-Hour chapter transition readiness via
    /// [`crate::early_campaign::EarlyCampaignController::validate_first_hour_transition_readiness`]
    /// (`#1390`; `UNVERIFIED`).
    pub fn validate_first_hour_handoff_readiness(
        &self,
    ) -> Option<Result<Option<ow_save::CampaignChapter>, Vec<&'static str>>> {
        self.early_campaign
            .as_ref()
            .map(crate::early_campaign::EarlyCampaignController::validate_first_hour_transition_readiness)
    }

    // -----------------------------------------------------------------------------------------
    // Per-Tick Orchestration & Bridge Publishing
    // -----------------------------------------------------------------------------------------

    /// Advances all live Wave 17C–20C per-world state machines by `dt_sec`:
    /// - `BarrelFieldState::tick` -> chain detonations + hazard pool spawns
    /// - `ElementalHazardField::step` -> residual floor hazard damage ticks
    /// - `CloudKillTracker::tick` -> corrosive acid cloud ticks
    /// - `BossHealthBarView` sync + damage trail decay
    /// - Maya 10-skill buff strip sync
    /// - `XpBarGainPulse::step`
    /// - `VendorIotdCountdown::tick` (20:00 cycle restock)
    /// - `FastTravelKioskAnimator::advance` (proximity / warp charging / flash)
    /// - `InspectPresetRig::step`
    /// - Dynamic music intensity signals (`Explore`/`AmbientTension`/`Combat`/`BossFight`/`VictoryStinger`)
    pub(super) fn step_wave17_20_systems(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        // 1. Tick barrels -> resolve chain detonations & spawn hazard pools.
        let barrel_blasts = self.with_wave17_state_mut(|entry| entry.barrel_field.tick(dt_sec));
        if !barrel_blasts.is_empty() {
            self.resolve_barrel_blasts(&barrel_blasts);
        }

        // 2. Tick residual floor hazard pools -> apply elemental damage to enemies & player inside.
        let hazard_ticks =
            self.with_wave17_state_mut(|entry| entry.hazard_field.step(f64::from(dt_sec)));
        for tick in hazard_ticks {
            if !tick.damage.is_finite() || tick.damage <= 0.0 || !tick.origin.iter().all(|c| c.is_finite())
            {
                continue;
            }
            let world_dot = match tick.element {
                crate::weapon_firing_data::DamageElement::Fire => Some(ElementalDotKind::Fire),
                crate::weapon_firing_data::DamageElement::Shock => Some(ElementalDotKind::Shock),
                crate::weapon_firing_data::DamageElement::Corrosive => {
                    Some(ElementalDotKind::Corrosive)
                }
                crate::weapon_firing_data::DamageElement::Slag => Some(ElementalDotKind::Slag),
                _ => None,
            };
            let r_sq = tick.radius_uu * tick.radius_uu;
            let hit_enemies: Vec<(u64, [f64; 3])> = self
                .world_encounters
                .as_ref()
                .map(|d| {
                    d.enemies()
                        .iter()
                        .filter_map(|(&id, e)| {
                            if !e.is_alive() || !e.location.iter().all(|c| c.is_finite()) {
                                return None;
                            }
                            let dx = e.location[0] - tick.origin[0];
                            let dy = e.location[1] - tick.origin[1];
                            let dz = (e.location[2] - tick.origin[2]).abs();
                            let d2 = dx * dx + dy * dy;
                            (d2.is_finite()
                                && d2 <= r_sq
                                && dz <= PLAYER_HAZARD_VERTICAL_HALF_HEIGHT_UU)
                                .then_some((id, e.location))
                        })
                        .collect()
                })
                .unwrap_or_default();
            for (eid, loc) in hit_enemies {
                let _ = self.damage_world_enemy(
                    eid,
                    tick.damage as f32,
                    world_dot,
                    false,
                    (tick.damage * 0.4) as f32,
                    2.5,
                    Some(loc),
                );
            }
            // Check player overlap with residual floor hazard pool.
            let pdx = self.mover.location[0] - tick.origin[0];
            let pdy = self.mover.location[1] - tick.origin[1];
            let pdz = (self.mover.location[2] - tick.origin[2]).abs();
            let pd2 = pdx * pdx + pdy * pdy;
            if pd2.is_finite()
                && pd2 <= r_sq
                && pdz <= PLAYER_HAZARD_VERTICAL_HALF_HEIGHT_UU
                && self.host_down.phase() == crate::down::DownPhase::Alive
            {
                self.apply_incoming_ai_enemy_damage(
                    (tick.damage * 0.5) as f32,
                    tick.origin,
                    "hazard_pool",
                    "hazard_pool",
                    false,
                );
            }
        }

        // 3. Tick Maya Cloud Kill zones.
        self.step_wave17_cloud_kill(dt_sec);

        // 4. Sync Boss Health Bars & Maya 10-skill Buff Strip.
        let boss_bars = self.sync_and_step_boss_health_bars(dt_sec);
        let _buffs = self.collect_maya_skill_buff_strip();

        // 5. Compute Fast Travel kiosk proximity / warp visual state.
        let kiosk_state = match self.fast_travel_warp {
            crate::fast_travel_station::FastTravelWarpState::Idle => {
                let near_kiosk = self.fast_travel_stations.stations().iter().any(|st| {
                    if !st.location.iter().all(|c| c.is_finite()) {
                        return false;
                    }
                    let dx = f64::from(st.location[0]) - self.mover.location[0];
                    let dy = f64::from(st.location[1]) - self.mover.location[1];
                    let dz = f64::from(st.location[2]) - self.mover.location[2];
                    let d2 = dx * dx + dy * dy + dz * dz;
                    d2.is_finite()
                        && d2 <= FAST_TRAVEL_KIOSK_GLOW_RADIUS_UU * FAST_TRAVEL_KIOSK_GLOW_RADIUS_UU
                });
                if near_kiosk {
                    FastTravelKioskVisualState::PlayerProximityGlow
                } else {
                    FastTravelKioskVisualState::Idle
                }
            }
            crate::fast_travel_station::FastTravelWarpState::WarpTunnelIn {
                elapsed_s,
                duration_s,
                ..
            } => {
                let prog = if duration_s.is_finite() && duration_s > 1e-4 {
                    (elapsed_s / duration_s).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                FastTravelKioskVisualState::WarpCharging { progress_01: prog }
            }
            crate::fast_travel_station::FastTravelWarpState::ReadyToLoad { .. } => {
                FastTravelKioskVisualState::WarpCharging { progress_01: 1.0 }
            }
            crate::fast_travel_station::FastTravelWarpState::ArrivalFlash { .. } => {
                FastTravelKioskVisualState::WarpFlash
            }
        };

        // 6. Compute Dynamic Music Intensity Signals (`#1420`).
        let boss_active_now = !boss_bars.is_empty();
        let any_hostile_alive = self
            .world_encounters
            .as_ref()
            .is_some_and(|d| d.enemies().values().any(|e| e.is_alive()));
        let combat_active_now = any_hostile_alive
            && (self.world_encounters.as_ref().is_some_and(|d| {
                d.enemies().values().any(|e| {
                    if !e.is_alive() || !e.location.iter().all(|c| c.is_finite()) {
                        return false;
                    }
                    let dx = e.location[0] - self.mover.location[0];
                    let dy = e.location[1] - self.mover.location[1];
                    let d2 = dx * dx + dy * dy;
                    d2.is_finite() && d2 <= 2_400.0 * 2_400.0
                })
            }));
        let tension_active = any_hostile_alive && !combat_active_now && !boss_active_now;

        let iotd_restocked = self.with_wave17_state_mut(|entry| {
            entry.xp_gain_pulse.step(dt_sec);
            let restocked = entry.vendor_iotd.tick(dt_sec);
            entry.ft_kiosk_animator.set_state(kiosk_state);
            entry.last_kiosk_output = entry.ft_kiosk_animator.advance(dt_sec);
            let _ = entry.inspect_rig.step(dt_sec);

            let boss_defeated =
                (entry.had_boss_active_prev_step && !boss_active_now)
                    || entry.pending_boss_defeated_signal;
            entry.had_boss_active_prev_step = boss_active_now;
            entry.pending_boss_defeated_signal = false;
            entry.last_music_signals = MusicIntensitySignals {
                tension_active,
                combat_active: combat_active_now && !boss_active_now,
                boss_active: boss_active_now,
                boss_defeated,
            };
            restocked
        });
        if iotd_restocked {
            self.set_status_toast("VENDOR RESTOCKED: NEW ITEM OF THE DAY!");
        }
    }

    /// Marks a boss defeat so [`DynamicMusicStateMachine`] transitions cleanly into
    /// `VictoryStinger` on the next bridge frame (`#1420`; `UNVERIFIED`).
    pub(super) fn notify_wave17_boss_defeated(&mut self) {
        self.with_wave17_state_mut(|entry| {
            entry.pending_boss_defeated_signal = true;
        });
    }

    /// Emits and drains one frame's bounded [`Wave17BridgeFrame`] for [`PlayDrawer`] (`UNVERIFIED`).
    pub(super) fn emit_wave17_bridge_frame(&mut self) -> Wave17BridgeFrame {
        let player_level = self.player_level.max(1);
        let dialogue_duck_hint = self.dialog_subtitle.as_ref().is_some_and(|s| {
            !s.line.trim().is_empty() && s.remaining_sec.is_finite() && s.remaining_sec > 0.0
        });
        let inspect_rim_light = self
            .inventory
            .inspect_open
            .then(|| self.active_inspect_rim_light(None));
        let ssao_enabled = self.user_options.ssao_enabled;
        let bloom_enabled = self.user_options.bloom_enabled;
        let ink_outlines_enabled = self.user_options.ink_outlines_enabled;
        let shadow_quality = self.user_options.shadow_quality;
        self.with_wave17_state_mut(|entry| Wave17BridgeFrame {
            boss_bars: entry.last_boss_bars.clone(),
            skill_buffs: entry.last_skill_buffs.clone(),
            xp_gain_pulse: entry.xp_gain_pulse.clone(),
            player_level,
            vfx_events: entry.pending_vfx_events.drain(..).collect(),
            music_signals: entry.last_music_signals,
            dialogue_duck_hint,
            kiosk_visual: Some(entry.last_kiosk_output),
            inspect_rim_light,
            ssao_enabled,
            bloom_enabled,
            ink_outlines_enabled,
            shadow_quality,
        })
    }
}
