//! Wave 9A #3: Clean-room combat vocal bark coordination, archetype hit-stagger / crit-flinch profiles,
//! angular melee squad slot separation, and ranged reload/flank cadence helpers.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! **Host stand-in scope (UNVERIFIED in game).** All cooldown windows, queue caps, stagger thresholds,
//! angular spread spans, magazine counts, and reload durations below are clean-room host tunings
//! (`UNVERIFIED` against running `Borderlands2.exe`) and carry zero Gearbox dialogue or game payloads.

use super::*;

// ---------------------------------------------------------------------------------------------------------------
// Throttled Enemy Combat Vocal Bark Intents (HOST STAND-IN, UNVERIFIED in game)
// ---------------------------------------------------------------------------------------------------------------

/// Hard upper bound on queued pending enemy combat vocal bark intents per director / step report (`UNVERIFIED`).
pub const MAX_PENDING_BARKS: usize = 32;

/// Default squad-wide global cooldown (seconds) between standard enemy combat callouts (`AggroSpotted`,
/// `TakingFire`, `Reloading`, `MeleeCharge`) so large squads coordinate crisp callouts instead of overlapping
/// audio chaos (`UNVERIFIED`).
pub const GLOBAL_COMBAT_BARK_COOLDOWN_SEC: f32 = 1.65;

/// Default per-enemy cooldown (seconds) between standard combat vocal barks from the same speaker (`UNVERIFIED`).
pub const PER_ENEMY_COMBAT_BARK_COOLDOWN_SEC: f32 = 4.25;

/// Shorter global cooldown (seconds) for high-priority tactical grenade warnings (`ThrowingGrenade`) so
/// explosive callouts cut through standard squad chatter without same-frame overlap (`UNVERIFIED`).
pub const HIGH_PRIORITY_BARK_GLOBAL_COOLDOWN_SEC: f32 = 0.45;

/// Short global spacing (seconds) between boss phase shift callouts (`BossPhaseShift`; `UNVERIFIED`).
pub const BOSS_PHASE_BARK_GLOBAL_COOLDOWN_SEC: f32 = 0.20;

/// Short global spacing (seconds) between simultaneous death cry barks (`DeathCry`; `UNVERIFIED`).
pub const DEATH_CRY_BARK_GLOBAL_COOLDOWN_SEC: f32 = 0.35;

/// Standard audible radius (uu) for non-boss enemy combat vocal barks (`UNVERIFIED`).
pub const STANDARD_BARK_MAX_DISTANCE_UU: f32 = 2_600.0;

/// Extended audible radius (uu) for boss combat vocal barks (`UNVERIFIED`).
pub const BOSS_BARK_MAX_DISTANCE_UU: f32 = 4_200.0;

// ---------------------------------------------------------------------------------------------------------------
// Tactical Squad Spacing, Reload-in-Cover & Boss Rhythm Constants (HOST STAND-IN, UNVERIFIED in game)
// ---------------------------------------------------------------------------------------------------------------

/// Minimum horizontal separation (uu) between rushing melee squad members (Psychos, Midgets, Bullymongs,
/// Skags) so they fan around the target instead of stacking onto identical coordinates (`UNVERIFIED`).
pub const MELEE_SQUAD_MIN_SEPARATION_UU: f64 = BULLYMONG_PACK_MIN_SEPARATION_UU;

/// Pairwise separation steering speed (uu/s) for melee squads (`UNVERIFIED`).
pub const MELEE_SQUAD_SEPARATION_SPEED_UU_S: f64 = BULLYMONG_PACK_SEPARATION_SPEED_UU_S;

/// Maximum horizontal distance (uu) from the player at which active melee rushers blend into deterministic
/// angular surround slots around the player (`UNVERIFIED`).
pub const MELEE_ANGULAR_SLOT_ENGAGE_RADIUS_UU: f64 = 1_600.0;

/// Angular spacing step (radians, ~41 deg) per additional melee rusher before clamping to a 270 deg surround arc
/// (`UNVERIFIED`).
pub const MELEE_ANGULAR_SLOT_STEP_RAD: f64 = 0.72;

/// Host stand-in magazine round count for Bandit Marauder rifles before taking a cover-reload pause (`UNVERIFIED`).
pub const MARAUDER_MAG_CAPACITY: u32 = 12;

/// Host stand-in magazine shell count for Bandit Bruiser / Bad Maw shotguns before reloading (`UNVERIFIED`).
pub const BRUISER_MAG_CAPACITY: u32 = 4;

/// Host stand-in magazine round count for Captain Flynt / Bewm / Boom-on-foot ranged weapons (`UNVERIFIED`).
pub const BOSS_RANGED_MAG_CAPACITY: u32 = 12;

/// Host stand-in magazine round count for LoaderBot ranged bursts before brief recharge/reload pause (`UNVERIFIED`).
pub const LOADER_MAG_CAPACITY: u32 = 12;

/// Host stand-in Bandit Marauder reload-in-cover pause duration, seconds (`UNVERIFIED`).
pub const MARAUDER_RELOAD_IN_COVER_SEC: f32 = 1.65;

/// Host stand-in Bandit Bruiser / Bad Maw shotgun reload pause duration, seconds (`UNVERIFIED`).
pub const BRUISER_RELOAD_IN_COVER_SEC: f32 = 1.90;

/// Host stand-in Boom Big Bertha post-shot cannon recoil/reload recovery beat, seconds (`UNVERIFIED`).
pub const BOOM_CANNON_RECOIL_RECOVERY_SEC: f32 = 0.50;

/// Category of clean-room combat vocal bark intent emitted by an enemy during combat (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EnemyCombatBarkKind {
    /// Enemy acquired the player or alerted its squad.
    AggroSpotted,
    /// Alive enemy survived a meaningful hit or critical strike.
    TakingFire,
    /// Ranged enemy emptied its magazine and ducked into a cover-reload pause.
    Reloading,
    /// Grenadier / boss began a telegraphed grenade throw windup.
    ThrowingGrenade,
    /// Melee rusher or charging boss opened an aggressive close-quarters charge, leap, or lunge.
    MeleeCharge,
    /// Named boss shifted combat phase (Knuckle Dragger enrage, Boom dismount, Flynt perch/cloak/cooldown,
    /// Technical volley/overheat, Bad Maw enrage).
    BossPhaseShift,
    /// One-shot vocal cue emitted strictly on the fatal hit frame; dead enemies never bark thereafter.
    DeathCry,
}

/// Dispatch priority tier for [`EnemyCombatBarkEvent`], used to preserve high-value tactical/boss callouts
/// when the bounded [`MAX_PENDING_BARKS`] queue is full (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EnemyBarkPriority {
    Ambient = 0,
    Tactical = 1,
    Urgent = 2,
    Boss = 3,
}

impl EnemyCombatBarkKind {
    /// Returns the priority tier for this combat bark kind (`UNVERIFIED`).
    pub const fn priority(self) -> EnemyBarkPriority {
        match self {
            EnemyCombatBarkKind::TakingFire | EnemyCombatBarkKind::Reloading => EnemyBarkPriority::Ambient,
            EnemyCombatBarkKind::AggroSpotted | EnemyCombatBarkKind::MeleeCharge => EnemyBarkPriority::Tactical,
            EnemyCombatBarkKind::ThrowingGrenade | EnemyCombatBarkKind::DeathCry => EnemyBarkPriority::Urgent,
            EnemyCombatBarkKind::BossPhaseShift => EnemyBarkPriority::Boss,
        }
    }

    /// Symbolic clean-room event suffix used by downstream audio routers (no verbatim Gearbox dialogue).
    pub const fn tag_suffix(self) -> &'static str {
        match self {
            EnemyCombatBarkKind::AggroSpotted => "aggro_spotted",
            EnemyCombatBarkKind::TakingFire => "taking_fire",
            EnemyCombatBarkKind::Reloading => "reloading",
            EnemyCombatBarkKind::ThrowingGrenade => "throwing_grenade",
            EnemyCombatBarkKind::MeleeCharge => "melee_charge",
            EnemyCombatBarkKind::BossPhaseShift => "boss_phase_shift",
            EnemyCombatBarkKind::DeathCry => "death_cry",
        }
    }
}

/// Symbolic per-archetype voice bank category for downstream audio routing (clean-room, zero verbatim
/// Gearbox dialogue; `UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EnemyBarkVoiceProfile {
    BanditPsycho,
    BanditMarauder,
    BanditBruiser,
    BanditMidget,
    BullymongMonglet,
    BullymongAdult,
    Skag,
    LoaderBot,
    BossKnuckleDragger,
    BossBoom,
    BossBewm,
    BossCaptainFlynt,
    BossBadMaw,
    BanditTechnical,
}

/// Clean-room symbolic Wwise routing metadata attached to a drained [`EnemyCombatBarkEvent`] so
/// downstream audio layers (`play/combat.rs` / `audio.rs`) can route voice banks, buses, switches,
/// and ambient ducking without hardcoding verbatim Gearbox dialogue (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct BarkWwiseRouteMetadata {
    pub cue_id: String,
    pub voice_bank_tag: &'static str,
    pub wwise_bus: &'static str,
    pub wwise_switch_group: &'static str,
    pub wwise_switch_state: &'static str,
    pub priority: EnemyBarkPriority,
    pub max_audible_distance_uu: f32,
    pub duck_ambient_db: f32,
    pub interrupt_lower_priority: bool,
}

/// Builds clean-room symbolic [`BarkWwiseRouteMetadata`] for a `(voice_profile, kind, is_boss)` tuple
/// (`UNVERIFIED` host stand-in; zero verbatim Gearbox dialogue).
pub fn wwise_route_for_bark(
    voice_profile: EnemyBarkVoiceProfile,
    kind: EnemyCombatBarkKind,
    is_boss: bool,
) -> BarkWwiseRouteMetadata {
    let priority = kind.priority();
    let is_boss_voice = is_boss || voice_profile.is_boss_voice();
    let wwise_bus = if is_boss_voice {
        "bus_vo_boss"
    } else {
        "bus_vo_enemy_combat"
    };
    let duck_ambient_db = match priority {
        EnemyBarkPriority::Boss => -6.0,
        EnemyBarkPriority::Urgent => -3.5,
        EnemyBarkPriority::Tactical => -1.5,
        EnemyBarkPriority::Ambient => 0.0,
    };
    let max_audible_distance_uu = if is_boss_voice {
        BOSS_BARK_MAX_DISTANCE_UU
    } else {
        STANDARD_BARK_MAX_DISTANCE_UU
    };
    BarkWwiseRouteMetadata {
        cue_id: voice_profile.cue_id(kind),
        voice_bank_tag: voice_profile.voice_bank_tag(),
        wwise_bus,
        wwise_switch_group: "sw_enemy_bark_kind",
        wwise_switch_state: kind.tag_suffix(),
        priority,
        max_audible_distance_uu,
        duck_ambient_db,
        interrupt_lower_priority: matches!(priority, EnemyBarkPriority::Boss | EnemyBarkPriority::Urgent),
    }
}

/// One enriched combat bark dispatch entry ready for `play/combat.rs` / audio router consumption
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct LiveCombatBarkDispatch {
    pub event: EnemyCombatBarkEvent,
    pub wwise: BarkWwiseRouteMetadata,
}

/// One enriched frontal riot-shield deflection feedback entry ready for `play/combat.rs` VFX/SFX
/// routing (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct LiveShieldBlockFeedback {
    pub event: RiotShieldBlockEvent,
    pub is_boss_shield: bool,
    pub suggested_sfx_event: &'static str,
    pub max_audible_distance_uu: f32,
}

/// Single-call per-frame combat juice drain bundle exposed by [`WorldEncounterDirector::drain_live_combat_juice_frame`]
/// so `play/combat.rs` can consume throttled Wwise barks, riot-shield deflections, spatial SFX events, and
/// overflow telemetry atomically (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveCombatJuiceFrame {
    pub barks: Vec<LiveCombatBarkDispatch>,
    pub shield_blocks: Vec<LiveShieldBlockFeedback>,
    pub sfx_events: Vec<crate::early_campaign::StoryWorldSfxEvent>,
    pub dropped_shield_blocks: u64,
    pub dropped_barks_cooldown: u64,
    pub dropped_barks_queue_cap: u64,
    pub evicted_barks_priority: u64,
}

impl LiveCombatJuiceFrame {
    /// Returns `true` when no events and no overflow telemetry counters are pending in this frame bundle.
    pub fn is_empty(&self) -> bool {
        self.barks.is_empty()
            && self.shield_blocks.is_empty()
            && self.sfx_events.is_empty()
            && self.dropped_shield_blocks == 0
            && self.dropped_barks_cooldown == 0
            && self.dropped_barks_queue_cap == 0
            && self.evicted_barks_priority == 0
    }
}

impl EnemyBarkVoiceProfile {
    /// True for named boss voice profiles routed through the boss VO bus and extended audible radius.
    pub const fn is_boss_voice(self) -> bool {
        matches!(
            self,
            Self::BossKnuckleDragger
                | Self::BossBoom
                | Self::BossBewm
                | Self::BossCaptainFlynt
                | Self::BossBadMaw
        )
    }

    /// Symbolic clean-room voice bank identifier for downstream Wwise routing (`UNVERIFIED`).
    pub const fn voice_bank_tag(self) -> &'static str {
        match self {
            Self::BanditPsycho => "vo_bandit_psycho",
            Self::BanditMarauder => "vo_bandit_marauder",
            Self::BanditBruiser => "vo_bandit_bruiser",
            Self::BanditMidget => "vo_bandit_midget",
            Self::BullymongMonglet => "vo_bullymong_monglet",
            Self::BullymongAdult => "vo_bullymong_adult",
            Self::Skag => "vo_skag",
            Self::LoaderBot => "vo_loader_bot",
            Self::BossKnuckleDragger => "vo_boss_knuckle_dragger",
            Self::BossBoom => "vo_boss_boom",
            Self::BossBewm => "vo_boss_bewm",
            Self::BossCaptainFlynt => "vo_boss_captain_flynt",
            Self::BossBadMaw => "vo_boss_bad_maw",
            Self::BanditTechnical => "vo_bandit_technical",
        }
    }

    /// Classifies a live [`WorldEnemyInstance`] onto its per-archetype voice profile (`UNVERIFIED`).
    pub fn for_enemy(enemy: &WorldEnemyInstance) -> Self {
        match enemy.subtype {
            FirstHourEnemySubtype::BanditPsycho | FirstHourEnemySubtype::SuicidePsycho => Self::BanditPsycho,
            FirstHourEnemySubtype::BanditMarauder => Self::BanditMarauder,
            FirstHourEnemySubtype::BanditBruiser | FirstHourEnemySubtype::NomadShieldBearer => Self::BanditBruiser,
            FirstHourEnemySubtype::BanditMidget => Self::BanditMidget,
            FirstHourEnemySubtype::BoomTurret | FirstHourEnemySubtype::BoomOnFoot => Self::BossBoom,
            FirstHourEnemySubtype::BewmGrenadier => Self::BossBewm,
            FirstHourEnemySubtype::CaptainFlynt => Self::BossCaptainFlynt,
            FirstHourEnemySubtype::KnuckleDragger => Self::BossKnuckleDragger,
            FirstHourEnemySubtype::BullymongMonglet => Self::BullymongMonglet,
            FirstHourEnemySubtype::BullymongBrute => Self::BullymongAdult,
            FirstHourEnemySubtype::BanditTechnical => Self::BanditTechnical,
            FirstHourEnemySubtype::BadMaw => Self::BossBadMaw,
            FirstHourEnemySubtype::Standard => match enemy.archetype {
                WorldEnemyKind::BullymongMonglet => Self::BullymongMonglet,
                WorldEnemyKind::BullymongAdult => Self::BullymongAdult,
                WorldEnemyKind::PsychoMelee => Self::BanditPsycho,
                WorldEnemyKind::MarauderRanged => Self::BanditMarauder,
                WorldEnemyKind::BossKnuckleDragger => Self::BossKnuckleDragger,
                WorldEnemyKind::BossBoomBewm => {
                    if enemy.inferred_boss_member_id() == Some("bewm") {
                        Self::BossBewm
                    } else {
                        Self::BossBoom
                    }
                }
                WorldEnemyKind::BossCaptainFlynt => Self::BossCaptainFlynt,
                WorldEnemyKind::SkagPup => Self::Skag,
                WorldEnemyKind::LoaderBot => Self::LoaderBot,
            },
        }
    }

    /// Symbolic clean-room voice prefix for downstream audio cue routing (no Gearbox dialogue).
    pub const fn voice_key(self) -> &'static str {
        match self {
            Self::BanditPsycho => "bandit_psycho",
            Self::BanditMarauder => "bandit_marauder",
            Self::BanditBruiser => "bandit_bruiser",
            Self::BanditMidget => "bandit_midget",
            Self::BullymongMonglet => "bullymong_monglet",
            Self::BullymongAdult => "bullymong_adult",
            Self::Skag => "skag",
            Self::LoaderBot => "loader_bot",
            Self::BossKnuckleDragger => "boss_knuckle_dragger",
            Self::BossBoom => "boss_boom",
            Self::BossBewm => "boss_bewm",
            Self::BossCaptainFlynt => "boss_captain_flynt",
            Self::BossBadMaw => "boss_bad_maw",
            Self::BanditTechnical => "bandit_technical",
        }
    }

    /// Builds a deterministic clean-room cue identifier (e.g. `"bark.bandit_psycho.melee_charge"`).
    pub fn cue_id(self, kind: EnemyCombatBarkKind) -> String {
        format!("bark.{}.{}", self.voice_key(), kind.tag_suffix())
    }
}

/// One throttled, spatialized enemy combat vocal bark intent emitted by [`WorldEncounterDirector`]
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnemyCombatBarkEvent {
    pub speaker_id: u64,
    pub archetype: WorldEnemyKind,
    pub subtype: FirstHourEnemySubtype,
    pub voice_profile: EnemyBarkVoiceProfile,
    pub kind: EnemyCombatBarkKind,
    pub priority: EnemyBarkPriority,
    pub position_uu: [f32; 3],
    pub max_audible_distance_uu: f32,
    pub emitted_at_sim_sec: f32,
}

impl EnemyCombatBarkEvent {
    /// Resolves clean-room symbolic Wwise routing metadata for this bark event (`UNVERIFIED`).
    pub fn wwise_route(&self) -> BarkWwiseRouteMetadata {
        let is_boss = self.max_audible_distance_uu >= BOSS_BARK_MAX_DISTANCE_UU
            || self.voice_profile.is_boss_voice();
        wwise_route_for_bark(self.voice_profile, self.kind, is_boss)
    }
}

/// Squad-wide and per-enemy cooldown gate keeping combat vocal barks crisp, coordinated, and strictly
/// bounded by [`MAX_PENDING_BARKS`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone)]
pub struct CombatBarkCoordinator {
    sim_time_sec: f32,
    global_cooldown_duration_sec: f32,
    per_enemy_cooldown_duration_sec: f32,
    global_cooldown_remaining_sec: f32,
    high_priority_global_remaining_sec: f32,
    boss_phase_global_remaining_sec: f32,
    death_cry_global_remaining_sec: f32,
    per_enemy_remaining_sec: DetMap<u64, f32>,
    pending: Vec<EnemyCombatBarkEvent>,
    dropped_by_cooldown: u64,
    dropped_by_queue_cap: u64,
    evicted_for_priority: u64,
}

impl Default for CombatBarkCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl CombatBarkCoordinator {
    pub fn new() -> Self {
        Self {
            sim_time_sec: 0.0,
            global_cooldown_duration_sec: GLOBAL_COMBAT_BARK_COOLDOWN_SEC,
            per_enemy_cooldown_duration_sec: PER_ENEMY_COMBAT_BARK_COOLDOWN_SEC,
            global_cooldown_remaining_sec: 0.0,
            high_priority_global_remaining_sec: 0.0,
            boss_phase_global_remaining_sec: 0.0,
            death_cry_global_remaining_sec: 0.0,
            per_enemy_remaining_sec: DetMap::new(),
            pending: Vec::new(),
            dropped_by_cooldown: 0,
            dropped_by_queue_cap: 0,
            evicted_for_priority: 0,
        }
    }

    /// Count of candidate barks suppressed by squad-wide or per-enemy cooldown throttling.
    pub fn dropped_by_cooldown_count(&self) -> u64 {
        self.dropped_by_cooldown
    }

    /// Count of candidate barks dropped because the bounded queue was saturated at equal/higher priority.
    pub fn dropped_by_queue_cap_count(&self) -> u64 {
        self.dropped_by_queue_cap
    }

    /// Count of lower-priority queued barks evicted to make room for higher-priority tactical/boss callouts.
    pub fn evicted_for_priority_count(&self) -> u64 {
        self.evicted_for_priority
    }

    /// Number of speakers currently tracked on per-enemy cooldown.
    pub fn active_speaker_cooldown_count(&self) -> usize {
        self.per_enemy_remaining_sec.len()
    }

    /// Resets throttle/eviction telemetry counters to zero.
    pub fn reset_telemetry(&mut self) {
        self.dropped_by_cooldown = 0;
        self.dropped_by_queue_cap = 0;
        self.evicted_for_priority = 0;
    }

    /// Reads and resets `(dropped_by_cooldown, dropped_by_queue_cap, evicted_for_priority)`.
    pub fn take_telemetry(&mut self) -> (u64, u64, u64) {
        let snap = (
            self.dropped_by_cooldown,
            self.dropped_by_queue_cap,
            self.evicted_for_priority,
        );
        self.reset_telemetry();
        snap
    }

    /// Configures squad-wide and per-enemy cooldown durations in seconds (clamped to `[0.0, 60.0]`;
    /// rejects NaN, Inf, or negative values without mutating state; `UNVERIFIED`).
    pub fn set_cooldowns(&mut self, global_sec: f32, per_enemy_sec: f32) -> bool {
        if !global_sec.is_finite() || global_sec < 0.0 || !per_enemy_sec.is_finite() || per_enemy_sec < 0.0 {
            return false;
        }
        self.global_cooldown_duration_sec = global_sec.clamp(0.0, 60.0);
        self.per_enemy_cooldown_duration_sec = per_enemy_sec.clamp(0.0, 60.0);
        true
    }

    pub fn sim_time_sec(&self) -> f32 {
        self.sim_time_sec
    }

    pub fn global_cooldown_remaining_sec(&self) -> f32 {
        self.global_cooldown_remaining_sec
    }

    pub fn per_enemy_cooldown_remaining_sec(&self, entity_id: u64) -> f32 {
        self.per_enemy_remaining_sec.get(&entity_id).copied().unwrap_or(0.0)
    }

    pub fn pending(&self) -> &[EnemyCombatBarkEvent] {
        &self.pending
    }

    pub fn drain_pending(&mut self) -> Vec<EnemyCombatBarkEvent> {
        std::mem::take(&mut self.pending)
    }

    /// Advances all bark cooldowns and simulation clock by `dt_sec`. Ignores non-finite or non-positive `dt_sec`.
    pub fn tick(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        let dt = dt_sec.min(5.0);
        let base_t = if self.sim_time_sec.is_finite() {
            self.sim_time_sec.max(0.0)
        } else {
            0.0
        };
        self.sim_time_sec = (base_t + dt).min(1.0e7);
        let decay = |rem: f32| if rem.is_finite() { (rem - dt).max(0.0) } else { 0.0 };
        self.global_cooldown_remaining_sec = decay(self.global_cooldown_remaining_sec);
        self.high_priority_global_remaining_sec = decay(self.high_priority_global_remaining_sec);
        self.boss_phase_global_remaining_sec = decay(self.boss_phase_global_remaining_sec);
        self.death_cry_global_remaining_sec = decay(self.death_cry_global_remaining_sec);
        self.per_enemy_remaining_sec.retain(|_, rem| {
            *rem = decay(*rem);
            *rem > 0.0
        });
    }

    /// Removes per-enemy cooldown state when an enemy is despawned or dies.
    pub fn clear_enemy(&mut self, entity_id: u64) {
        self.per_enemy_remaining_sec.remove(&entity_id);
    }

    /// Attempts to enqueue a combat vocal bark intent for `enemy`, enforcing:
    /// - zero barks from dead enemies (unless `allow_on_death_frame && kind == DeathCry`),
    /// - finite world position coordinates,
    /// - global squad cooldown and per-enemy cooldown throttling,
    /// - strict bounded queue cap [`MAX_PENDING_BARKS`] (`32`), retaining higher-priority cues on saturation.
    pub fn try_emit(
        &mut self,
        enemy: &WorldEnemyInstance,
        kind: EnemyCombatBarkKind,
        allow_on_death_frame: bool,
    ) -> bool {
        if !enemy.is_alive() && !(allow_on_death_frame && kind == EnemyCombatBarkKind::DeathCry) {
            return false;
        }
        if !enemy.location.iter().all(|c| c.is_finite()) {
            return false;
        }
        let position_uu = [
            enemy.location[0] as f32,
            enemy.location[1] as f32,
            enemy.location[2] as f32,
        ];
        if !position_uu.iter().all(|c| c.is_finite()) {
            return false;
        }

        let per_enemy_rem = self.per_enemy_cooldown_remaining_sec(enemy.entity_id);
        match kind {
            EnemyCombatBarkKind::DeathCry => {
                let effective_death_cd = DEATH_CRY_BARK_GLOBAL_COOLDOWN_SEC.min(self.global_cooldown_duration_sec);
                if effective_death_cd > 0.0 && self.death_cry_global_remaining_sec > 0.0 {
                    self.dropped_by_cooldown = self.dropped_by_cooldown.saturating_add(1);
                    return false;
                }
            }
            EnemyCombatBarkKind::BossPhaseShift => {
                let effective_boss_cd = BOSS_PHASE_BARK_GLOBAL_COOLDOWN_SEC.min(self.global_cooldown_duration_sec);
                if effective_boss_cd > 0.0 && self.boss_phase_global_remaining_sec > 0.0 {
                    self.dropped_by_cooldown = self.dropped_by_cooldown.saturating_add(1);
                    return false;
                }
            }
            EnemyCombatBarkKind::ThrowingGrenade => {
                let effective_hi_cd = HIGH_PRIORITY_BARK_GLOBAL_COOLDOWN_SEC.min(self.global_cooldown_duration_sec);
                if (effective_hi_cd > 0.0 && self.high_priority_global_remaining_sec > 0.0)
                    || (self.per_enemy_cooldown_duration_sec > 0.0 && per_enemy_rem > 0.0)
                {
                    self.dropped_by_cooldown = self.dropped_by_cooldown.saturating_add(1);
                    return false;
                }
            }
            EnemyCombatBarkKind::AggroSpotted
            | EnemyCombatBarkKind::TakingFire
            | EnemyCombatBarkKind::Reloading
            | EnemyCombatBarkKind::MeleeCharge => {
                if (self.global_cooldown_duration_sec > 0.0 && self.global_cooldown_remaining_sec > 0.0)
                    || (self.per_enemy_cooldown_duration_sec > 0.0 && per_enemy_rem > 0.0)
                {
                    self.dropped_by_cooldown = self.dropped_by_cooldown.saturating_add(1);
                    return false;
                }
            }
        }

        // Priority/speaker deduplication under normal throttled combat: avoid queuing duplicate
        // `(speaker_id, kind)` barks while an identical intent from the same speaker is still pending
        // drain (e.g. `BossPhaseShift` / `DeathCry` bursts that bypass per-enemy cooldowns). When a
        // caller explicitly disables both cooldowns (`0.0, 0.0`), preserve raw fill-to-cap behavior
        // expected by `wave9_ai_combat_juice_e2e` (`UNVERIFIED`).
        let throttling_enabled =
            self.global_cooldown_duration_sec > 0.0 || self.per_enemy_cooldown_duration_sec > 0.0;
        if throttling_enabled
            && let Some(existing) = self
                .pending
                .iter_mut()
                .find(|p| p.speaker_id == enemy.entity_id && p.kind == kind)
        {
            existing.position_uu = position_uu;
            existing.emitted_at_sim_sec = if self.sim_time_sec.is_finite() {
                self.sim_time_sec
            } else {
                0.0
            };
            self.dropped_by_cooldown = self.dropped_by_cooldown.saturating_add(1);
            return false;
        }

        let voice_profile = EnemyBarkVoiceProfile::for_enemy(enemy);
        let ev = EnemyCombatBarkEvent {
            speaker_id: enemy.entity_id,
            archetype: enemy.archetype,
            subtype: enemy.subtype,
            voice_profile,
            kind,
            priority: kind.priority(),
            position_uu,
            max_audible_distance_uu: if enemy.is_boss || voice_profile.is_boss_voice() {
                BOSS_BARK_MAX_DISTANCE_UU
            } else {
                STANDARD_BARK_MAX_DISTANCE_UU
            },
            emitted_at_sim_sec: if self.sim_time_sec.is_finite() {
                self.sim_time_sec
            } else {
                0.0
            },
        };

        if self.pending.len() >= MAX_PENDING_BARKS {
            // Bounded queue cap: evict the oldest strictly-lower-priority bark if one exists, else drop cleanly.
            let lowest_idx = self
                .pending
                .iter()
                .enumerate()
                .min_by_key(|&(_, existing)| existing.priority)
                .map(|(idx, existing)| (idx, existing.priority));
            if let Some((idx, lowest_prio)) = lowest_idx
                && ev.priority > lowest_prio
            {
                self.pending.remove(idx);
                self.pending.push(ev);
                self.evicted_for_priority = self.evicted_for_priority.saturating_add(1);
            } else {
                self.dropped_by_queue_cap = self.dropped_by_queue_cap.saturating_add(1);
                return false;
            }
        } else {
            self.pending.push(ev);
        }

        // Defensively prune expired entries if a massive swarm bursts without interleaved ticks.
        if self.per_enemy_remaining_sec.len() > 256 {
            self.per_enemy_remaining_sec.retain(|_, rem| rem.is_finite() && *rem > 0.0);
        }

        // Update squad & per-enemy cooldown gates cleanly after enqueueing.
        match kind {
            EnemyCombatBarkKind::DeathCry => {
                let cd = DEATH_CRY_BARK_GLOBAL_COOLDOWN_SEC.min(self.global_cooldown_duration_sec);
                self.death_cry_global_remaining_sec = cd;
                self.global_cooldown_remaining_sec = self
                    .global_cooldown_remaining_sec
                    .max((self.global_cooldown_duration_sec * 0.30).min(0.50));
                self.per_enemy_remaining_sec.remove(&enemy.entity_id);
            }
            EnemyCombatBarkKind::BossPhaseShift => {
                let cd = BOSS_PHASE_BARK_GLOBAL_COOLDOWN_SEC.min(self.global_cooldown_duration_sec);
                self.boss_phase_global_remaining_sec = cd;
                self.global_cooldown_remaining_sec = self
                    .global_cooldown_remaining_sec
                    .max((self.global_cooldown_duration_sec * 0.75).min(1.25));
            }
            EnemyCombatBarkKind::ThrowingGrenade => {
                let cd = HIGH_PRIORITY_BARK_GLOBAL_COOLDOWN_SEC.min(self.global_cooldown_duration_sec);
                self.high_priority_global_remaining_sec = cd;
                self.global_cooldown_remaining_sec = self
                    .global_cooldown_remaining_sec
                    .max((self.global_cooldown_duration_sec * 0.65).min(1.10));
                if self.per_enemy_cooldown_duration_sec > 0.0 {
                    self.per_enemy_remaining_sec
                        .insert(enemy.entity_id, self.per_enemy_cooldown_duration_sec);
                }
            }
            EnemyCombatBarkKind::AggroSpotted
            | EnemyCombatBarkKind::TakingFire
            | EnemyCombatBarkKind::Reloading
            | EnemyCombatBarkKind::MeleeCharge => {
                self.global_cooldown_remaining_sec = self.global_cooldown_duration_sec;
                if self.per_enemy_cooldown_duration_sec > 0.0 {
                    self.per_enemy_remaining_sec
                        .insert(enemy.entity_id, self.per_enemy_cooldown_duration_sec);
                }
            }
        }
        true
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Archetype Hit-Stagger / Crit-Flinch & Recovery Profiles (HOST STAND-IN, UNVERIFIED in game)
// ---------------------------------------------------------------------------------------------------------------

/// Impact class for incoming damage hits used to differentiate body-hit poise vs crit-flinch & shotgun
/// knock-stagger across archetypes (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EnemyHitImpactKind {
    /// Standard non-critical bullet / body hit.
    #[default]
    BodyHit,
    /// Critical weakpoint hit (bandit head, Bullymong face, Loader eye/shoulder).
    CriticalHit,
    /// Heavy close-range shotgun buckshot impact.
    ShotgunBlast,
    /// Heavy explosive blast / rocket / grenade impact.
    ExplosiveHeavy,
    /// Player melee strike impact.
    MeleeImpact,
}

/// Archetype-differentiated stagger resistance, duration, and anti-stunlock immunity profile (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArchetypeStaggerProfile {
    /// Fraction of `max_hp` required for a standard body hit to trigger stagger (`UNVERIFIED`).
    pub body_threshold_frac: f32,
    /// Fraction of `max_hp` required for a critical hit to trigger a crit-flinch recoil (`UNVERIFIED`).
    pub crit_threshold_frac: f32,
    /// Fraction of `max_hp` required for a shotgun / melee / explosive impact to stagger (`UNVERIFIED`).
    pub heavy_impact_threshold_frac: f32,
    /// Stagger interrupt duration on a heavy body/explosive stagger, seconds (`UNVERIFIED`).
    pub body_stagger_sec: f32,
    /// Brief recoil/flinch duration on a critical hit or shotgun stagger, seconds (`UNVERIFIED`).
    pub crit_flinch_sec: f32,
    /// Post-stagger immunity cooldown window preventing infinite stunlock, seconds (`UNVERIFIED`).
    pub immunity_cooldown_sec: f32,
    /// True for bosses, armored heavies, and vehicles with elevated poise and long stagger immunity (`UNVERIFIED`).
    pub high_poise: bool,
}

/// Returns the differentiated [`ArchetypeStaggerProfile`] for an enemy's `(archetype, subtype, is_boss)`
/// (`UNVERIFIED` host stand-in tunings; preserves cooked `StaggeredRestTimeMin = 0.5 s` lower anchor).
pub fn archetype_stagger_profile(
    archetype: WorldEnemyKind,
    subtype: FirstHourEnemySubtype,
    is_boss: bool,
) -> ArchetypeStaggerProfile {
    match subtype {
        // Psychos charge through light body hits (20% HP poise), but stagger briefly on crits & shotgun blasts!
        FirstHourEnemySubtype::BanditPsycho | FirstHourEnemySubtype::SuicidePsycho => ArchetypeStaggerProfile {
            body_threshold_frac: 0.20,
            crit_threshold_frac: 0.01,
            heavy_impact_threshold_frac: 0.10,
            body_stagger_sec: BL2_STAGGER_REST_TIME_MIN_SEC,
            crit_flinch_sec: BL2_STAGGER_REST_TIME_MIN_SEC,
            immunity_cooldown_sec: 2.2,
            high_poise: false,
        },
        FirstHourEnemySubtype::BanditMidget => ArchetypeStaggerProfile {
            body_threshold_frac: 0.14,
            crit_threshold_frac: 0.01,
            heavy_impact_threshold_frac: 0.08,
            body_stagger_sec: 0.55,
            crit_flinch_sec: BL2_STAGGER_REST_TIME_MIN_SEC,
            immunity_cooldown_sec: 1.8,
            high_poise: false,
        },
        FirstHourEnemySubtype::BanditMarauder => ArchetypeStaggerProfile {
            body_threshold_frac: 0.20,
            crit_threshold_frac: 0.08,
            heavy_impact_threshold_frac: 0.14,
            body_stagger_sec: 0.55,
            crit_flinch_sec: BL2_STAGGER_REST_TIME_MIN_SEC,
            immunity_cooldown_sec: 2.4,
            high_poise: false,
        },
        FirstHourEnemySubtype::BanditBruiser | FirstHourEnemySubtype::NomadShieldBearer => ArchetypeStaggerProfile {
            body_threshold_frac: 0.45,
            crit_threshold_frac: 0.25,
            heavy_impact_threshold_frac: 0.32,
            body_stagger_sec: 0.45,
            crit_flinch_sec: 0.45,
            immunity_cooldown_sec: 5.0,
            high_poise: true,
        },
        // Bullymongs shrug off light torso hits, recoil cleanly on face crits to interrupt leaps/rock throws!
        FirstHourEnemySubtype::BullymongMonglet => ArchetypeStaggerProfile {
            body_threshold_frac: 0.18,
            crit_threshold_frac: 0.05,
            heavy_impact_threshold_frac: 0.12,
            body_stagger_sec: 0.55,
            crit_flinch_sec: 0.52,
            immunity_cooldown_sec: 2.2,
            high_poise: false,
        },
        FirstHourEnemySubtype::BullymongBrute => ArchetypeStaggerProfile {
            body_threshold_frac: 0.22,
            crit_threshold_frac: 0.08,
            heavy_impact_threshold_frac: 0.16,
            body_stagger_sec: 0.68,
            crit_flinch_sec: 0.62,
            immunity_cooldown_sec: 2.8,
            high_poise: false,
        },
        // Bosses have elevated thresholds + long stagger cooldown immunity (4.5..5.5 s) so players cannot stunlock!
        FirstHourEnemySubtype::KnuckleDragger => ArchetypeStaggerProfile {
            body_threshold_frac: 0.30,
            crit_threshold_frac: 0.14,
            heavy_impact_threshold_frac: 0.24,
            body_stagger_sec: 0.70,
            crit_flinch_sec: 0.55,
            immunity_cooldown_sec: 4.8,
            high_poise: true,
        },
        FirstHourEnemySubtype::BoomTurret => ArchetypeStaggerProfile {
            body_threshold_frac: 0.40,
            crit_threshold_frac: 0.22,
            heavy_impact_threshold_frac: 0.32,
            body_stagger_sec: 0.50,
            crit_flinch_sec: 0.50,
            immunity_cooldown_sec: 5.2,
            high_poise: true,
        },
        FirstHourEnemySubtype::BoomOnFoot | FirstHourEnemySubtype::BewmGrenadier => ArchetypeStaggerProfile {
            body_threshold_frac: 0.30,
            crit_threshold_frac: 0.16,
            heavy_impact_threshold_frac: 0.24,
            body_stagger_sec: 0.60,
            crit_flinch_sec: 0.52,
            immunity_cooldown_sec: 4.5,
            high_poise: true,
        },
        FirstHourEnemySubtype::CaptainFlynt => ArchetypeStaggerProfile {
            body_threshold_frac: 0.35,
            crit_threshold_frac: 0.18,
            heavy_impact_threshold_frac: 0.28,
            body_stagger_sec: 0.60,
            crit_flinch_sec: 0.50,
            immunity_cooldown_sec: 5.5,
            high_poise: true,
        },
        FirstHourEnemySubtype::BadMaw => ArchetypeStaggerProfile {
            body_threshold_frac: 0.42,
            crit_threshold_frac: 0.20,
            heavy_impact_threshold_frac: 0.32,
            body_stagger_sec: 0.50,
            crit_flinch_sec: 0.50,
            immunity_cooldown_sec: 5.2,
            high_poise: true,
        },
        FirstHourEnemySubtype::BanditTechnical => ArchetypeStaggerProfile {
            body_threshold_frac: 0.65,
            crit_threshold_frac: 0.45,
            heavy_impact_threshold_frac: 0.55,
            body_stagger_sec: 0.40,
            crit_flinch_sec: 0.40,
            immunity_cooldown_sec: 6.0,
            high_poise: true,
        },
        FirstHourEnemySubtype::Standard => {
            let p = archetype.combat_profile();
            let base_imm = if is_boss {
                p.stagger_immunity_sec.max(4.5)
            } else {
                p.stagger_immunity_sec
            };
            match archetype {
                WorldEnemyKind::SkagPup => ArchetypeStaggerProfile {
                    body_threshold_frac: p.stagger_damage_threshold_frac,
                    crit_threshold_frac: 0.05,
                    heavy_impact_threshold_frac: 0.12,
                    body_stagger_sec: p.stagger_duration_sec,
                    crit_flinch_sec: BL2_STAGGER_REST_TIME_MIN_SEC,
                    immunity_cooldown_sec: base_imm,
                    high_poise: is_boss,
                },
                WorldEnemyKind::LoaderBot => ArchetypeStaggerProfile {
                    body_threshold_frac: p.stagger_damage_threshold_frac,
                    crit_threshold_frac: 0.10,
                    heavy_impact_threshold_frac: 0.18,
                    body_stagger_sec: p.stagger_duration_sec,
                    crit_flinch_sec: 0.52,
                    immunity_cooldown_sec: base_imm,
                    high_poise: is_boss,
                },
                _ => ArchetypeStaggerProfile {
                    body_threshold_frac: p.stagger_damage_threshold_frac,
                    crit_threshold_frac: (p.stagger_damage_threshold_frac * 0.5).max(0.05),
                    heavy_impact_threshold_frac: (p.stagger_damage_threshold_frac * 0.7).max(0.10),
                    body_stagger_sec: p.stagger_duration_sec,
                    crit_flinch_sec: p.stagger_duration_sec.min(0.55),
                    immunity_cooldown_sec: base_imm,
                    high_poise: is_boss,
                },
            }
        }
    }
}

/// Evaluates whether an incoming hit of `total_damage` with `impact` triggers stagger or crit-flinch on
/// an enemy with `profile` and `max_hp` (Slag lowers threshold by 25%). Returns `Some(stagger_duration_sec)`
/// when triggered, or `None` when the enemy powers through the hit (`UNVERIFIED` host stand-in).
pub fn evaluate_stagger_trigger(
    profile: ArchetypeStaggerProfile,
    max_hp: f32,
    total_damage: f32,
    is_slagged: bool,
    impact: EnemyHitImpactKind,
) -> Option<f32> {
    if !max_hp.is_finite() || max_hp <= 0.0 || !total_damage.is_finite() || total_damage <= 0.0 {
        return None;
    }
    let slag_scale = if is_slagged { 0.75 } else { 1.0 };
    let (threshold_frac, raw_dur) = match impact {
        EnemyHitImpactKind::BodyHit => (profile.body_threshold_frac, profile.body_stagger_sec),
        EnemyHitImpactKind::CriticalHit => (profile.crit_threshold_frac, profile.crit_flinch_sec),
        EnemyHitImpactKind::ShotgunBlast
        | EnemyHitImpactKind::ExplosiveHeavy
        | EnemyHitImpactKind::MeleeImpact => (profile.heavy_impact_threshold_frac, profile.crit_flinch_sec),
    };
    if !threshold_frac.is_finite() || threshold_frac <= 0.0 {
        return None;
    }
    let threshold = max_hp * threshold_frac * slag_scale;
    if !threshold.is_finite() || total_damage < threshold {
        return None;
    }
    let safe_dur = if raw_dur.is_finite() && raw_dur > 0.0 {
        raw_dur
    } else {
        BL2_STAGGER_REST_TIME_MIN_SEC
    };
    Some(safe_dur.clamp(BL2_STAGGER_REST_TIME_MIN_SEC, BL2_STAGGER_REST_TIME_MAX_SEC))
}

/// Single-call stagger eligibility helper combining alive/phaselock/immunity/mid-leap guards with
/// [`evaluate_stagger_trigger`] for downstream combat callers (`play/combat.rs`; `UNVERIFIED` host stand-in).
pub fn resolve_enemy_stagger_window(
    enemy: &WorldEnemyInstance,
    total_damage: f32,
    impact: EnemyHitImpactKind,
) -> Option<f32> {
    if !enemy.is_alive()
        || enemy.is_phaselocked()
        || enemy.is_stagger_immune()
        || matches!(enemy.combat_action, EnemyCombatAction::Leaping { .. })
    {
        return None;
    }
    evaluate_stagger_trigger(
        enemy.stagger_profile(),
        enemy.max_hp,
        total_damage,
        enemy.is_slagged(),
        impact,
    )
}

/// Cleanly interrupts any active windup, burst, reload, or charge action on `enemy` and transitions it into
/// [`EnemyCombatAction::Staggered`] with post-stagger cooldown immunity (`UNVERIFIED` host stand-in).
/// Returns `true` if an active telegraphed attack windup or burst was interrupted.
pub(super) fn interrupt_enemy_for_stagger(
    enemy: &mut WorldEnemyInstance,
    duration_sec: f32,
    immunity_sec: f32,
) -> bool {
    let dur = if duration_sec.is_finite() && duration_sec > 0.0 {
        duration_sec.clamp(0.10, BL2_STAGGER_REST_TIME_MAX_SEC)
    } else {
        BL2_STAGGER_REST_TIME_MIN_SEC
    };
    let imm = if immunity_sec.is_finite() && immunity_sec >= 0.0 {
        immunity_sec.clamp(0.0, 20.0)
    } else {
        2.0
    };
    let interrupted_windup = enemy.is_winding_up_attack()
        || matches!(
            enemy.combat_action,
            EnemyCombatAction::RangedBurst { .. } | EnemyCombatAction::FlameCloakCharge { .. }
        );
    if matches!(enemy.combat_action, EnemyCombatAction::Leaping { .. }) {
        enemy.airborne = true;
        enemy.vertical_velocity_uu_s = enemy.vertical_velocity_uu_s.min(0.0);
    }
    if (matches!(
        enemy.combat_action,
        EnemyCombatAction::TechnicalVolleyTelegraph { .. } | EnemyCombatAction::TechnicalVulnerable { .. }
    ) || enemy.technical_state.as_ref().is_some_and(|ts| {
        matches!(
            ts.phase,
            TechnicalRaiderPhase::VolleyTelegraph | TechnicalRaiderPhase::VulnerableCooldown
        )
    })) && let Some(ref mut ts) = enemy.technical_state
    {
        ts.phase = TechnicalRaiderPhase::OrbitStrafe;
        ts.rockets_remaining = 0;
        ts.vulnerable_remaining_sec = 0.0;
    }
    enemy.stagger_remaining_sec = dur;
    enemy.stagger_immunity_sec = imm;
    enemy.anim_elapsed_sec = 0.0;
    enemy.burst_shots_remaining = 0;
    enemy.burst_shot_timer_sec = 0.0;
    enemy.reload_remaining_sec = 0.0;
    enemy.attack_cooldown_sec = enemy.attack_cooldown_sec.max(0.25);
    enemy.combat_action = EnemyCombatAction::Staggered { remaining_sec: dur };
    enemy.provoked = true;
    interrupted_windup
}

// ---------------------------------------------------------------------------------------------------------------
// Deterministic Angular Melee Slot Separation & Ranged Mag/Reload Helpers (HOST STAND-IN, UNVERIFIED)
// ---------------------------------------------------------------------------------------------------------------

/// Computes a deterministic angular surround slot around `player_loc` at `ring_radius_uu` for member
/// `slot_index` of a `slot_count`-strong melee rush squad centered around `group_centroid`.
///
/// - Single rusher (`slot_count <= 1`): returns `player_loc` unchanged (straight pursuit).
/// - Multi-rusher squad (`slot_count >= 2`): spreads attackers symmetrically across an arc of width
///   `min((slot_count - 1) * MELEE_ANGULAR_SLOT_STEP_RAD, 0.75 * TAU)` centered on the approach bearing
///   from `player_loc` to `group_centroid`, preventing identical coordinate stacking (`UNVERIFIED`).
/// - Returns `None` on non-finite coordinates, non-positive radius, or empty squad.
pub fn compute_melee_angular_slot(
    player_loc: [f64; 3],
    group_centroid: [f64; 3],
    slot_index: usize,
    slot_count: usize,
    ring_radius_uu: f64,
) -> Option<[f64; 3]> {
    if slot_count == 0
        || !player_loc.iter().all(|c| c.is_finite())
        || !group_centroid.iter().all(|c| c.is_finite())
        || !ring_radius_uu.is_finite()
        || ring_radius_uu <= 0.0
    {
        return None;
    }
    if slot_count == 1 {
        return Some(player_loc);
    }
    let idx = slot_index.min(slot_count - 1);
    let dx = group_centroid[0] - player_loc[0];
    let dy = group_centroid[1] - player_loc[1];
    let base_angle = if dx * dx + dy * dy > 1e-6 {
        atan2_f64(dy, dx)
    } else {
        0.0
    };
    let max_span = std::f64::consts::TAU * 0.75;
    let arc_span = (((slot_count - 1) as f64) * MELEE_ANGULAR_SLOT_STEP_RAD).min(max_span);
    let frac = (idx as f64) / ((slot_count - 1) as f64);
    let slot_angle = base_angle - 0.5 * arc_span + frac * arc_span;
    if !slot_angle.is_finite() {
        return None;
    }
    let sx = player_loc[0] + cos_f64(slot_angle) * ring_radius_uu;
    let sy = player_loc[1] + sin_f64(slot_angle) * ring_radius_uu;
    if !(sx.is_finite() && sy.is_finite()) {
        return None;
    }
    Some([sx, sy, player_loc[2]])
}

/// Default magazine round capacity for ranged enemy archetypes (`0` for pure melee or turret/vehicle phases;
/// `UNVERIFIED` host stand-in).
pub const fn default_mag_capacity_for_enemy(
    archetype: WorldEnemyKind,
    subtype: FirstHourEnemySubtype,
) -> u32 {
    match subtype {
        FirstHourEnemySubtype::BanditMarauder => MARAUDER_MAG_CAPACITY,
        FirstHourEnemySubtype::BanditBruiser
        | FirstHourEnemySubtype::NomadShieldBearer
        | FirstHourEnemySubtype::BadMaw => BRUISER_MAG_CAPACITY,
        FirstHourEnemySubtype::CaptainFlynt
        | FirstHourEnemySubtype::BewmGrenadier
        | FirstHourEnemySubtype::BoomOnFoot => BOSS_RANGED_MAG_CAPACITY,
        FirstHourEnemySubtype::BanditTechnical | FirstHourEnemySubtype::BoomTurret => 0,
        FirstHourEnemySubtype::BanditPsycho
        | FirstHourEnemySubtype::SuicidePsycho
        | FirstHourEnemySubtype::BanditMidget
        | FirstHourEnemySubtype::BullymongMonglet
        | FirstHourEnemySubtype::BullymongBrute
        | FirstHourEnemySubtype::KnuckleDragger => 0,
        FirstHourEnemySubtype::Standard => match archetype {
            WorldEnemyKind::MarauderRanged => MARAUDER_MAG_CAPACITY,
            WorldEnemyKind::LoaderBot => LOADER_MAG_CAPACITY,
            WorldEnemyKind::BossBoomBewm | WorldEnemyKind::BossCaptainFlynt => BOSS_RANGED_MAG_CAPACITY,
            _ => 0,
        },
    }
}

/// Default cover-reload pause duration in seconds for magazine-bearing ranged enemies (`UNVERIFIED`).
pub const fn default_reload_duration_sec(
    archetype: WorldEnemyKind,
    subtype: FirstHourEnemySubtype,
) -> f32 {
    match subtype {
        FirstHourEnemySubtype::BanditBruiser
        | FirstHourEnemySubtype::NomadShieldBearer
        | FirstHourEnemySubtype::BadMaw => BRUISER_RELOAD_IN_COVER_SEC,
        FirstHourEnemySubtype::BanditMarauder => MARAUDER_RELOAD_IN_COVER_SEC,
        FirstHourEnemySubtype::CaptainFlynt
        | FirstHourEnemySubtype::BewmGrenadier
        | FirstHourEnemySubtype::BoomOnFoot => 1.45,
        _ => match archetype {
            WorldEnemyKind::LoaderBot => 1.75,
            WorldEnemyKind::MarauderRanged => MARAUDER_RELOAD_IN_COVER_SEC,
            _ => 1.50,
        },
    }
}
