use super::*;

// ------------------------------------------------------------------------------------------------ Part 2: Range Combatants

/// Elemental damage categories supported by [`SanctuaryRangeCombatState`] (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DamageElement {
    #[default]
    Kinetic,
    Fire,
    Shock,
    Corrosive,
    Explosive,
    Slag,
}

impl DamageElement {
    /// Parses a weapon-card / UI element label into a [`DamageElement`] (`UNVERIFIED` host stand-in).
    pub fn from_card_element(opt: Option<&str>) -> Self {
        let Some(raw) = opt else {
            return Self::Kinetic;
        };
        let norm = raw.trim().to_ascii_lowercase();
        if norm.is_empty() {
            return Self::Kinetic;
        }
        if norm.contains("fire") || norm.contains("incendiary") || norm.contains("burn") {
            Self::Fire
        } else if norm.contains("shock") || norm.contains("electric") || norm.contains("lightning") {
            Self::Shock
        } else if norm.contains("corros") || norm.contains("acid") {
            Self::Corrosive
        } else if norm.contains("explos") || norm.contains("blast") {
            Self::Explosive
        } else if norm.contains("slag") {
            Self::Slag
        } else {
            Self::Kinetic
        }
    }

    /// sRGB `[0..1]` accent color used for floating damage numbers and VFX (`UNVERIFIED` host stand-in).
    pub const fn color_rgb(self) -> [f32; 3] {
        match self {
            Self::Kinetic => [0.95, 0.95, 0.95],
            Self::Fire => [1.0, 0.42, 0.12],
            Self::Shock => [0.35, 0.72, 1.0],
            Self::Corrosive => [0.42, 0.95, 0.25],
            Self::Explosive => [1.0, 0.85, 0.22],
            Self::Slag => [0.78, 0.28, 1.0],
        }
    }

    /// Elemental effectiveness multiplier against an active enemy shield (`UNVERIFIED` host stand-in).
    pub const fn multiplier_vs_shield(self) -> f64 {
        match self {
            Self::Fire => 0.75,
            Self::Shock => 2.0,
            Self::Corrosive => 0.75,
            Self::Explosive => 0.8,
            Self::Kinetic | Self::Slag => 1.0,
        }
    }

    /// Elemental effectiveness multiplier against an enemy health surface (`UNVERIFIED` host stand-in).
    pub const fn multiplier_vs_armor_kind(self, kind: EnemyArmorKind) -> f64 {
        match kind {
            EnemyArmorKind::Shielded => self.multiplier_vs_shield(),
            EnemyArmorKind::Flesh => match self {
                Self::Fire => 1.5,
                Self::Kinetic | Self::Shock | Self::Corrosive | Self::Explosive | Self::Slag => 1.0,
            },
            EnemyArmorKind::Armored => match self {
                Self::Fire => 0.75,
                Self::Corrosive => 1.5,
                Self::Kinetic | Self::Shock | Self::Explosive | Self::Slag => 1.0,
            },
        }
    }
}

/// Primary defense surface of a [`SanctuaryRangeCombatant`] (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EnemyArmorKind {
    #[default]
    Flesh,
    Shielded,
    Armored,
}

/// Bounded locomotion behavior for a [`SanctuaryRangeCombatant`] during [`SanctuaryRangeCombatState::step`]
/// (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EnemyAiBehavior {
    /// Holds position without patrol or strafe movement (default for firing-range dummies).
    #[default]
    StationaryDummy,
    /// Oscillates laterally around the line of sight to Maya within a finite tether radius.
    SkirmisherStrafe,
    /// Closes horizontally toward Maya up to [`DEFAULT_RUSHER_STANDOFF_UU`] within a finite tether radius.
    RusherChase,
    /// Patrols smoothly along a bounded loop around `spawn_location` within its finite tether radius (`UNVERIFIED`).
    Patrol,
}

/// Dynamic enemy encounter combat AI phase (`UNVERIFIED` host stand-in for BL2's stock AI tree;
/// informed by `docs/verification/NATIVE_AI_LEAP_THROW.md` and `docs/verification/COMBAT_RANGE.md`).
///
/// AI-assisted (Antigravity / Gemini).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EnemyBehaviorPhase {
    #[default]
    Idle,
    Chasing,
    MeleeWindup,
    MeleeStrike,
    Leaping,
    ThrowingRock,
    Staggered,
    PhaselockLifted,
    Dying,
    Dead,
}

/// Maps an [`EnemyBehaviorPhase`] onto the corresponding [`EnemyAnimClipKind`] for skeletal
/// `AnimSequence` playback (`UNVERIFIED` host mapping).
///
/// AI-assisted (Antigravity / Gemini).
pub const fn enemy_anim_clip(phase: EnemyBehaviorPhase) -> EnemyAnimClipKind {
    match phase {
        EnemyBehaviorPhase::Idle => EnemyAnimClipKind::Idle,
        EnemyBehaviorPhase::Chasing => EnemyAnimClipKind::Run,
        EnemyBehaviorPhase::MeleeWindup => EnemyAnimClipKind::MeleeWindup,
        EnemyBehaviorPhase::MeleeStrike => EnemyAnimClipKind::MeleeStrike,
        EnemyBehaviorPhase::Leaping => EnemyAnimClipKind::Leap,
        EnemyBehaviorPhase::ThrowingRock => EnemyAnimClipKind::ThrowRock,
        EnemyBehaviorPhase::Staggered => EnemyAnimClipKind::HitStagger,
        EnemyBehaviorPhase::PhaselockLifted => EnemyAnimClipKind::PhaselockLifted,
        EnemyBehaviorPhase::Dying | EnemyBehaviorPhase::Dead => EnemyAnimClipKind::Death,
    }
}

/// Active elemental damage-over-time state for one channel (Burn, Electrocute, or Corrode;
/// `UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ActiveElementalDot {
    pub dps: f64,
    pub remaining_sec: f32,
    pub tick_accum_sec: f32,
}

impl ActiveElementalDot {
    /// True when the DoT has positive finite DPS and positive remaining duration.
    pub fn is_active(&self) -> bool {
        self.dps.is_finite()
            && self.dps > 0.0
            && self.remaining_sec.is_finite()
            && self.remaining_sec > 0.0
    }

    /// Sanitizes DPS, remaining time, and tick accumulator to finite bounded values.
    pub fn sanitized(self) -> Self {
        if !self.dps.is_finite()
            || self.dps <= 0.0
            || !self.remaining_sec.is_finite()
            || self.remaining_sec <= 0.0
        {
            return Self::default();
        }
        let dps = self.dps.clamp(0.0, MAX_DOT_DPS);
        let remaining_sec = self.remaining_sec.clamp(0.0, MAX_DOT_DURATION_SEC);
        let tick_accum_sec = if self.tick_accum_sec.is_finite() && self.tick_accum_sec >= 0.0 {
            self.tick_accum_sec.min(DOT_TICK_INTERVAL_SEC)
        } else {
            0.0
        };
        Self {
            dps,
            remaining_sec,
            tick_accum_sec,
        }
    }

    /// Refreshes or applies a DoT channel without discarding existing tick progress.
    fn apply_or_refresh(&mut self, dps: f64, duration_sec: f32) {
        if !dps.is_finite() || dps <= 0.0 || !duration_sec.is_finite() || duration_sec <= 0.0 {
            return;
        }
        let clean_dps = dps.clamp(0.0, MAX_DOT_DPS);
        let clean_dur = duration_sec.clamp(0.0, MAX_DOT_DURATION_SEC);
        if self.is_active() {
            self.dps = self.dps.max(clean_dps);
            self.remaining_sec = self.remaining_sec.max(clean_dur).min(MAX_DOT_DURATION_SEC);
        } else {
            self.dps = clean_dps;
            self.remaining_sec = clean_dur;
            self.tick_accum_sec = 0.0;
        }
    }
}

/// Floating damage event emitted by direct hits and periodic DoT ticks for HUD / `PlayDrawer`
/// floating numbers (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct CombatDamageEvent {
    pub target_id: String,
    pub world_pos: [f32; 3],
    pub amount: f32,
    pub element: DamageElement,
    pub is_critical: bool,
    pub is_dot: bool,
    pub killed: bool,
    pub shield_broken: bool,
    pub age_sec: f32,
}

/// Overhead enemy health/shield bar and elemental status snapshot for `PlayDrawer` rendering
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct EnemyHealthBarSnapshot {
    pub actor_id: String,
    pub display_name: String,
    pub level: u32,
    pub world_head_pos: [f32; 3],
    pub health_frac: f32,
    pub shield_frac: f32,
    pub has_shield: bool,
    pub slagged: bool,
    pub burning: bool,
    pub electrocuted: bool,
    pub corroding: bool,
    pub phaselocked: bool,
}

/// One hostile attack emitted by an alive hostile [`SanctuaryRangeCombatant`] during
/// [`SanctuaryRangeCombatState::step`] for Wave 2 routing into `HostPlayDownRuntime`.
#[derive(Debug, Clone, PartialEq)]
pub struct RangeHostileAttack {
    pub source_id: String,
    pub source_name: String,
    pub damage: f32,
}

/// Kill event returned by [`SanctuaryRangeCombatState::apply_damage_by_path`] (and queued on
/// elemental / DoT kills via [`SanctuaryRangeCombatState::drain_kill_events`]) when a combatant's
/// HP crosses `<= 0.0`.
#[derive(Debug, Clone, PartialEq)]
pub struct RangeKillEvent {
    pub path: String,
    pub name: String,
    pub location: [f64; 3],
    pub was_fire: bool,
    pub spawn_loot_drop: bool,
    /// Primary damage element that delivered the killing blow (`UNVERIFIED` host stand-in).
    pub killing_element: DamageElement,
    /// True when the combatant had active Slag amplification at the instant of death (`UNVERIFIED`).
    pub was_slagged_at_death: bool,
}

/// Convenience alias for [`SanctuaryRangeCombatant`].
pub type SanctuaryCombatant = SanctuaryRangeCombatant;

/// Convenience alias for [`SanctuaryRangeCombatant`] used by outdoor encounter and action-skill callers.
pub type RangeTarget = SanctuaryRangeCombatant;

/// Convenience alias for [`SanctuaryRangeCombatState`] used by outdoor encounter and action-skill callers.
pub type SanctuaryRangeState = SanctuaryRangeCombatState;

/// Returns `true` when `id` names a friendly Sanctuary hub NPC (Marcus, Roland, Lilith, Moxxi,
/// Scooter, Dr. Zed, Tannis, Claptrap, Crazy Earl, Sir Hammerlock, or Michael Mamaril) that must
/// never take damage, status effects, stagger, Phaselock, or death in Sanctuary (`UNVERIFIED`
/// safe-hub invariant; firing-range target dummies are explicitly excluded so range tests work).
pub fn is_sanctuary_friendly_npc_id(id: &str) -> bool {
    let trimmed = id.trim();
    if trimmed.is_empty()
        || trimmed == RANGE_TARGET_DUMMY_ID
        || RockPaperGenocideElement::is_trial_dummy_id(trimmed)
    {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    if low.contains("targetdummy") || low.contains("target_dummy") || low.contains("rangedummy") {
        return false;
    }
    SanctuaryHubNpcKind::from_actor_hint(trimmed).is_some() || low.contains("mamaril")
}

/// Returns `true` when `hit_pos` falls within the top [`HEADSHOT_TOP_FRACTION`] (~25%) of
/// `combatant`'s capsule height above `location[2]` and within its horizontal capsule radius
/// (`UNVERIFIED` host stand-in).
pub fn is_headshot_hit(combatant: &SanctuaryRangeCombatant, hit_pos: [f64; 3]) -> bool {
    if !combatant.alive || !all_finite_v3(combatant.location) || !all_finite_v3(hit_pos) {
        return false;
    }
    let half_h = sanitize_positive_f64(
        combatant.capsule_half_height_uu,
        DEFAULT_COMBATANT_CAPSULE_HALF_HEIGHT_UU,
    );
    let radius = sanitize_positive_f64(
        combatant.capsule_radius_uu,
        DEFAULT_COMBATANT_CAPSULE_RADIUS_UU,
    );
    let top_z = combatant.location[2] + half_h;
    let total_height = 2.0 * half_h;
    let head_min_z = top_z - HEADSHOT_TOP_FRACTION * total_height;
    if hit_pos[2] < head_min_z || hit_pos[2] > top_z + 1.0e-3 {
        return false;
    }
    let dx = hit_pos[0] - combatant.location[0];
    let dy = hit_pos[1] - combatant.location[1];
    let horiz_sq = dx * dx + dy * dy;
    let max_r = radius + 1.0;
    horiz_sq.is_finite() && horiz_sq <= max_r * max_r
}

/// Returns `true` when `hit_pos` falls within an enemy's head/critical zone: the top
/// [`HEADSHOT_TOP_FRACTION`] (25%) of `enemy_height` above `enemy_pos[2]` and within the horizontal
/// critical radius (`max(DEFAULT_COMBATANT_CAPSULE_RADIUS_UU, 0.30 * enemy_height)`), with strict
/// NaN/Inf and non-positive height guards (`UNVERIFIED` host stand-in).
///
/// AI-assisted (Antigravity / Gemini).
pub fn is_crit_hit_position(enemy_pos: [f32; 3], enemy_height: f32, hit_pos: [f32; 3]) -> bool {
    if !all_finite_v3_f32(enemy_pos)
        || !all_finite_v3_f32(hit_pos)
        || !enemy_height.is_finite()
        || enemy_height <= 0.0
    {
        return false;
    }
    let dz = hit_pos[2] - enemy_pos[2];
    let head_min_dz = enemy_height * (1.0 - HEADSHOT_TOP_FRACTION as f32);
    if !dz.is_finite() || dz < head_min_dz || dz > enemy_height + 1.0e-3 {
        return false;
    }
    let dx = hit_pos[0] - enemy_pos[0];
    let dy = hit_pos[1] - enemy_pos[1];
    let horiz_sq = dx * dx + dy * dy;
    let max_r = (enemy_height * 0.30).max(DEFAULT_COMBATANT_CAPSULE_RADIUS_UU as f32);
    horiz_sq.is_finite() && horiz_sq <= max_r * max_r
}

/// One interactive firing-range combatant (`RangeTargetDummy` or hostile `RangeSkirmisher`;
/// `UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryRangeCombatant {
    pub id: String,
    pub name: String,
    pub location: [f64; 3],
    pub yaw_rad: f32,
    pub hp: f64,
    pub max_hp: f64,
    pub alive: bool,
    pub hostile: bool,
    /// Explicit offensive-capability guard (`false` for all Sanctuary firing-range target dummies
    /// so safe-hub targets can never shoot back; `UNVERIFIED` host invariant).
    pub can_attack: bool,
    pub attack_cooldown_sec: f32,
    pub attack_interval_sec: f32,
    pub attack_damage: f32,
    pub attack_range_uu: f64,
    pub loot_dropped: bool,
    /// Optional shield pool (`0.0` by default; opt-in via [`Self::with_shield`]; `UNVERIFIED`).
    pub max_shield: f64,
    pub shield: f64,
    pub shield_recharge_delay_sec: f32,
    pub shield_recharge_rate: f64,
    pub shield_delay_remaining_sec: f32,
    /// Underlying armor surface for elemental effectiveness (`UNVERIFIED`).
    pub armor_kind: EnemyArmorKind,
    /// Display level for overhead health bars (`UNVERIFIED`).
    pub level: u32,
    /// Active elemental DoTs and Slag debuff (`UNVERIFIED`).
    pub burn_dot: ActiveElementalDot,
    pub electrocute_dot: ActiveElementalDot,
    pub corrode_dot: ActiveElementalDot,
    pub slag_remaining_sec: f32,
    /// Remaining headshot hit-react stagger pausing attack windup and locomotion (`UNVERIFIED`).
    pub stagger_sec: f32,
    /// When `true`, locomotion and hostile attacks are paused (`UNVERIFIED`).
    pub phaselocked: bool,
    /// Bounded AI locomotion profile (`UNVERIFIED`).
    pub ai_behavior: EnemyAiBehavior,
    /// Anchor position used to enforce [`Self::tether_radius_uu`] (`UNVERIFIED`).
    pub spawn_location: [f64; 3],
    /// Maximum horizontal wander radius around [`Self::spawn_location`] in Unreal units (`UNVERIFIED`).
    pub tether_radius_uu: f64,
    /// Horizontal strafe/chase speed in Unreal units per second (`UNVERIFIED`).
    pub move_speed_uu_per_sec: f64,
    /// Internal phase accumulator (seconds) for smooth strafe oscillation (`UNVERIFIED`).
    pub ai_phase_sec: f32,
    /// Pawn collision capsule half-height in Unreal units for headshot and overhead-bar math (`UNVERIFIED`).
    pub capsule_half_height_uu: f64,
    /// Pawn collision capsule radius in Unreal units for headshot math (`UNVERIFIED`).
    pub capsule_radius_uu: f64,
    /// Current dynamic combat AI behavior phase (`UNVERIFIED` host stand-in).
    pub behavior_phase: EnemyBehaviorPhase,
    /// Elapsed seconds in [`Self::behavior_phase`], used to drive skeletal combat clip time (`UNVERIFIED`).
    pub phase_elapsed_s: f32,
    /// Horizontal aggro detection radius in Unreal units (`UNVERIFIED` host stand-in).
    pub aggro_radius_uu: f64,
    /// Instantaneous chase/leap velocity vector `[vx, vy, vz]` in uu/s (`UNVERIFIED` host stand-in).
    pub chase_velocity: [f64; 3],
    /// Close-melee engagement range in Unreal units (`UNVERIFIED` host stand-in).
    pub melee_range_uu: f64,
    /// Windup duration in seconds before transitioning to [`EnemyBehaviorPhase::MeleeStrike`] (`UNVERIFIED`).
    pub melee_windup_sec: f32,
    /// Active strike window duration in seconds (`UNVERIFIED` host stand-in).
    pub melee_strike_sec: f32,
    /// Tracks whether the current strike/leap/throw phase has already delivered its hit (`UNVERIFIED`).
    pub strike_damage_delivered: bool,
    /// Enables Bullymong leap attacks in [`BULLYMONG_LEAP_MIN_RANGE_UU`]..=[`BULLYMONG_LEAP_MAX_RANGE_UU`] (`UNVERIFIED`).
    pub can_leap: bool,
    /// Enables Bullymong rock throws in [`BULLYMONG_THROW_MIN_RANGE_UU`]..=[`BULLYMONG_THROW_MAX_RANGE_UU`] (`UNVERIFIED`).
    pub can_throw_rock: bool,
    /// Remaining cooldown in seconds before the next leap (`UNVERIFIED` host stand-in).
    pub leap_cooldown_sec: f32,
    /// Cooldown duration reset after a leap finishes (`UNVERIFIED` host stand-in).
    pub leap_cooldown_interval_sec: f32,
    /// Remaining cooldown in seconds before the next rock throw (`UNVERIFIED` host stand-in).
    pub throw_rock_cooldown_sec: f32,
    /// Cooldown duration reset after a rock throw finishes (`UNVERIFIED` host stand-in).
    pub throw_rock_cooldown_interval_sec: f32,
    /// Elapsed seconds since entering [`EnemyBehaviorPhase::Dying`] (`UNVERIFIED` host stand-in).
    pub death_elapsed_s: f32,
    /// Duration of [`EnemyBehaviorPhase::Dying`] before settling in [`EnemyBehaviorPhase::Dead`] (`UNVERIFIED`).
    pub death_duration_sec: f32,
    /// When `true`, drives full aggro -> chase -> melee windup/strike + Bullymong leap/throw phase machine
    /// instead of legacy ranged skirmisher cadence (`UNVERIFIED` host stand-in).
    pub melee_combat_ai: bool,
    /// Optional automatic respawn delay in seconds after death (`None` = stay dead;
    /// `Some(DEFAULT_RANGE_DUMMY_RESPAWN_SEC)` for auto-respawning firing-range dummies;
    /// `COMBAT_RANGE.md`, `UNVERIFIED` host stand-in).
    pub respawn_delay_sec: Option<f32>,
    /// Remaining seconds until automatic respawn while dead (`UNVERIFIED` host stand-in).
    pub respawn_remaining_sec: f32,
    /// Number of times this combatant has respawned cleanly (`UNVERIFIED` host telemetry).
    pub respawn_count: u32,
    /// When `true` (`COMBAT_RANGE.md` `invulnerable` mode), hits and elemental DoTs record damage
    /// numbers and feedback without reducing HP or shield (`UNVERIFIED` host stand-in).
    pub invulnerable: bool,
    /// Total direct + DoT hits registered on this combatant (`UNVERIFIED` host telemetry).
    pub hits_registered: u64,
    /// Cumulative finite damage applied to this combatant across its lifetime (`UNVERIFIED`).
    pub total_damage_taken: f64,
}

impl SanctuaryRangeCombatant {
    /// Creates a non-hostile firing-range target dummy at `location` (`UNVERIFIED` host defaults).
    pub fn new_target_dummy(location: [f64; 3]) -> Self {
        let loc = sanitize_v3(location, DEFAULT_RANGE_CENTER);
        Self {
            id: RANGE_TARGET_DUMMY_ID.to_string(),
            name: RANGE_TARGET_DUMMY_NAME.to_string(),
            location: loc,
            yaw_rad: 0.0,
            hp: DEFAULT_RANGE_DUMMY_HP,
            max_hp: DEFAULT_RANGE_DUMMY_HP,
            alive: true,
            hostile: false,
            can_attack: false,
            attack_cooldown_sec: 0.0,
            attack_interval_sec: 0.0,
            attack_damage: 0.0,
            attack_range_uu: 0.0,
            loot_dropped: false,
            max_shield: 0.0,
            shield: 0.0,
            shield_recharge_delay_sec: DEFAULT_SHIELD_RECHARGE_DELAY_SEC,
            shield_recharge_rate: DEFAULT_SHIELD_RECHARGE_RATE_PER_SEC,
            shield_delay_remaining_sec: 0.0,
            armor_kind: EnemyArmorKind::Flesh,
            level: DEFAULT_COMBATANT_LEVEL,
            burn_dot: ActiveElementalDot::default(),
            electrocute_dot: ActiveElementalDot::default(),
            corrode_dot: ActiveElementalDot::default(),
            slag_remaining_sec: 0.0,
            stagger_sec: 0.0,
            phaselocked: false,
            ai_behavior: EnemyAiBehavior::StationaryDummy,
            spawn_location: loc,
            tether_radius_uu: DEFAULT_AI_TETHER_RADIUS_UU,
            move_speed_uu_per_sec: 0.0,
            ai_phase_sec: 0.0,
            capsule_half_height_uu: DEFAULT_COMBATANT_CAPSULE_HALF_HEIGHT_UU,
            capsule_radius_uu: DEFAULT_COMBATANT_CAPSULE_RADIUS_UU,
            behavior_phase: EnemyBehaviorPhase::Idle,
            phase_elapsed_s: 0.0,
            aggro_radius_uu: 0.0,
            chase_velocity: [0.0; 3],
            melee_range_uu: DEFAULT_MELEE_RANGE_UU,
            melee_windup_sec: DEFAULT_MELEE_WINDUP_SEC,
            melee_strike_sec: DEFAULT_MELEE_STRIKE_SEC,
            strike_damage_delivered: false,
            can_leap: false,
            can_throw_rock: false,
            leap_cooldown_sec: 0.0,
            leap_cooldown_interval_sec: DEFAULT_LEAP_COOLDOWN_SEC,
            throw_rock_cooldown_sec: 0.0,
            throw_rock_cooldown_interval_sec: DEFAULT_THROW_ROCK_COOLDOWN_SEC,
            death_elapsed_s: 0.0,
            death_duration_sec: DEFAULT_DEATH_ANIM_DURATION_SEC,
            melee_combat_ai: false,
            respawn_delay_sec: None,
            respawn_remaining_sec: 0.0,
            respawn_count: 0,
            invulnerable: false,
            hits_registered: 0,
            total_damage_taken: 0.0,
        }
    }

    /// Creates a hostile firing-range skirmisher at `location` (`UNVERIFIED` host defaults).
    pub fn new_hostile_skirmisher(location: [f64; 3]) -> Self {
        let loc = sanitize_v3(location, DEFAULT_RANGE_CENTER);
        Self {
            id: RANGE_SKIRMISHER_ID.to_string(),
            name: RANGE_SKIRMISHER_NAME.to_string(),
            location: loc,
            yaw_rad: 0.0,
            hp: DEFAULT_RANGE_SKIRMISHER_HP,
            max_hp: DEFAULT_RANGE_SKIRMISHER_HP,
            alive: true,
            hostile: true,
            can_attack: true,
            attack_cooldown_sec: DEFAULT_SKIRMISHER_ATTACK_INTERVAL_SEC,
            attack_interval_sec: DEFAULT_SKIRMISHER_ATTACK_INTERVAL_SEC,
            attack_damage: DEFAULT_SKIRMISHER_ATTACK_DAMAGE,
            attack_range_uu: DEFAULT_SKIRMISHER_ATTACK_RANGE_UU,
            loot_dropped: false,
            max_shield: 0.0,
            shield: 0.0,
            shield_recharge_delay_sec: DEFAULT_SHIELD_RECHARGE_DELAY_SEC,
            shield_recharge_rate: DEFAULT_SHIELD_RECHARGE_RATE_PER_SEC,
            shield_delay_remaining_sec: 0.0,
            armor_kind: EnemyArmorKind::Flesh,
            level: DEFAULT_COMBATANT_LEVEL,
            burn_dot: ActiveElementalDot::default(),
            electrocute_dot: ActiveElementalDot::default(),
            corrode_dot: ActiveElementalDot::default(),
            slag_remaining_sec: 0.0,
            stagger_sec: 0.0,
            phaselocked: false,
            ai_behavior: EnemyAiBehavior::SkirmisherStrafe,
            spawn_location: loc,
            tether_radius_uu: DEFAULT_AI_TETHER_RADIUS_UU,
            move_speed_uu_per_sec: DEFAULT_AI_MOVE_SPEED_UU_PER_SEC,
            ai_phase_sec: 0.0,
            capsule_half_height_uu: DEFAULT_COMBATANT_CAPSULE_HALF_HEIGHT_UU,
            capsule_radius_uu: DEFAULT_COMBATANT_CAPSULE_RADIUS_UU,
            behavior_phase: EnemyBehaviorPhase::Idle,
            phase_elapsed_s: 0.0,
            aggro_radius_uu: DEFAULT_AI_AGGRO_RADIUS_UU,
            chase_velocity: [0.0; 3],
            melee_range_uu: DEFAULT_MELEE_RANGE_UU,
            melee_windup_sec: DEFAULT_MELEE_WINDUP_SEC,
            melee_strike_sec: DEFAULT_MELEE_STRIKE_SEC,
            strike_damage_delivered: false,
            can_leap: false,
            can_throw_rock: false,
            leap_cooldown_sec: 0.0,
            leap_cooldown_interval_sec: DEFAULT_LEAP_COOLDOWN_SEC,
            throw_rock_cooldown_sec: 0.0,
            throw_rock_cooldown_interval_sec: DEFAULT_THROW_ROCK_COOLDOWN_SEC,
            death_elapsed_s: 0.0,
            death_duration_sec: DEFAULT_DEATH_ANIM_DURATION_SEC,
            melee_combat_ai: false,
            respawn_delay_sec: None,
            respawn_remaining_sec: 0.0,
            respawn_count: 0,
            invulnerable: false,
            hits_registered: 0,
            total_damage_taken: 0.0,
        }
    }

    /// Creates a strictly non-hostile firing-range target dummy configured for one of Marcus's four
    /// elemental Rock, Paper, Genocide trials (`Fire` = Flesh, `Shock` = Shielded, `Corrosive` =
    /// Armored, `Slag` = Flesh; `hostile = false`, `can_attack = false`, `UNVERIFIED` host stand-in).
    pub fn new_elemental_trial_dummy(
        trial: RockPaperGenocideElement,
        location: [f64; 3],
    ) -> Self {
        let mut dummy = Self::new_target_dummy(location);
        dummy.id = trial.dummy_id().to_string();
        dummy.name = trial.dummy_name().to_string();
        dummy.armor_kind = trial.dummy_armor_kind();
        dummy.hostile = false;
        dummy.can_attack = false;
        dummy.ai_behavior = EnemyAiBehavior::StationaryDummy;
        let hp = trial.dummy_hp();
        dummy.hp = hp;
        dummy.max_hp = hp;
        let shield = trial.dummy_shield_capacity();
        if shield > 0.0 {
            dummy = dummy.with_shield(shield);
        }
        dummy
    }

    /// True when this combatant is a strictly non-hostile target dummy that can never attack the
    /// player (`!self.hostile && !self.can_attack`; `UNVERIFIED` safe-hub invariant).
    pub const fn is_non_hostile_dummy(&self) -> bool {
        !self.hostile && !self.can_attack
    }

    /// True when this combatant represents a friendly Sanctuary hub NPC that is permanently immune
    /// to damage, status effects, stagger, Phaselock, and death (`UNVERIFIED` safe-hub invariant).
    pub fn is_friendly_npc(&self) -> bool {
        !self.hostile && is_sanctuary_friendly_npc_id(&self.id)
    }

    /// Creates a dynamic melee/Bullymong enemy combatant using the full [`EnemyBehaviorPhase`] state
    /// machine (aggro -> chase -> melee windup/strike, leap, and rock throw; `UNVERIFIED` host stand-in).
    ///
    /// AI-assisted (Antigravity / Gemini).
    pub fn new_bullymong_enemy(
        id: impl Into<String>,
        name: impl Into<String>,
        location: [f64; 3],
    ) -> Self {
        let mut c = Self::new_hostile_skirmisher(location)
            .with_ai_behavior(EnemyAiBehavior::RusherChase)
            .with_move_speed(DEFAULT_BULLYMONG_RUN_SPEED_UU_PER_SEC)
            .with_tether_radius(0.0)
            .with_aggro_radius(2400.0)
            .with_bullymong_abilities(true, true)
            .with_dynamic_combat_ai(true);
        c.id = id.into();
        c.name = name.into();
        c.attack_cooldown_sec = 0.0;
        c.attack_interval_sec = 1.222;
        c.attack_range_uu = BULLYMONG_THROW_MAX_RANGE_UU;
        c
    }

    /// Opt-in builder setting maximum and current shield capacity (`UNVERIFIED` host stand-in).
    pub fn with_shield(mut self, max_shield: f64) -> Self {
        let clean = sanitize_non_negative_f64(max_shield, 0.0);
        self.max_shield = clean;
        self.shield = if self.alive { clean } else { 0.0 };
        self.shield_delay_remaining_sec = 0.0;
        self
    }

    /// Configures shield recharge delay (seconds) and recharge rate (points/sec; `UNVERIFIED`).
    pub fn with_shield_recharge(mut self, delay_sec: f32, rate_per_sec: f64) -> Self {
        self.shield_recharge_delay_sec =
            sanitize_non_negative_f32(delay_sec, DEFAULT_SHIELD_RECHARGE_DELAY_SEC);
        self.shield_recharge_rate =
            sanitize_non_negative_f64(rate_per_sec, DEFAULT_SHIELD_RECHARGE_RATE_PER_SEC);
        self
    }

    /// Opt-in builder selecting the combatant's elemental armor surface (`UNVERIFIED`).
    pub fn with_armor(mut self, kind: EnemyArmorKind) -> Self {
        self.armor_kind = kind;
        self
    }

    /// Opt-in builder selecting bounded AI locomotion behavior (`UNVERIFIED`).
    pub fn with_ai_behavior(mut self, behavior: EnemyAiBehavior) -> Self {
        self.ai_behavior = behavior;
        if behavior != EnemyAiBehavior::StationaryDummy && self.move_speed_uu_per_sec <= 0.0 {
            self.move_speed_uu_per_sec = DEFAULT_AI_MOVE_SPEED_UU_PER_SEC;
        }
        self
    }

    /// Opt-in builder setting the horizontal tether radius around `spawn_location` (`UNVERIFIED`).
    pub fn with_tether_radius(mut self, radius_uu: f64) -> Self {
        self.tether_radius_uu = sanitize_non_negative_f64(radius_uu, DEFAULT_AI_TETHER_RADIUS_UU);
        self
    }

    /// Opt-in builder setting horizontal strafe/chase speed (`UNVERIFIED`).
    pub fn with_move_speed(mut self, speed_uu_per_sec: f64) -> Self {
        self.move_speed_uu_per_sec =
            sanitize_non_negative_f64(speed_uu_per_sec, DEFAULT_AI_MOVE_SPEED_UU_PER_SEC);
        self
    }

    /// Opt-in builder setting display level for overhead health bars (`UNVERIFIED`).
    pub fn with_level(mut self, level: u32) -> Self {
        self.level = level.max(1);
        self
    }

    /// Opt-in builder setting initial Phaselock state (`UNVERIFIED`).
    pub fn with_phaselocked(mut self, phaselocked: bool) -> Self {
        self.phaselocked = self.alive && phaselocked;
        if self.phaselocked {
            self.behavior_phase = EnemyBehaviorPhase::PhaselockLifted;
            self.phase_elapsed_s = 0.0;
            self.chase_velocity = [0.0; 3];
            self.strike_damage_delivered = false;
        }
        self
    }

    /// Opt-in builder enabling the full dynamic [`EnemyBehaviorPhase`] melee/leap/throw state machine
    /// (`UNVERIFIED` host stand-in).
    pub fn with_dynamic_combat_ai(mut self, enabled: bool) -> Self {
        self.melee_combat_ai = enabled;
        if enabled && self.move_speed_uu_per_sec <= 0.0 {
            self.move_speed_uu_per_sec = DEFAULT_BULLYMONG_RUN_SPEED_UU_PER_SEC;
        }
        self
    }

    /// Opt-in builder setting the horizontal aggro radius in Unreal units (`UNVERIFIED`).
    pub fn with_aggro_radius(mut self, radius_uu: f64) -> Self {
        self.aggro_radius_uu = sanitize_non_negative_f64(radius_uu, DEFAULT_AI_AGGRO_RADIUS_UU);
        self
    }

    /// Opt-in builder configuring melee start range, windup duration, and strike window (`UNVERIFIED`).
    pub fn with_melee_params(mut self, range_uu: f64, windup_sec: f32, strike_sec: f32) -> Self {
        self.melee_range_uu = sanitize_positive_f64(range_uu, DEFAULT_MELEE_RANGE_UU);
        self.melee_windup_sec = sanitize_positive_f32(windup_sec, DEFAULT_MELEE_WINDUP_SEC);
        self.melee_strike_sec = sanitize_positive_f32(strike_sec, DEFAULT_MELEE_STRIKE_SEC);
        self
    }

    /// Opt-in builder enabling Bullymong leap and/or rock-throw abilities (`UNVERIFIED`).
    pub fn with_bullymong_abilities(mut self, can_leap: bool, can_throw_rock: bool) -> Self {
        self.can_leap = can_leap;
        self.can_throw_rock = can_throw_rock;
        self
    }

    /// Opt-in builder configuring death animation duration before transitioning `Dying -> Dead` (`UNVERIFIED`).
    pub fn with_death_duration(mut self, duration_sec: f32) -> Self {
        self.death_duration_sec = sanitize_positive_f32(duration_sec, DEFAULT_DEATH_ANIM_DURATION_SEC);
        self
    }

    /// Opt-in builder enabling automatic range target respawn after `delay_sec` seconds
    /// (`COMBAT_RANGE.md`, `UNVERIFIED` host stand-in). Non-finite or non-positive values disable
    /// auto-respawn cleanly.
    pub fn with_respawn_delay(mut self, delay_sec: f32) -> Self {
        if delay_sec.is_finite() && delay_sec > 0.0 {
            self.respawn_delay_sec = Some(delay_sec.min(MAX_RANGE_DUMMY_RESPAWN_SEC));
        } else {
            self.respawn_delay_sec = None;
            self.respawn_remaining_sec = 0.0;
        }
        self
    }

    /// Opt-in builder enabling invulnerable range-test mode (`COMBAT_RANGE.md`, `UNVERIFIED`):
    /// hits and elemental DoTs emit feedback/damage events while HP and shield stay intact.
    pub fn with_invulnerable(mut self, invulnerable: bool) -> Self {
        self.invulnerable = invulnerable;
        self
    }

    /// Returns `true` when this combatant can accept new hits (`COMBAT_RANGE.md`: dead/dying
    /// targets take no hits so explosions/shots skip corpses while waiting to respawn).
    pub const fn can_take_hits(&self) -> bool {
        self.alive
    }

    /// Cleanly revives this combatant at `spawn_location` with full HP/shield and all status
    /// effects cleared so no DoT from a previous life ticks into the next life (`COMBAT_RANGE.md`,
    /// `UNVERIFIED` host stand-in).
    pub fn reset_for_respawn(&mut self) {
        let fallback_hp = if self.hostile {
            DEFAULT_RANGE_SKIRMISHER_HP
        } else {
            DEFAULT_RANGE_DUMMY_HP
        };
        self.spawn_location = sanitize_v3(self.spawn_location, DEFAULT_RANGE_CENTER);
        self.location = self.spawn_location;
        self.max_hp = sanitize_positive_f64(self.max_hp, fallback_hp);
        self.hp = self.max_hp;
        self.max_shield = sanitize_non_negative_f64(self.max_shield, 0.0);
        self.shield = self.max_shield;
        self.shield_delay_remaining_sec = 0.0;
        self.alive = true;
        self.loot_dropped = false;
        if !self.hostile {
            self.can_attack = false;
            self.attack_cooldown_sec = 0.0;
        } else {
            self.attack_cooldown_sec = sanitize_non_negative_f32(
                self.attack_interval_sec,
                DEFAULT_SKIRMISHER_ATTACK_INTERVAL_SEC,
            );
        }
        self.clear_active_effects();
        self.behavior_phase = EnemyBehaviorPhase::Idle;
        self.phase_elapsed_s = 0.0;
        self.death_elapsed_s = 0.0;
        self.respawn_remaining_sec = 0.0;
        self.respawn_count = self.respawn_count.saturating_add(1);
    }

    /// Resolves the current [`EnemyAnimClipKind`] for this combatant's [`Self::behavior_phase`].
    pub const fn enemy_anim_clip(&self) -> EnemyAnimClipKind {
        enemy_anim_clip(self.behavior_phase)
    }

    fn clear_active_effects(&mut self) {
        self.burn_dot = ActiveElementalDot::default();
        self.electrocute_dot = ActiveElementalDot::default();
        self.corrode_dot = ActiveElementalDot::default();
        self.slag_remaining_sec = 0.0;
        self.stagger_sec = 0.0;
        self.phaselocked = false;
        self.chase_velocity = [0.0; 3];
        self.strike_damage_delivered = false;
    }

    /// Sanitizes every numeric field in place so non-finite or out-of-range values never poison
    /// rendering, hit detection, or damage loops.
    pub fn sanitized(mut self) -> Self {
        self.location = sanitize_v3(self.location, DEFAULT_RANGE_CENTER);
        self.spawn_location = sanitize_v3(self.spawn_location, self.location);
        self.yaw_rad = if self.yaw_rad.is_finite() {
            self.yaw_rad
        } else {
            0.0
        };
        let fallback_hp = if self.hostile {
            DEFAULT_RANGE_SKIRMISHER_HP
        } else {
            DEFAULT_RANGE_DUMMY_HP
        };
        self.max_hp = sanitize_positive_f64(self.max_hp, fallback_hp);
        self.hp = if self.hp.is_finite() {
            self.hp.clamp(0.0, self.max_hp)
        } else if self.alive {
            self.max_hp
        } else {
            0.0
        };
        if !self.alive || self.hp <= 0.0 {
            self.alive = false;
            self.hp = 0.0;
        }
        self.max_shield = sanitize_non_negative_f64(self.max_shield, 0.0);
        self.shield = if !self.alive || self.max_shield <= 0.0 {
            0.0
        } else if self.shield.is_finite() {
            self.shield.clamp(0.0, self.max_shield)
        } else {
            self.max_shield
        };
        self.shield_recharge_delay_sec = sanitize_non_negative_f32(
            self.shield_recharge_delay_sec,
            DEFAULT_SHIELD_RECHARGE_DELAY_SEC,
        );
        self.shield_recharge_rate = sanitize_non_negative_f64(
            self.shield_recharge_rate,
            DEFAULT_SHIELD_RECHARGE_RATE_PER_SEC,
        );
        self.shield_delay_remaining_sec =
            sanitize_non_negative_f32(self.shield_delay_remaining_sec, 0.0)
                .min(self.shield_recharge_delay_sec.max(MAX_DOT_DURATION_SEC));
        self.level = self.level.max(1);

        if self.alive {
            self.burn_dot = self.burn_dot.sanitized();
            self.electrocute_dot = self.electrocute_dot.sanitized();
            self.corrode_dot = self.corrode_dot.sanitized();
            self.slag_remaining_sec = sanitize_non_negative_f32(self.slag_remaining_sec, 0.0)
                .min(MAX_DOT_DURATION_SEC);
            self.stagger_sec =
                sanitize_non_negative_f32(self.stagger_sec, 0.0).min(MAX_DOT_DURATION_SEC);
        } else {
            self.clear_active_effects();
        }

        self.tether_radius_uu =
            sanitize_non_negative_f64(self.tether_radius_uu, DEFAULT_AI_TETHER_RADIUS_UU);
        self.move_speed_uu_per_sec = sanitize_non_negative_f64(
            self.move_speed_uu_per_sec,
            if self.ai_behavior == EnemyAiBehavior::StationaryDummy {
                0.0
            } else {
                DEFAULT_AI_MOVE_SPEED_UU_PER_SEC
            },
        );
        self.ai_phase_sec = if self.ai_phase_sec.is_finite() {
            self.ai_phase_sec
        } else {
            0.0
        };
        self.capsule_half_height_uu = sanitize_positive_f64(
            self.capsule_half_height_uu,
            DEFAULT_COMBATANT_CAPSULE_HALF_HEIGHT_UU,
        );
        self.capsule_radius_uu = sanitize_positive_f64(
            self.capsule_radius_uu,
            DEFAULT_COMBATANT_CAPSULE_RADIUS_UU,
        );

        if self.hostile && self.can_attack {
            self.attack_interval_sec = sanitize_positive_f32(
                self.attack_interval_sec,
                DEFAULT_SKIRMISHER_ATTACK_INTERVAL_SEC,
            );
            self.attack_cooldown_sec = sanitize_non_negative_f32(
                self.attack_cooldown_sec,
                self.attack_interval_sec,
            );
            self.attack_damage = sanitize_positive_f32(
                self.attack_damage,
                DEFAULT_SKIRMISHER_ATTACK_DAMAGE,
            );
            self.attack_range_uu = sanitize_positive_f64(
                self.attack_range_uu,
                DEFAULT_SKIRMISHER_ATTACK_RANGE_UU,
            );
        } else {
            if !self.hostile {
                self.can_attack = false;
                self.aggro_radius_uu = 0.0;
            }
            self.attack_interval_sec = 0.0;
            self.attack_cooldown_sec = 0.0;
            self.attack_damage = 0.0;
            self.attack_range_uu = 0.0;
            self.melee_combat_ai = false;
            self.can_leap = false;
            self.can_throw_rock = false;
        }

        self.phase_elapsed_s = sanitize_non_negative_f32(self.phase_elapsed_s, 0.0);
        self.aggro_radius_uu = sanitize_non_negative_f64(
            self.aggro_radius_uu,
            if self.hostile && self.can_attack {
                DEFAULT_AI_AGGRO_RADIUS_UU
            } else {
                0.0
            },
        );
        self.chase_velocity = sanitize_v3(self.chase_velocity, [0.0; 3]);
        self.melee_range_uu = sanitize_positive_f64(self.melee_range_uu, DEFAULT_MELEE_RANGE_UU);
        self.melee_windup_sec =
            sanitize_positive_f32(self.melee_windup_sec, DEFAULT_MELEE_WINDUP_SEC);
        self.melee_strike_sec =
            sanitize_positive_f32(self.melee_strike_sec, DEFAULT_MELEE_STRIKE_SEC);
        self.leap_cooldown_interval_sec =
            sanitize_positive_f32(self.leap_cooldown_interval_sec, DEFAULT_LEAP_COOLDOWN_SEC);
        self.leap_cooldown_sec = sanitize_non_negative_f32(self.leap_cooldown_sec, 0.0);
        self.throw_rock_cooldown_interval_sec = sanitize_positive_f32(
            self.throw_rock_cooldown_interval_sec,
            DEFAULT_THROW_ROCK_COOLDOWN_SEC,
        );
        self.throw_rock_cooldown_sec = sanitize_non_negative_f32(self.throw_rock_cooldown_sec, 0.0);
        self.death_duration_sec =
            sanitize_positive_f32(self.death_duration_sec, DEFAULT_DEATH_ANIM_DURATION_SEC);
        self.death_elapsed_s = sanitize_non_negative_f32(self.death_elapsed_s, 0.0);
        self.respawn_delay_sec = self
            .respawn_delay_sec
            .filter(|d| d.is_finite() && *d > 0.0)
            .map(|d| d.min(MAX_RANGE_DUMMY_RESPAWN_SEC));
        self.respawn_remaining_sec = match self.respawn_delay_sec {
            Some(delay) if !self.alive => {
                sanitize_non_negative_f32(self.respawn_remaining_sec, delay).min(delay)
            }
            _ => 0.0,
        };
        if self.is_friendly_npc() {
            self.can_attack = false;
            self.aggro_radius_uu = 0.0;
            self.invulnerable = true;
            self.alive = true;
            self.hp = self.max_hp;
            self.shield = self.max_shield;
            self.clear_active_effects();
        }
        self.total_damage_taken = sanitize_non_negative_f64(self.total_damage_taken, 0.0);
        if !self.alive {
            if !matches!(
                self.behavior_phase,
                EnemyBehaviorPhase::Dying | EnemyBehaviorPhase::Dead
            ) {
                self.behavior_phase = EnemyBehaviorPhase::Dead;
            }
            self.chase_velocity = [0.0; 3];
            self.strike_damage_delivered = false;
        } else if self.phaselocked {
            self.behavior_phase = EnemyBehaviorPhase::PhaselockLifted;
            self.chase_velocity = [0.0; 3];
            self.strike_damage_delivered = false;
        } else if self.stagger_sec > 0.0 {
            self.behavior_phase = EnemyBehaviorPhase::Staggered;
            self.chase_velocity = [0.0; 3];
            self.strike_damage_delivered = false;
        }
        self
    }

    /// Remaining health fraction in `0.0..=1.0` (`0.0` when dead or invalid).
    pub fn health_fraction(&self) -> f32 {
        if !self.alive || !self.hp.is_finite() || !self.max_hp.is_finite() || self.max_hp <= 0.0 {
            return 0.0;
        }
        (self.hp / self.max_hp).clamp(0.0, 1.0) as f32
    }

    /// Remaining shield fraction in `0.0..=1.0` (`0.0` when dead, unshielded, or invalid).
    pub fn shield_fraction(&self) -> f32 {
        if !self.alive
            || !self.shield.is_finite()
            || !self.max_shield.is_finite()
            || self.max_shield <= 0.0
        {
            return 0.0;
        }
        (self.shield / self.max_shield).clamp(0.0, 1.0) as f32
    }

    /// True while Slag amplification is active on this combatant.
    pub fn is_slagged(&self) -> bool {
        self.alive && self.slag_remaining_sec.is_finite() && self.slag_remaining_sec > 0.0
    }

    /// True while Burn DoT is active on this combatant.
    pub fn is_burning(&self) -> bool {
        self.alive && self.burn_dot.is_active()
    }

    /// True while Electrocute DoT is active on this combatant.
    pub fn is_electrocuted(&self) -> bool {
        self.alive && self.electrocute_dot.is_active()
    }

    /// True while Corrode DoT is active on this combatant.
    pub fn is_corroding(&self) -> bool {
        self.alive && self.corrode_dot.is_active()
    }

    /// True while headshot hit-react stagger is active on this combatant.
    pub fn is_staggered(&self) -> bool {
        self.alive && self.stagger_sec.is_finite() && self.stagger_sec > 0.0
    }

    /// Overhead anchor world position `[X, Y, Z]` (uu) for rendering the enemy health/shield bar.
    pub fn world_head_pos(&self) -> [f32; 3] {
        let loc = sanitize_v3(self.location, DEFAULT_RANGE_CENTER);
        let half_h = sanitize_positive_f64(
            self.capsule_half_height_uu,
            DEFAULT_COMBATANT_CAPSULE_HALF_HEIGHT_UU,
        );
        v3_to_f32([loc[0], loc[1], loc[2] + half_h + OVERHEAD_BAR_Z_OFFSET_UU])
    }

    /// Emits a [`WorldPawnSnapshot`] (`PawnRole::Enemy`, `PawnPoseState::Alive` or `Dead`) suitable
    /// for `PawnLayer` rendering and `HostTargetRegistry` hit registration.
    pub fn to_pawn_snapshot(&self) -> WorldPawnSnapshot {
        let archetype = if self.hostile {
            Some("SanctuarySlice.Archetype_RangeSkirmisher".to_string())
        } else {
            Some("SanctuarySlice.Archetype_RangeTargetDummy".to_string())
        };
        let actor = PawnActor {
            path: self.id.clone(),
            class: "WillowGame.WillowAIPawn".to_string(),
            archetype,
            location: v3_to_f32(self.location),
            rotation: yaw_rad_to_rotator(self.yaw_rad),
        };
        WorldPawnSnapshot::from_actor(actor)
            .with_role(PawnRole::Enemy)
            .with_pose_state(if self.alive {
                PawnPoseState::Alive
            } else {
                PawnPoseState::Dead
            })
            .with_visible(self.alive)
    }

    /// Emits a [`WorldPawnSnapshot`] carrying the resolved [`EnemyAnimClipKind`] and playback time
    /// for this combatant's current [`Self::behavior_phase`], keeping the corpse visible while
    /// [`EnemyBehaviorPhase::Dying`] plays out (`UNVERIFIED` host mapping).
    pub fn to_animated_pawn_snapshot(&self) -> WorldPawnSnapshot {
        let mut snap = self.to_pawn_snapshot();
        let clip_time = if matches!(
            self.behavior_phase,
            EnemyBehaviorPhase::Dying | EnemyBehaviorPhase::Dead
        ) {
            self.death_elapsed_s
        } else {
            self.phase_elapsed_s
        };
        snap = snap.with_enemy_clip(self.enemy_anim_clip(), clip_time);
        snap.visible = Some(self.alive || self.behavior_phase == EnemyBehaviorPhase::Dying);
        snap
    }
}

/// Manages interactive Sanctuary firing-range targets and optional hostile skirmishers (`UNVERIFIED`
/// host stand-in).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SanctuaryRangeCombatState {
    combatants: Vec<SanctuaryRangeCombatant>,
    recent_damage_events: Vec<CombatDamageEvent>,
    pending_kill_events: Vec<RangeKillEvent>,
    rng_state: u64,
    total_hits_registered: u64,
    total_respawns: u32,
    revision: u64,
}

impl SanctuaryRangeCombatState {
    /// Creates a new combat state populated with the default [`RANGE_TARGET_DUMMY_ID`] at
    /// `range_target_loc`.
    pub fn new(range_target_loc: [f64; 3]) -> Self {
        let mut state = Self::empty();
        state.spawn_target_dummy(range_target_loc);
        state
    }

    /// Creates an empty combat state with no initial combatants.
    pub fn empty() -> Self {
        Self {
            combatants: Vec::new(),
            recent_damage_events: Vec::new(),
            pending_kill_events: Vec::new(),
            rng_state: DEFAULT_COMBAT_RNG_SEED,
            total_hits_registered: 0,
            total_respawns: 0,
            revision: 1,
        }
    }

    /// All currently tracked combatants (alive and dead).
    pub fn combatants(&self) -> &[SanctuaryRangeCombatant] {
        &self.combatants
    }

    /// Looks up a tracked combatant by actor `id`.
    pub fn combatant_by_id(&self, id: &str) -> Option<&SanctuaryRangeCombatant> {
        self.combatants.iter().find(|c| c.id == id)
    }

    /// Total direct + DoT hits registered across all combatants in this range (`UNVERIFIED` telemetry).
    pub const fn total_hits_registered(&self) -> u64 {
        self.total_hits_registered
    }

    /// Total automatic range target respawns completed in this range (`UNVERIFIED` telemetry).
    pub const fn total_respawns(&self) -> u32 {
        self.total_respawns
    }

    /// Live floating damage events (capped at [`MAX_RECENT_DAMAGE_EVENTS`], lifetime
    /// [`DAMAGE_EVENT_LIFETIME_SEC`], rising in Z each step; `UNVERIFIED` host stand-in).
    pub fn recent_damage_events(&self) -> &[CombatDamageEvent] {
        &self.recent_damage_events
    }

    /// Convenience alias for [`Self::recent_damage_events`] (`UNVERIFIED` host stand-in).
    pub fn floating_damage_events(&self) -> &[CombatDamageEvent] {
        self.recent_damage_events()
    }

    /// Drains any [`RangeKillEvent`]s generated by elemental / DoT kills since the previous drain.
    pub fn drain_kill_events(&mut self) -> Vec<RangeKillEvent> {
        std::mem::take(&mut self.pending_kill_events)
    }

    /// Overhead HUD health/shield/status bar snapshots for every alive combatant (`UNVERIFIED`).
    pub fn enemy_health_bars(&self) -> Vec<EnemyHealthBarSnapshot> {
        self.combatants
            .iter()
            .filter(|c| c.alive)
            .map(|c| EnemyHealthBarSnapshot {
                actor_id: c.id.clone(),
                display_name: c.name.clone(),
                level: c.level.max(1),
                world_head_pos: c.world_head_pos(),
                health_frac: c.health_fraction(),
                shield_frac: c.shield_fraction(),
                has_shield: c.max_shield.is_finite() && c.max_shield > 0.0,
                slagged: c.is_slagged(),
                burning: c.is_burning(),
                electrocuted: c.is_electrocuted(),
                corroding: c.is_corroding(),
                phaselocked: c.phaselocked,
            })
            .collect()
    }

    /// Convenience alias for [`Self::enemy_health_bars`] (`UNVERIFIED` host stand-in).
    pub fn health_bar_snapshots(&self) -> Vec<EnemyHealthBarSnapshot> {
        self.enemy_health_bars()
    }

    /// Sets or clears Phaselock on an alive combatant by `actor_id`, interrupting any active attack
    /// and pausing its locomotion and attacks while active (`UNVERIFIED` host stand-in). Returns
    /// `true` if a live combatant matched.
    pub fn set_phaselocked(&mut self, actor_id: &str, phaselocked: bool) -> bool {
        let Some(target) = self
            .combatants
            .iter_mut()
            .find(|c| c.alive && c.id == actor_id)
        else {
            return false;
        };
        if target.is_friendly_npc() {
            return false;
        }
        if target.phaselocked != phaselocked {
            target.phaselocked = phaselocked;
            if phaselocked {
                target.behavior_phase = EnemyBehaviorPhase::PhaselockLifted;
                target.phase_elapsed_s = 0.0;
                target.chase_velocity = [0.0; 3];
                target.strike_damage_delivered = false;
            } else if target.behavior_phase == EnemyBehaviorPhase::PhaselockLifted {
                target.behavior_phase = if target.is_staggered() {
                    EnemyBehaviorPhase::Staggered
                } else {
                    EnemyBehaviorPhase::Idle
                };
                target.phase_elapsed_s = 0.0;
            }
            self.bump_revision();
        }
        true
    }

    /// Triggers a hit-stagger interrupt on an alive, non-Phaselocked combatant by `actor_id`,
    /// cancelling any in-progress melee windup, strike, leap, or rock throw (`UNVERIFIED` host
    /// stand-in). Returns `true` when the combatant was staggered.
    ///
    /// AI-assisted (Antigravity / Gemini).
    pub fn notify_enemy_hit_stagger(&mut self, actor_id: &str, duration_sec: f32) -> bool {
        if !duration_sec.is_finite() || duration_sec <= 0.0 {
            return false;
        }
        let Some(target) = self
            .combatants
            .iter_mut()
            .find(|c| c.alive && c.id == actor_id)
        else {
            return false;
        };
        if target.phaselocked || target.is_friendly_npc() {
            return false;
        }
        let clean_dur = duration_sec.min(MAX_DOT_DURATION_SEC);
        target.stagger_sec = target.stagger_sec.max(clean_dur).min(MAX_DOT_DURATION_SEC);
        target.behavior_phase = EnemyBehaviorPhase::Staggered;
        target.phase_elapsed_s = 0.0;
        target.chase_velocity = [0.0; 3];
        target.strike_damage_delivered = false;
        self.bump_revision();
        true
    }

    /// Monotonically increasing revision bumped on combatant spawn/damage/kill/status updates.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    fn push_damage_event(&mut self, ev: CombatDamageEvent) {
        if self.recent_damage_events.len() >= MAX_RECENT_DAMAGE_EVENTS {
            let overflow = self
                .recent_damage_events
                .len()
                .saturating_sub(MAX_RECENT_DAMAGE_EVENTS - 1);
            self.recent_damage_events.drain(0..overflow);
        }
        self.recent_damage_events.push(ev);
    }

    fn push_pending_kill_event(&mut self, ev: RangeKillEvent) {
        if self.pending_kill_events.len() >= MAX_PENDING_KILL_EVENTS {
            self.pending_kill_events.remove(0);
        }
        self.pending_kill_events.push(ev);
    }

    fn roll_status_proc(&mut self, status_chance: f32) -> bool {
        if !status_chance.is_finite() || status_chance <= 0.0 {
            return false;
        }
        if status_chance >= 1.0 {
            return true;
        }
        let roll = next_unit_f32(&mut self.rng_state);
        roll < status_chance
    }

    /// Spawns (or respawns if already present by `id`) a sanitized combatant, enforcing
    /// [`MAX_SANCTUARY_RANGE_COMBATANTS`]. Returns `false` if `id` is empty or the cap is reached
    /// for a new combatant.
    pub fn spawn_combatant(&mut self, combatant: SanctuaryRangeCombatant) -> bool {
        if combatant.id.trim().is_empty() {
            return false;
        }
        let clean = combatant.sanitized();
        if let Some(existing) = self.combatants.iter_mut().find(|c| c.id == clean.id) {
            *existing = clean;
            self.bump_revision();
            return true;
        }
        if self.combatants.len() >= MAX_SANCTUARY_RANGE_COMBATANTS {
            return false;
        }
        self.combatants.push(clean);
        self.bump_revision();
        true
    }

    /// Spawns or resets [`RANGE_TARGET_DUMMY_ID`] at `location`.
    pub fn spawn_target_dummy(&mut self, location: [f64; 3]) -> bool {
        self.spawn_combatant(SanctuaryRangeCombatant::new_target_dummy(location))
    }

    /// Spawns or resets a Rock, Paper, Genocide elemental trial dummy (`Fire`, `Shock`,
    /// `Corrosive`, or `Slag`) at `location` with optional auto-respawn delay (`UNVERIFIED`).
    pub fn spawn_elemental_trial_dummy(
        &mut self,
        trial: RockPaperGenocideElement,
        location: [f64; 3],
        respawn_delay_sec: Option<f32>,
    ) -> bool {
        let mut dummy = SanctuaryRangeCombatant::new_elemental_trial_dummy(trial, location);
        if let Some(delay) = respawn_delay_sec {
            dummy = dummy.with_respawn_delay(delay);
        }
        self.spawn_combatant(dummy)
    }

    /// Removes a tracked combatant by actor `id`, returning `true` when one was removed.
    pub fn remove_combatant_by_id(&mut self, id: &str) -> bool {
        let before = self.combatants.len();
        self.combatants.retain(|c| c.id != id);
        if self.combatants.len() != before {
            self.bump_revision();
            true
        } else {
            false
        }
    }

    /// Removes every hostile or attack-capable combatant from this range state so Sanctuary's
    /// firing range remains a strictly safe hub (`UNVERIFIED` host guard). Returns the count removed.
    pub fn remove_hostile_combatants(&mut self) -> usize {
        let before = self.combatants.len();
        self.combatants.retain(|c| !c.hostile && !c.can_attack);
        let removed = before.saturating_sub(self.combatants.len());
        if removed > 0 {
            self.bump_revision();
        }
        removed
    }

    /// Returns `true` if any tracked combatant is hostile or can attack.
    pub fn has_hostile_combatants(&self) -> bool {
        self.combatants.iter().any(|c| c.hostile || c.can_attack)
    }

    /// Removes all Sanctuary firing-range target dummies (the four elemental trial dummies plus
    /// legacy [`RANGE_TARGET_DUMMY_ID`]), returning the count removed (`UNVERIFIED`).
    pub fn clear_elemental_trial_dummies(&mut self) -> usize {
        let before = self.combatants.len();
        self.combatants.retain(|c| {
            c.id != RANGE_TARGET_DUMMY_ID && !RockPaperGenocideElement::is_trial_dummy_id(&c.id)
        });
        self.pending_kill_events.retain(|k| {
            k.path != RANGE_TARGET_DUMMY_ID && !RockPaperGenocideElement::is_trial_dummy_id(&k.path)
        });
        let removed = before.saturating_sub(self.combatants.len());
        if removed > 0 {
            self.bump_revision();
        }
        removed
    }

    /// Directly primes Slag on an alive non-friendly combatant without dealing damage (used by
    /// Stage 4 immunity mode when remaining HP is too low for a safe coating hit; `UNVERIFIED`).
    pub fn prime_slag_without_damage(&mut self, id: &str, duration_sec: f32) -> bool {
        if !duration_sec.is_finite() || duration_sec <= 0.0 {
            return false;
        }
        let Some(target) = self
            .combatants
            .iter_mut()
            .find(|c| c.alive && c.id == id && !c.is_friendly_npc())
        else {
            return false;
        };
        let clean_dur = duration_sec.min(MAX_DOT_DURATION_SEC);
        target.slag_remaining_sec = target
            .slag_remaining_sec
            .max(clean_dur)
            .min(MAX_DOT_DURATION_SEC);
        target.hits_registered = target.hits_registered.saturating_add(1);
        self.total_hits_registered = self.total_hits_registered.saturating_add(1);
        self.bump_revision();
        true
    }

    /// Immediately revives and resets a tracked combatant by `id` at its spawn anchor with full
    /// HP/shield and all status effects cleared (`UNVERIFIED` host helper for wrong-element reset).
    pub fn respawn_combatant_now(&mut self, id: &str) -> bool {
        let Some(target) = self.combatants.iter_mut().find(|c| c.id == id) else {
            return false;
        };
        target.reset_for_respawn();
        self.total_respawns = self.total_respawns.saturating_add(1);
        self.bump_revision();
        true
    }

    /// Removes any queued [`RangeKillEvent`]s matching `id` so rejected wrong-element range-dummy
    /// kills do not leak stale kill events, XP, or loot drops (`UNVERIFIED` host guard).
    pub fn discard_pending_kills_for(&mut self, id: &str) {
        self.pending_kill_events.retain(|k| k.path != id);
    }

    /// Spawns or resets the hostile [`RANGE_SKIRMISHER_ID`] at `location`.
    pub fn spawn_hostile_skirmisher(&mut self, location: [f64; 3]) -> bool {
        self.spawn_combatant(SanctuaryRangeCombatant::new_hostile_skirmisher(location))
    }

    /// Convenience Wave 2 hook: when `stage` enters [`SanctuaryFireMissionStage::KillTargetWithFire`],
    /// ensures [`RANGE_TARGET_DUMMY_ID`] is alive at `target_loc` and optionally spawns
    /// [`RANGE_SKIRMISHER_ID`] at `skirmisher_loc`.
    pub fn on_mission_stage_changed(
        &mut self,
        stage: SanctuaryFireMissionStage,
        target_loc: [f64; 3],
        skirmisher_loc: Option<[f64; 3]>,
    ) {
        if stage == SanctuaryFireMissionStage::KillTargetWithFire {
            let dummy_alive = self
                .combatants
                .iter()
                .any(|c| c.id == RANGE_TARGET_DUMMY_ID && c.alive);
            if !dummy_alive {
                self.spawn_target_dummy(target_loc);
            }
            if let Some(loc) = skirmisher_loc {
                let skirmisher_alive = self
                    .combatants
                    .iter()
                    .any(|c| c.id == RANGE_SKIRMISHER_ID && c.alive);
                if !skirmisher_alive {
                    self.spawn_hostile_skirmisher(loc);
                }
            }
        }
    }

    /// Applies positive finite `raw_damage` to a single combatant with elemental multipliers,
    /// shield absorption/overflow, Slag amplification, critical multiplier, and kill handling.
    fn apply_damage_to_combatant(
        target: &mut SanctuaryRangeCombatant,
        raw_damage: f64,
        element: DamageElement,
        is_critical: bool,
        is_dot: bool,
        hit_world_pos: Option<[f64; 3]>,
    ) -> Option<(CombatDamageEvent, Option<RangeKillEvent>)> {
        if !target.alive || target.is_friendly_npc() || !raw_damage.is_finite() || raw_damage <= 0.0 {
            return None;
        }
        let fallback_hp = if target.hostile {
            DEFAULT_RANGE_SKIRMISHER_HP
        } else {
            DEFAULT_RANGE_DUMMY_HP
        };
        target.max_hp = sanitize_positive_f64(target.max_hp, fallback_hp);
        if !target.hp.is_finite() {
            target.hp = target.max_hp;
        }
        target.max_shield = sanitize_non_negative_f64(target.max_shield, 0.0);
        if !target.shield.is_finite() || target.max_shield <= 0.0 {
            target.shield = 0.0;
        } else {
            target.shield = target.shield.clamp(0.0, target.max_shield);
        }

        let effective_crit = !is_dot
            && (is_critical || hit_world_pos.is_some_and(|pos| is_headshot_hit(target, pos)));
        let crit_mult = if effective_crit {
            CRITICAL_HIT_MULTIPLIER
        } else {
            1.0
        };
        let was_slagged_before = target.is_slagged();
        let slag_mult = if element != DamageElement::Slag && was_slagged_before {
            SLAG_DAMAGE_MULTIPLIER
        } else {
            1.0
        };
        let base_damage = raw_damage * crit_mult * slag_mult;
        if !base_damage.is_finite() || base_damage <= 0.0 {
            return None;
        }

        let saved_hp = target.hp;
        let saved_shield = target.shield;

        let mut total_applied = 0.0_f64;
        let mut shield_broken = false;
        let mut remaining_base = base_damage;

        if target.max_shield > 0.0 && target.shield > 0.0 {
            let shield_mult = element.multiplier_vs_shield();
            let shield_potential = remaining_base * shield_mult;
            if !shield_potential.is_finite() || shield_potential >= target.shield {
                let absorbed = target.shield;
                if !target.invulnerable {
                    target.shield = 0.0;
                    shield_broken = true;
                }
                total_applied += absorbed;
                let consumed_base = absorbed / shield_mult;
                remaining_base = (remaining_base - consumed_base).max(0.0);
            } else {
                if !target.invulnerable {
                    target.shield = (target.shield - shield_potential).max(0.0);
                }
                total_applied += shield_potential;
                remaining_base = 0.0;
            }
        }

        if remaining_base > 0.0 {
            let hp_surface =
                if target.max_shield > 0.0 && target.armor_kind == EnemyArmorKind::Shielded {
                    EnemyArmorKind::Flesh
                } else {
                    target.armor_kind
                };
            let hp_mult = element.multiplier_vs_armor_kind(hp_surface);
            let hp_damage = remaining_base * hp_mult;
            if hp_damage.is_finite() && hp_damage > 0.0 {
                if !target.invulnerable {
                    target.hp = (target.hp - hp_damage).max(0.0);
                }
                total_applied += hp_damage;
            } else if !hp_damage.is_finite() {
                total_applied += target.hp;
                if !target.invulnerable {
                    target.hp = 0.0;
                }
            }
        }

        if target.invulnerable {
            target.hp = saved_hp;
            target.shield = saved_shield;
        } else if target.max_shield > 0.0 {
            target.shield_delay_remaining_sec = sanitize_non_negative_f32(
                target.shield_recharge_delay_sec,
                DEFAULT_SHIELD_RECHARGE_DELAY_SEC,
            );
        }

        target.hits_registered = target.hits_registered.saturating_add(1);
        if !total_applied.is_finite() && total_applied > 0.0 {
            total_applied = f64::from(f32::MAX);
        }
        if total_applied.is_finite() && total_applied > 0.0 {
            let next_total = sanitize_non_negative_f64(target.total_damage_taken, 0.0) + total_applied;
            if next_total.is_finite() {
                target.total_damage_taken = next_total;
            }
        }

        let killed = !target.invulnerable && target.hp <= 0.0;
        let kill_event = if killed {
            target.alive = false;
            target.hp = 0.0;
            target.shield = 0.0;
            target.clear_active_effects();
            target.behavior_phase = EnemyBehaviorPhase::Dying;
            target.phase_elapsed_s = 0.0;
            target.death_elapsed_s = 0.0;
            target.respawn_remaining_sec = target
                .respawn_delay_sec
                .filter(|d| d.is_finite() && *d > 0.0)
                .map_or(0.0, |d| d.min(MAX_RANGE_DUMMY_RESPAWN_SEC));
            let spawn_loot_drop = !target.loot_dropped;
            target.loot_dropped = true;
            Some(RangeKillEvent {
                path: target.id.clone(),
                name: target.name.clone(),
                location: target.location,
                was_fire: element == DamageElement::Fire,
                spawn_loot_drop,
                killing_element: element,
                was_slagged_at_death: was_slagged_before,
            })
        } else {
            if effective_crit {
                target.stagger_sec = target
                    .stagger_sec
                    .max(DEFAULT_HEADSHOT_STAGGER_SEC)
                    .min(MAX_DOT_DURATION_SEC);
                if !target.phaselocked {
                    target.behavior_phase = EnemyBehaviorPhase::Staggered;
                    target.phase_elapsed_s = 0.0;
                    target.chase_velocity = [0.0; 3];
                    target.strike_damage_delivered = false;
                }
            }
            None
        };

        let loc = sanitize_v3(target.location, DEFAULT_RANGE_CENTER);
        let half_h = sanitize_positive_f64(
            target.capsule_half_height_uu,
            DEFAULT_COMBATANT_CAPSULE_HALF_HEIGHT_UU,
        );
        let default_pos = [loc[0], loc[1], loc[2] + half_h * 0.5];
        let event_pos = match hit_world_pos {
            Some(pos) if all_finite_v3(pos) => v3_to_f32(pos),
            _ => v3_to_f32(default_pos),
        };

        let dmg_event = CombatDamageEvent {
            target_id: target.id.clone(),
            world_pos: event_pos,
            amount: clamp_f64_to_non_negative_f32(total_applied),
            element,
            is_critical: effective_crit,
            is_dot,
            killed,
            shield_broken,
            age_sec: 0.0,
        };

        Some((dmg_event, kill_event))
    }

    /// Steps active DoTs, shield recharge, stagger decay, floating damage event decay, bounded
    /// enemy locomotion, and hostile attack cadence by `dt` seconds (`UNVERIFIED` host stand-in).
    ///
    /// - Non-finite or non-positive `dt`, or non-finite `player_loc`, are ignored safely.
    /// - Existing floating [`CombatDamageEvent`]s age, rise smoothly in Z, and expire at
    ///   [`DAMAGE_EVENT_LIFETIME_SEC`] (`1.1 s`).
    /// - Active Burn / Electrocute / Corrode DoTs tick every [`DOT_TICK_INTERVAL_SEC`] (`0.333 s`),
    ///   emitting periodic [`CombatDamageEvent`]s and cleanly killing targets when HP reaches `0`.
    /// - Shield recharge delay & rate advance when `max_shield > 0.0` and no damage occurred on the
    ///   step.
    /// - Staggered or Phaselocked combatants pause locomotion and attack windup.
    /// - Alive hostile combatants face `player_loc`, move within their finite tether radius
    ///   according to [`EnemyAiBehavior`], and tick `attack_cooldown_sec` while `player_alive` and
    ///   within `attack_range_uu`, emitting finite positive [`RangeHostileAttack`] events.
    pub fn step(
        &mut self,
        dt: f32,
        player_loc: [f64; 3],
        player_alive: bool,
    ) -> Vec<RangeHostileAttack> {
        if !dt.is_finite() || dt <= 0.0 || !all_finite_v3(player_loc) {
            return Vec::new();
        }
        let step_dt = dt.min(MAX_COMBAT_STEP_DT_SEC);

        // 1. Decay & float existing damage events upward in Z.
        for ev in &mut self.recent_damage_events {
            if ev.age_sec.is_finite() {
                ev.age_sec += step_dt;
            } else {
                ev.age_sec = DAMAGE_EVENT_LIFETIME_SEC;
            }
            if ev.world_pos[2].is_finite() {
                ev.world_pos[2] += DAMAGE_EVENT_RISE_SPEED_UU_PER_SEC * step_dt;
            }
        }
        self.recent_damage_events
            .retain(|ev| ev.age_sec.is_finite() && ev.age_sec < DAMAGE_EVENT_LIFETIME_SEC);

        let mut attacks = Vec::new();
        let mut new_damage_events = Vec::new();
        let mut new_kill_events = Vec::new();
        let mut state_mutated = false;
        let mut new_respawns = 0u32;
        let mut new_dot_hits = 0u64;

        for c in &mut self.combatants {
            if !all_finite_v3(c.location) {
                let recovered = sanitize_v3(c.spawn_location, DEFAULT_RANGE_CENTER);
                c.spawn_location = recovered;
                c.location = recovered;
                state_mutated = true;
            }
            if c.is_friendly_npc() {
                c.can_attack = false;
                c.invulnerable = true;
                c.alive = true;
                c.clear_active_effects();
                c.behavior_phase = EnemyBehaviorPhase::Idle;
                c.phase_elapsed_s = sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                continue;
            }
            if !c.alive {
                c.chase_velocity = [0.0; 3];
                if c.behavior_phase == EnemyBehaviorPhase::Dying {
                    let dur = sanitize_positive_f32(
                        c.death_duration_sec,
                        DEFAULT_DEATH_ANIM_DURATION_SEC,
                    );
                    let prev = sanitize_non_negative_f32(c.death_elapsed_s, 0.0);
                    let next = prev + step_dt;
                    c.death_elapsed_s = next;
                    c.phase_elapsed_s = next;
                    if next >= dur {
                        c.behavior_phase = EnemyBehaviorPhase::Dead;
                        state_mutated = true;
                    }
                }
                if let Some(delay) = c.respawn_delay_sec.filter(|d| d.is_finite() && *d > 0.0) {
                    let rem = if c.respawn_remaining_sec.is_finite() && c.respawn_remaining_sec > 0.0 {
                        (c.respawn_remaining_sec - step_dt).max(0.0)
                    } else if c.respawn_remaining_sec.is_finite() {
                        0.0
                    } else {
                        delay.min(MAX_RANGE_DUMMY_RESPAWN_SEC)
                    };
                    c.respawn_remaining_sec = rem;
                    if rem <= 0.0 {
                        c.reset_for_respawn();
                        new_respawns = new_respawns.saturating_add(1);
                        state_mutated = true;
                    }
                }
                continue;
            }

            // 2. Tick active elemental DoTs (Burn, Electrocute, Corrode) even while Phaselocked.
            let mut took_dot_damage = false;
            let dot_channels = [
                DamageElement::Fire,
                DamageElement::Shock,
                DamageElement::Corrosive,
            ];
            for elem in dot_channels {
                if !c.alive {
                    break;
                }
                let dot_slot = match elem {
                    DamageElement::Fire => &mut c.burn_dot,
                    DamageElement::Shock => &mut c.electrocute_dot,
                    DamageElement::Corrosive => &mut c.corrode_dot,
                    _ => continue,
                };
                if !dot_slot.is_active() {
                    *dot_slot = ActiveElementalDot::default();
                    continue;
                }
                let clean = dot_slot.sanitized();
                *dot_slot = clean;
                dot_slot.tick_accum_sec += step_dt;
                dot_slot.remaining_sec = (dot_slot.remaining_sec - step_dt).max(0.0);

                let mut ticks = 0u32;
                while dot_slot.tick_accum_sec >= DOT_TICK_INTERVAL_SEC && ticks < 4 {
                    dot_slot.tick_accum_sec -= DOT_TICK_INTERVAL_SEC;
                    ticks += 1;
                }
                let dps = dot_slot.dps;
                if dot_slot.remaining_sec <= 0.0 {
                    *dot_slot = ActiveElementalDot::default();
                }

                for _ in 0..ticks {
                    if !c.alive {
                        break;
                    }
                    let raw_tick = dps * f64::from(DOT_TICK_INTERVAL_SEC);
                    if let Some((ev, kill_ev)) =
                        Self::apply_damage_to_combatant(c, raw_tick, elem, false, true, None)
                    {
                        took_dot_damage = true;
                        state_mutated = true;
                        new_dot_hits = new_dot_hits.saturating_add(1);
                        new_damage_events.push(ev);
                        if let Some(k) = kill_ev {
                            new_kill_events.push(k);
                        }
                    }
                }
            }

            if !c.alive {
                continue;
            }

            // 3. Decay Slag debuff after DoTs on this step have benefited from it.
            if c.slag_remaining_sec.is_finite() && c.slag_remaining_sec > 0.0 {
                c.slag_remaining_sec = (c.slag_remaining_sec - step_dt).max(0.0);
            } else {
                c.slag_remaining_sec = 0.0;
            }

            // 4. Advance enemy shield recharge when not damaged on this step.
            if !took_dot_damage
                && c.max_shield.is_finite()
                && c.max_shield > 0.0
                && c.shield.is_finite()
                && c.shield < c.max_shield
            {
                let rate = sanitize_non_negative_f64(
                    c.shield_recharge_rate,
                    DEFAULT_SHIELD_RECHARGE_RATE_PER_SEC,
                );
                let delay_rem = sanitize_non_negative_f32(c.shield_delay_remaining_sec, 0.0);
                if delay_rem > 0.0 {
                    let consumed = step_dt.min(delay_rem);
                    c.shield_delay_remaining_sec = (delay_rem - consumed).max(0.0);
                    let recharge_dt = step_dt - consumed;
                    if recharge_dt > 0.0 && rate > 0.0 {
                        let next_shield =
                            (c.shield + rate * f64::from(recharge_dt)).min(c.max_shield);
                        if next_shield.is_finite() && next_shield > c.shield {
                            c.shield = next_shield;
                            state_mutated = true;
                        }
                    }
                } else if rate > 0.0 {
                    let next_shield = (c.shield + rate * f64::from(step_dt)).min(c.max_shield);
                    if next_shield.is_finite() && next_shield > c.shield {
                        c.shield = next_shield;
                        state_mutated = true;
                    }
                }
            }

            // 5. Decay headshot hit-react stagger; pause locomotion and windup while staggered.
            let staggered_this_step = if c.stagger_sec.is_finite() && c.stagger_sec > 0.0 {
                c.stagger_sec = (c.stagger_sec - step_dt).max(0.0);
                true
            } else {
                c.stagger_sec = 0.0;
                false
            };

            // 6. Phaselock pauses locomotion and hostile attacks completely (and suspends combat phases).
            if c.phaselocked {
                c.behavior_phase = EnemyBehaviorPhase::PhaselockLifted;
                c.phase_elapsed_s = sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                c.chase_velocity = [0.0; 3];
                c.strike_damage_delivered = false;
                continue;
            }

            if staggered_this_step {
                c.chase_velocity = [0.0; 3];
                c.strike_damage_delivered = false;
                if c.stagger_sec > 0.0 {
                    c.behavior_phase = EnemyBehaviorPhase::Staggered;
                    c.phase_elapsed_s = sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                } else {
                    c.behavior_phase = EnemyBehaviorPhase::Idle;
                    c.phase_elapsed_s = 0.0;
                }
                continue;
            }

            if !c.hostile && c.ai_behavior == EnemyAiBehavior::StationaryDummy {
                c.behavior_phase = EnemyBehaviorPhase::Idle;
                c.phase_elapsed_s = sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                c.chase_velocity = [0.0; 3];
                continue;
            }

            // Decay Bullymong leap and rock-throw cooldown timers while active.
            if c.leap_cooldown_sec.is_finite() && c.leap_cooldown_sec > 0.0 {
                c.leap_cooldown_sec = (c.leap_cooldown_sec - step_dt).max(0.0);
            } else {
                c.leap_cooldown_sec = 0.0;
            }
            if c.throw_rock_cooldown_sec.is_finite() && c.throw_rock_cooldown_sec > 0.0 {
                c.throw_rock_cooldown_sec = (c.throw_rock_cooldown_sec - step_dt).max(0.0);
            } else {
                c.throw_rock_cooldown_sec = 0.0;
            }

            // 6b. Dynamic enemy combat phase state machine (aggro -> chase -> melee windup/strike,
            //     Bullymong leap & rock throw with cooldowns; UNVERIFIED host stand-in).
            if c.hostile && c.can_attack && c.melee_combat_ai {
                let Some(dist) = distance_v3(c.location, player_loc) else {
                    c.chase_velocity = [0.0; 3];
                    continue;
                };
                let dx = player_loc[0] - c.location[0];
                let dy = player_loc[1] - c.location[1];
                let horiz_sq = dx * dx + dy * dy;
                let horiz = if horiz_sq.is_finite() && horiz_sq > 0.0 {
                    sqrt_f64(horiz_sq)
                } else {
                    0.0
                };
                let aggro_radius = sanitize_non_negative_f64(
                    c.aggro_radius_uu,
                    DEFAULT_AI_AGGRO_RADIUS_UU,
                );
                if !player_alive || dist > aggro_radius {
                    if c.behavior_phase != EnemyBehaviorPhase::Idle {
                        c.behavior_phase = EnemyBehaviorPhase::Idle;
                        c.phase_elapsed_s = 0.0;
                    } else {
                        c.phase_elapsed_s =
                            sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                    }
                    c.chase_velocity = [0.0; 3];
                    c.strike_damage_delivered = false;
                    continue;
                }

                // Face player horizontally while aggroed.
                if horiz_sq.is_finite() && horiz_sq > 1.0e-8 {
                    let yaw = atan2_f64(dy, dx) as f32;
                    if yaw.is_finite() {
                        c.yaw_rad = yaw;
                    }
                }

                let melee_range =
                    sanitize_positive_f64(c.melee_range_uu, DEFAULT_MELEE_RANGE_UU);
                let windup_dur =
                    sanitize_positive_f32(c.melee_windup_sec, DEFAULT_MELEE_WINDUP_SEC);
                let strike_dur =
                    sanitize_positive_f32(c.melee_strike_sec, DEFAULT_MELEE_STRIKE_SEC);
                let interval = sanitize_positive_f32(
                    c.attack_interval_sec,
                    DEFAULT_SKIRMISHER_ATTACK_INTERVAL_SEC,
                );
                let leap_cd_interval = sanitize_positive_f32(
                    c.leap_cooldown_interval_sec,
                    DEFAULT_LEAP_COOLDOWN_SEC,
                );
                let throw_cd_interval = sanitize_positive_f32(
                    c.throw_rock_cooldown_interval_sec,
                    DEFAULT_THROW_ROCK_COOLDOWN_SEC,
                );

                match c.behavior_phase {
                    EnemyBehaviorPhase::MeleeWindup => {
                        c.chase_velocity = [0.0; 3];
                        c.phase_elapsed_s =
                            sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                        if c.phase_elapsed_s >= windup_dur {
                            c.behavior_phase = EnemyBehaviorPhase::MeleeStrike;
                            c.phase_elapsed_s = 0.0;
                            c.strike_damage_delivered = false;
                            state_mutated = true;
                        }
                    }
                    EnemyBehaviorPhase::MeleeStrike => {
                        c.chase_velocity = [0.0; 3];
                        if !c.strike_damage_delivered {
                            c.strike_damage_delivered = true;
                            if horiz <= melee_range * 1.25
                                && c.attack_damage.is_finite()
                                && c.attack_damage > 0.0
                            {
                                attacks.push(RangeHostileAttack {
                                    source_id: c.id.clone(),
                                    source_name: c.name.clone(),
                                    damage: c.attack_damage,
                                });
                            }
                        }
                        c.phase_elapsed_s =
                            sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                        if c.phase_elapsed_s >= strike_dur {
                            c.attack_cooldown_sec = interval;
                            c.strike_damage_delivered = false;
                            c.behavior_phase = if horiz > melee_range {
                                EnemyBehaviorPhase::Chasing
                            } else {
                                EnemyBehaviorPhase::Idle
                            };
                            c.phase_elapsed_s = 0.0;
                            state_mutated = true;
                        }
                    }
                    EnemyBehaviorPhase::Leaping => {
                        let leap_speed = sanitize_non_negative_f64(
                            c.move_speed_uu_per_sec,
                            DEFAULT_BULLYMONG_RUN_SPEED_UU_PER_SEC,
                        )
                        .max(DEFAULT_BULLYMONG_RUN_SPEED_UU_PER_SEC)
                            * 1.8;
                        let prev_x = c.location[0];
                        let prev_y = c.location[1];
                        if horiz > DEFAULT_RUSHER_STANDOFF_UU && horiz > 1.0e-6 {
                            let step_dist =
                                (leap_speed * f64::from(step_dt)).min(horiz - DEFAULT_RUSHER_STANDOFF_UU);
                            let mut nx = c.location[0] + (dx / horiz) * step_dist;
                            let mut ny = c.location[1] + (dy / horiz) * step_dist;
                            let tether = sanitize_non_negative_f64(c.tether_radius_uu, 0.0);
                            if tether > 0.0 {
                                let spawn_loc = sanitize_v3(c.spawn_location, c.location);
                                let ox = nx - spawn_loc[0];
                                let oy = ny - spawn_loc[1];
                                let off_sq = ox * ox + oy * oy;
                                if off_sq.is_finite() && off_sq > tether * tether {
                                    let off = sqrt_f64(off_sq);
                                    if off > 1.0e-9 {
                                        let scale = tether / off;
                                        nx = spawn_loc[0] + ox * scale;
                                        ny = spawn_loc[1] + oy * scale;
                                    }
                                }
                            }
                            if nx.is_finite() && ny.is_finite() {
                                c.location[0] = nx;
                                c.location[1] = ny;
                            }
                        }
                        let inv_dt = 1.0 / f64::from(step_dt);
                        c.chase_velocity = [
                            (c.location[0] - prev_x) * inv_dt,
                            (c.location[1] - prev_y) * inv_dt,
                            0.0,
                        ];
                        c.phase_elapsed_s =
                            sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                        if c.phase_elapsed_s >= DEFAULT_LEAP_DURATION_SEC {
                            let post_dx = player_loc[0] - c.location[0];
                            let post_dy = player_loc[1] - c.location[1];
                            let post_sq = post_dx * post_dx + post_dy * post_dy;
                            let post_h = if post_sq.is_finite() && post_sq > 0.0 {
                                sqrt_f64(post_sq)
                            } else {
                                0.0
                            };
                            if !c.strike_damage_delivered
                                && post_h <= melee_range + 200.0
                                && c.attack_damage.is_finite()
                                && c.attack_damage > 0.0
                            {
                                attacks.push(RangeHostileAttack {
                                    source_id: c.id.clone(),
                                    source_name: c.name.clone(),
                                    damage: c.attack_damage,
                                });
                            }
                            c.strike_damage_delivered = false;
                            c.leap_cooldown_sec = leap_cd_interval;
                            c.chase_velocity = [0.0; 3];
                            c.behavior_phase = EnemyBehaviorPhase::Chasing;
                            c.phase_elapsed_s = 0.0;
                            state_mutated = true;
                        }
                    }
                    EnemyBehaviorPhase::ThrowingRock => {
                        c.chase_velocity = [0.0; 3];
                        c.phase_elapsed_s =
                            sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                        if !c.strike_damage_delivered
                            && c.phase_elapsed_s >= DEFAULT_THROW_ROCK_RELEASE_SEC
                        {
                            c.strike_damage_delivered = true;
                            if dist <= BULLYMONG_THROW_MAX_RANGE_UU
                                && c.attack_damage.is_finite()
                                && c.attack_damage > 0.0
                            {
                                attacks.push(RangeHostileAttack {
                                    source_id: c.id.clone(),
                                    source_name: c.name.clone(),
                                    damage: c.attack_damage,
                                });
                            }
                        }
                        if c.phase_elapsed_s >= DEFAULT_THROW_ROCK_DURATION_SEC {
                            c.strike_damage_delivered = false;
                            c.throw_rock_cooldown_sec = throw_cd_interval;
                            c.behavior_phase = EnemyBehaviorPhase::Chasing;
                            c.phase_elapsed_s = 0.0;
                            state_mutated = true;
                        }
                    }
                    _ => {
                        if !c.attack_cooldown_sec.is_finite() {
                            c.attack_cooldown_sec = 0.0;
                        }
                        c.attack_cooldown_sec = (c.attack_cooldown_sec - step_dt).max(0.0);

                        if horiz <= melee_range {
                            c.chase_velocity = [0.0; 3];
                            if c.attack_cooldown_sec <= 0.0 {
                                c.behavior_phase = EnemyBehaviorPhase::MeleeWindup;
                                c.phase_elapsed_s = 0.0;
                                c.strike_damage_delivered = false;
                                state_mutated = true;
                            } else if c.behavior_phase != EnemyBehaviorPhase::Idle {
                                c.behavior_phase = EnemyBehaviorPhase::Idle;
                                c.phase_elapsed_s = 0.0;
                            } else {
                                c.phase_elapsed_s =
                                    sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                            }
                        } else if c.can_leap
                            && c.leap_cooldown_sec <= 0.0
                            && (BULLYMONG_LEAP_MIN_RANGE_UU..=BULLYMONG_LEAP_MAX_RANGE_UU)
                                .contains(&horiz)
                        {
                            c.behavior_phase = EnemyBehaviorPhase::Leaping;
                            c.phase_elapsed_s = 0.0;
                            c.strike_damage_delivered = false;
                            state_mutated = true;
                        } else if c.can_throw_rock
                            && c.throw_rock_cooldown_sec <= 0.0
                            && (BULLYMONG_THROW_MIN_RANGE_UU..=BULLYMONG_THROW_MAX_RANGE_UU)
                                .contains(&horiz)
                        {
                            c.behavior_phase = EnemyBehaviorPhase::ThrowingRock;
                            c.phase_elapsed_s = 0.0;
                            c.strike_damage_delivered = false;
                            c.chase_velocity = [0.0; 3];
                            state_mutated = true;
                        } else {
                            let speed = sanitize_non_negative_f64(
                                c.move_speed_uu_per_sec,
                                DEFAULT_BULLYMONG_RUN_SPEED_UU_PER_SEC,
                            );
                            let prev_x = c.location[0];
                            let prev_y = c.location[1];
                            if speed > 0.0 && horiz > DEFAULT_RUSHER_STANDOFF_UU && horiz > 1.0e-6 {
                                let step_dist = (speed * f64::from(step_dt))
                                    .min(horiz - DEFAULT_RUSHER_STANDOFF_UU);
                                let mut nx = c.location[0] + (dx / horiz) * step_dist;
                                let mut ny = c.location[1] + (dy / horiz) * step_dist;
                                let tether = sanitize_non_negative_f64(c.tether_radius_uu, 0.0);
                                if tether > 0.0 {
                                    let spawn_loc = sanitize_v3(c.spawn_location, c.location);
                                    let ox = nx - spawn_loc[0];
                                    let oy = ny - spawn_loc[1];
                                    let off_sq = ox * ox + oy * oy;
                                    if off_sq.is_finite() && off_sq > tether * tether {
                                        let off = sqrt_f64(off_sq);
                                        if off > 1.0e-9 {
                                            let scale = tether / off;
                                            nx = spawn_loc[0] + ox * scale;
                                            ny = spawn_loc[1] + oy * scale;
                                        }
                                    }
                                }
                                if nx.is_finite() && ny.is_finite() {
                                    c.location[0] = nx;
                                    c.location[1] = ny;
                                }
                            }
                            let inv_dt = 1.0 / f64::from(step_dt);
                            c.chase_velocity = [
                                (c.location[0] - prev_x) * inv_dt,
                                (c.location[1] - prev_y) * inv_dt,
                                0.0,
                            ];
                            if c.behavior_phase != EnemyBehaviorPhase::Chasing {
                                c.behavior_phase = EnemyBehaviorPhase::Chasing;
                                c.phase_elapsed_s = 0.0;
                            } else {
                                c.phase_elapsed_s =
                                    sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
                            }
                        }
                    }
                }
                continue;
            }

            // 7. Bounded patrol / strafe / chase locomotion when engaged and not staggered (legacy ranged cadence).
            let prev_loc = c.location;
            if player_alive && c.ai_behavior != EnemyAiBehavior::StationaryDummy {
                let speed = sanitize_non_negative_f64(c.move_speed_uu_per_sec, 0.0);
                let tether = sanitize_non_negative_f64(c.tether_radius_uu, 0.0);
                let spawn_loc = sanitize_v3(c.spawn_location, c.location);
                let eng_range = if c.hostile {
                    sanitize_positive_f64(c.attack_range_uu, DEFAULT_SKIRMISHER_ATTACK_RANGE_UU)
                } else {
                    DEFAULT_SKIRMISHER_ATTACK_RANGE_UU
                };
                if speed > 0.0
                    && tether > 0.0
                    && distance_v3(c.location, player_loc).is_some_and(|d| d <= eng_range)
                {
                    let to_px = player_loc[0] - c.location[0];
                    let to_py = player_loc[1] - c.location[1];
                    let horiz_sq = to_px * to_px + to_py * to_py;
                    if horiz_sq.is_finite() && horiz_sq > 1.0e-8 {
                        let horiz = sqrt_f64(horiz_sq);
                        let dir_x = to_px / horiz;
                        let dir_y = to_py / horiz;
                        let step_dist = speed * f64::from(step_dt);
                        let (move_x, move_y) = match c.ai_behavior {
                            EnemyAiBehavior::StationaryDummy => (0.0, 0.0),
                            EnemyAiBehavior::SkirmisherStrafe => {
                                let phase = if c.ai_phase_sec.is_finite() {
                                    c.ai_phase_sec
                                } else {
                                    0.0
                                };
                                let osc = cos_f64(f64::from(phase) * STRAFE_OSCILLATION_RAD_PER_SEC);
                                let period = (2.0 * std::f64::consts::PI
                                    / PATROL_OSCILLATION_RAD_PER_SEC)
                                    as f32;
                                c.ai_phase_sec = (phase + step_dt).rem_euclid(period);
                                // Tangent perpendicular to line-of-sight: (-dir_y, dir_x).
                                (-dir_y * step_dist * osc, dir_x * step_dist * osc)
                            }
                            EnemyAiBehavior::RusherChase => {
                                if horiz > DEFAULT_RUSHER_STANDOFF_UU {
                                    let adv = step_dist.min(horiz - DEFAULT_RUSHER_STANDOFF_UU);
                                    (dir_x * adv, dir_y * adv)
                                } else {
                                    (0.0, 0.0)
                                }
                            }
                            EnemyAiBehavior::Patrol => {
                                let phase = if c.ai_phase_sec.is_finite() {
                                    c.ai_phase_sec
                                } else {
                                    0.0
                                };
                                let period = (2.0 * std::f64::consts::PI
                                    / PATROL_OSCILLATION_RAD_PER_SEC)
                                    as f32;
                                let next_phase = (phase + step_dt).rem_euclid(period);
                                c.ai_phase_sec = next_phase;
                                let angle =
                                    f64::from(next_phase) * PATROL_OSCILLATION_RAD_PER_SEC;
                                let patrol_r = tether * 0.75;
                                let desired_x = spawn_loc[0] + cos_f64(angle) * patrol_r;
                                let desired_y = spawn_loc[1] + sin_f64(angle) * patrol_r;
                                let pdx = desired_x - c.location[0];
                                let pdy = desired_y - c.location[1];
                                let pdist_sq = pdx * pdx + pdy * pdy;
                                if pdist_sq.is_finite() && pdist_sq > 1.0e-8 {
                                    let pdist = sqrt_f64(pdist_sq);
                                    let adv = step_dist.min(pdist);
                                    (pdx / pdist * adv, pdy / pdist * adv)
                                } else {
                                    (0.0, 0.0)
                                }
                            }
                        };
                        let mut nx = c.location[0] + move_x;
                        let mut ny = c.location[1] + move_y;
                        if nx.is_finite() && ny.is_finite() {
                            let ox = nx - spawn_loc[0];
                            let oy = ny - spawn_loc[1];
                            let off_sq = ox * ox + oy * oy;
                            if off_sq.is_finite() && off_sq > tether * tether {
                                let off = sqrt_f64(off_sq);
                                if off > 1.0e-9 {
                                    let scale = tether / off;
                                    nx = spawn_loc[0] + ox * scale;
                                    ny = spawn_loc[1] + oy * scale;
                                }
                            }
                            if nx.is_finite() && ny.is_finite() {
                                c.location[0] = nx;
                                c.location[1] = ny;
                            }
                        }
                    }
                }
            }

            let inv_dt = 1.0 / f64::from(step_dt);
            let moved_vx = (c.location[0] - prev_loc[0]) * inv_dt;
            let moved_vy = (c.location[1] - prev_loc[1]) * inv_dt;
            c.chase_velocity = [moved_vx, moved_vy, 0.0];
            let next_legacy_phase = if moved_vx * moved_vx + moved_vy * moved_vy > 1.0e-4 {
                EnemyBehaviorPhase::Chasing
            } else {
                EnemyBehaviorPhase::Idle
            };
            if c.behavior_phase != next_legacy_phase {
                c.behavior_phase = next_legacy_phase;
                c.phase_elapsed_s = 0.0;
            } else {
                c.phase_elapsed_s = sanitize_non_negative_f32(c.phase_elapsed_s, 0.0) + step_dt;
            }

            if !c.hostile || !c.can_attack {
                continue;
            }

            // 8. Face player_loc horizontally.
            let dx = player_loc[0] - c.location[0];
            let dy = player_loc[1] - c.location[1];
            let horiz_sq = dx * dx + dy * dy;
            if horiz_sq.is_finite() && horiz_sq > 1.0e-8 {
                let yaw = atan2_f64(dy, dx) as f32;
                if yaw.is_finite() {
                    c.yaw_rad = yaw;
                }
            }

            if !player_alive {
                continue;
            }

            let Some(dist) = distance_v3(c.location, player_loc) else {
                continue;
            };
            let range = sanitize_positive_f64(c.attack_range_uu, 0.0);
            if dist > range {
                continue;
            }

            let interval = sanitize_positive_f32(
                c.attack_interval_sec,
                DEFAULT_SKIRMISHER_ATTACK_INTERVAL_SEC,
            );
            if !c.attack_cooldown_sec.is_finite() {
                c.attack_cooldown_sec = interval;
            }
            c.attack_cooldown_sec -= step_dt;
            if c.attack_cooldown_sec <= 0.0 {
                c.attack_cooldown_sec = interval;
                if c.attack_damage.is_finite() && c.attack_damage > 0.0 {
                    attacks.push(RangeHostileAttack {
                        source_id: c.id.clone(),
                        source_name: c.name.clone(),
                        damage: c.attack_damage,
                    });
                }
            }
        }

        for ev in new_damage_events {
            self.push_damage_event(ev);
        }
        for k in new_kill_events {
            self.push_pending_kill_event(k);
        }
        self.total_hits_registered = self.total_hits_registered.saturating_add(new_dot_hits);
        self.total_respawns = self.total_respawns.saturating_add(new_respawns);
        if state_mutated {
            self.bump_revision();
        }

        attacks
    }

    /// Applies elemental damage with shield absorption, elemental effectiveness multipliers,
    /// Slag amplification, critical / headshot detection + stagger, and deterministic status-effect
    /// proc application (`UNVERIFIED` host stand-in).
    #[allow(clippy::too_many_arguments)]
    pub fn apply_elemental_damage(
        &mut self,
        actor_id: &str,
        raw_damage: f64,
        element: DamageElement,
        is_critical: bool,
        status_dps: f64,
        status_chance: f32,
        hit_world_pos: Option<[f64; 3]>,
    ) -> Option<CombatDamageEvent> {
        if !raw_damage.is_finite() || raw_damage <= 0.0 {
            return None;
        }
        let idx = self
            .combatants
            .iter()
            .position(|c| c.alive && c.id == actor_id)?;
        if self.combatants[idx].is_friendly_npc() {
            return None;
        }

        let (dmg_event, kill_event) = Self::apply_damage_to_combatant(
            &mut self.combatants[idx],
            raw_damage,
            element,
            is_critical,
            false,
            hit_world_pos,
        )?;

        if !dmg_event.killed && self.roll_status_proc(status_chance) {
            let target = &mut self.combatants[idx];
            match element {
                DamageElement::Fire => {
                    target
                        .burn_dot
                        .apply_or_refresh(status_dps, DEFAULT_BURN_DURATION_SEC);
                }
                DamageElement::Shock => {
                    target
                        .electrocute_dot
                        .apply_or_refresh(status_dps, DEFAULT_ELECTROCUTE_DURATION_SEC);
                }
                DamageElement::Corrosive => {
                    target
                        .corrode_dot
                        .apply_or_refresh(status_dps, DEFAULT_CORRODE_DURATION_SEC);
                }
                DamageElement::Slag => {
                    target.slag_remaining_sec = target
                        .slag_remaining_sec
                        .max(DEFAULT_SLAG_DURATION_SEC)
                        .min(MAX_DOT_DURATION_SEC);
                }
                DamageElement::Kinetic | DamageElement::Explosive => {}
            }
        }

        if let Some(kill_ev) = kill_event {
            self.push_pending_kill_event(kill_ev);
        }
        self.total_hits_registered = self.total_hits_registered.saturating_add(1);
        self.push_damage_event(dmg_event.clone());
        self.bump_revision();
        Some(dmg_event)
    }

    /// Traces a 3D firing ray `(origin, direction)` up to `max_range_uu` against all alive
    /// (`can_take_hits()`) range combatants' vertical capsules, registering the nearest hit with
    /// automatic headshot critical detection, elemental effectiveness, and status-effect procs
    /// (`UNVERIFIED` host stand-in).
    ///
    /// Rejects non-finite vectors, zero-length directions, and non-positive ranges/damage cleanly.
    #[allow(clippy::too_many_arguments)]
    pub fn register_ray_hit(
        &mut self,
        origin: [f64; 3],
        direction: [f64; 3],
        max_range_uu: f64,
        raw_damage: f64,
        element: DamageElement,
        status_dps: f64,
        status_chance: f32,
    ) -> Option<RangeHitRegistration> {
        if !all_finite_v3(origin)
            || !all_finite_v3(direction)
            || !max_range_uu.is_finite()
            || max_range_uu <= 0.0
            || !raw_damage.is_finite()
            || raw_damage <= 0.0
        {
            return None;
        }
        let dir_sq = direction[0] * direction[0]
            + direction[1] * direction[1]
            + direction[2] * direction[2];
        if !dir_sq.is_finite() || dir_sq <= 1.0e-12 {
            return None;
        }
        let dir_len = sqrt_f64(dir_sq);
        let dir = [
            direction[0] / dir_len,
            direction[1] / dir_len,
            direction[2] / dir_len,
        ];

        let mut best: Option<(usize, f64, [f64; 3])> = None;
        for (idx, c) in self.combatants.iter().enumerate() {
            if !c.can_take_hits() || !all_finite_v3(c.location) {
                continue;
            }
            if let Some((t, hit_pos)) = ray_intersect_combatant_capsule(origin, dir, max_range_uu, c)
                && best.is_none_or(|(_, best_t, _)| t < best_t)
            {
                best = Some((idx, t, hit_pos));
            }
        }

        let (idx, distance_uu, hit_world_pos) = best?;
        let target_id = self.combatants[idx].id.clone();
        let is_headshot = is_headshot_hit(&self.combatants[idx], hit_world_pos);
        let damage_event = self.apply_elemental_damage(
            &target_id,
            raw_damage,
            element,
            is_headshot,
            status_dps,
            status_chance,
            Some(hit_world_pos),
        )?;
        let kill_event = if damage_event.killed {
            self.pending_kill_events
                .last()
                .filter(|k| k.path == target_id)
                .cloned()
        } else {
            None
        };

        Some(RangeHitRegistration {
            target_id,
            distance_uu,
            hit_world_pos,
            is_headshot,
            damage_event,
            kill_event,
        })
    }

    /// Applies non-critical [`DamageElement::Kinetic`] damage to an alive combatant by `actor_id`
    /// (`UNVERIFIED` host stand-in).
    pub fn apply_damage(&mut self, actor_id: &str, raw_damage: f64) -> Option<CombatDamageEvent> {
        self.apply_elemental_damage(
            actor_id,
            raw_damage,
            DamageElement::Kinetic,
            false,
            0.0,
            0.0,
            None,
        )
    }

    /// Applies positive finite `damage` to an alive combatant matching `path` (`id`).
    ///
    /// Delegates to [`Self::apply_elemental_damage`] with [`DamageElement::Kinetic`] and
    /// `is_critical = false` so existing callers preserve exact HP subtraction semantics, while
    /// preserving `was_fire` on the returned [`RangeKillEvent`] when HP crosses `<= 0.0` (setting
    /// `spawn_loot_drop = true` once per life and marking `loot_dropped = true`).
    pub fn apply_damage_by_path(
        &mut self,
        path: &str,
        damage: f64,
        was_fire: bool,
    ) -> Option<RangeKillEvent> {
        let ev = self.apply_elemental_damage(
            path,
            damage,
            DamageElement::Kinetic,
            false,
            0.0,
            0.0,
            None,
        )?;
        if !ev.killed {
            return None;
        }
        // Pop the matching pending kill event so legacy callers receive it directly without duplication.
        let mut kill_ev = self
            .pending_kill_events
            .iter()
            .rposition(|k| k.path == path)
            .map(|i| self.pending_kill_events.remove(i))?;
        kill_ev.was_fire = was_fire;
        if was_fire {
            kill_ev.killing_element = DamageElement::Fire;
        }
        Some(kill_ev)
    }

    /// Emits [`WorldPawnSnapshot`]s for every tracked combatant (`PawnRole::Enemy`,
    /// `PawnPoseState::Alive` / `Dead`) so `PawnLayer` and `HostTargetRegistry` can render and hit
    /// them cleanly in 3D.
    pub fn to_pawn_snapshots(&self) -> Vec<WorldPawnSnapshot> {
        self.combatants
            .iter()
            .map(SanctuaryRangeCombatant::to_pawn_snapshot)
            .collect()
    }

    /// Emits [`WorldPawnSnapshot`]s carrying each combatant's resolved [`EnemyAnimClipKind`] and
    /// clip playback time for skeletal combat animation (`UNVERIFIED` host mapping).
    pub fn to_animated_pawn_snapshots(&self) -> Vec<WorldPawnSnapshot> {
        self.combatants
            .iter()
            .map(SanctuaryRangeCombatant::to_animated_pawn_snapshot)
            .collect()
    }

    /// Emits `(path, hp, max_hp)` rows matching `HostTargetRegistry::sync_from_vm_snapshots` and
    /// HUD enemy health-bar readouts.
    pub fn pawn_health_table(&self) -> Vec<(String, f32, f32)> {
        self.combatants
            .iter()
            .map(|c| {
                let raw_max = sanitize_positive_f64(c.max_hp, 1.0) as f32;
                let max_hp = if raw_max.is_finite() && raw_max > 0.0 {
                    raw_max
                } else {
                    1.0
                };
                let hp = if c.alive && c.hp.is_finite() {
                    (c.hp.clamp(0.0, f64::from(max_hp))) as f32
                } else {
                    0.0
                };
                (c.id.clone(), hp, max_hp)
            })
            .collect()
    }

    /// Populates map-appropriate hostile outdoor enemy packs (or preserves/spawns the Sanctuary
    /// firing range for `Sanctuary_P`) positioned forward along `player_yaw_rad` with ground-relative
    /// Z and level scaling (`UNVERIFIED` host stand-in).
    ///
    /// Returns the number of combatants spawned (or live Sanctuary range combatants kept intact),
    /// or `0` if `player_pos` or `player_yaw_rad` is non-finite.
    pub fn spawn_map_encounters(
        &mut self,
        map_name: &str,
        player_pos: [f32; 3],
        player_yaw_rad: f32,
        player_level: u8,
    ) -> usize {
        if !all_finite_v3_f32(player_pos) || !player_yaw_rad.is_finite() {
            return 0;
        }
        let pack = MapEncounterPack::for_map(map_name);
        let fwd_x = cos_f64(f64::from(player_yaw_rad));
        let fwd_y = sin_f64(f64::from(player_yaw_rad));
        if !fwd_x.is_finite() || !fwd_y.is_finite() {
            return 0;
        }
        let right_x = -fwd_y;
        let right_y = fwd_x;

        if pack.is_sanctuary_range {
            let has_any_dummy = self.combatants.iter().any(|c| {
                c.id == RANGE_TARGET_DUMMY_ID || RockPaperGenocideElement::is_trial_dummy_id(&c.id)
            });
            if has_any_dummy {
                return self.combatants.iter().filter(|c| c.alive).count();
            }
            self.combatants.clear();
            self.recent_damage_events.clear();
            self.pending_kill_events.clear();
            let target_loc = [
                f64::from(player_pos[0]) + fwd_x * 600.0,
                f64::from(player_pos[1]) + fwd_y * 600.0,
                f64::from(player_pos[2]),
            ];
            return usize::from(self.spawn_target_dummy(target_loc));
        }

        self.combatants.clear();
        self.recent_damage_events.clear();
        self.pending_kill_events.clear();

        let base_lv = player_level.max(1);
        let mut spawned = 0usize;
        for spec in pack.enemies {
            let enemy_lv = if let Some((min_lv, max_lv)) = pack.level_range {
                let clamped = base_lv.clamp(min_lv, max_lv);
                clamped
                    .saturating_add_signed(spec.level_offset)
                    .clamp(min_lv, max_lv)
            } else {
                base_lv.saturating_add_signed(spec.level_offset).max(1)
            };
            let scale_lv = enemy_lv.clamp(1, MAX_ENCOUNTER_SCALE_LEVEL);
            let scale = pow_f64(
                ENCOUNTER_LEVEL_SCALE_BASE,
                f64::from(scale_lv.saturating_sub(1)),
            );
            let clean_scale = if scale.is_finite() && scale > 0.0 {
                scale
            } else {
                1.0
            };

            let loc = [
                f64::from(player_pos[0])
                    + fwd_x * f64::from(spec.forward_dist_uu)
                    + right_x * f64::from(spec.lateral_offset_uu),
                f64::from(player_pos[1])
                    + fwd_y * f64::from(spec.forward_dist_uu)
                    + right_y * f64::from(spec.lateral_offset_uu),
                f64::from(player_pos[2]) + f64::from(spec.z_offset_uu),
            ];
            if !all_finite_v3(loc) {
                continue;
            }
            let to_px = f64::from(player_pos[0]) - loc[0];
            let to_py = f64::from(player_pos[1]) - loc[1];
            let facing = atan2_f64(to_py, to_px) as f32;

            let scaled_hp = (spec.base_hp_lv1 * clean_scale).max(1.0);
            let scaled_shield = (spec.base_shield_lv1 * clean_scale).max(0.0);
            let scaled_dmg =
                clamp_f64_to_non_negative_f32(f64::from(spec.attack_damage_lv1) * clean_scale)
                    .max(1.0);

            let mut combatant = SanctuaryRangeCombatant::new_hostile_skirmisher(loc)
                .with_armor(spec.armor_kind)
                .with_ai_behavior(spec.ai_behavior)
                .with_tether_radius(spec.tether_radius_uu)
                .with_move_speed(spec.move_speed_uu_per_sec)
                .with_level(u32::from(enemy_lv));
            combatant.id = format!("MapEncounter.{}.{}", pack.map_key, spec.id_suffix);
            combatant.name = spec.display_name.to_string();
            combatant.yaw_rad = if facing.is_finite() { facing } else { 0.0 };
            combatant.hp = scaled_hp;
            combatant.max_hp = scaled_hp;
            combatant.attack_damage = scaled_dmg;
            combatant.attack_interval_sec = spec.attack_interval_sec;
            combatant.attack_cooldown_sec = spec.attack_interval_sec;
            combatant.attack_range_uu = spec.attack_range_uu;
            if scaled_shield > 0.0 {
                combatant = combatant.with_shield(scaled_shield);
            }
            if self.spawn_combatant(combatant) {
                spawned += 1;
            }
        }
        spawned
    }
}

/// Detailed outcome of a 3D ray hit registered against an alive firing-range combatant
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct RangeHitRegistration {
    pub target_id: String,
    pub distance_uu: f64,
    pub hit_world_pos: [f64; 3],
    pub is_headshot: bool,
    pub damage_event: CombatDamageEvent,
    pub kill_event: Option<RangeKillEvent>,
}

/// Intersects a unit ray `(origin, dir)` over `[0, max_range_uu]` against a combatant's upright
/// vertical cylinder/capsule approximation `[z - half_h, z + half_h]` with radius `r` (`UNVERIFIED`).
fn ray_intersect_combatant_capsule(
    origin: [f64; 3],
    dir: [f64; 3],
    max_range_uu: f64,
    c: &SanctuaryRangeCombatant,
) -> Option<(f64, [f64; 3])> {
    let half_h = sanitize_positive_f64(
        c.capsule_half_height_uu,
        DEFAULT_COMBATANT_CAPSULE_HALF_HEIGHT_UU,
    );
    let radius = sanitize_positive_f64(c.capsule_radius_uu, DEFAULT_COMBATANT_CAPSULE_RADIUS_UU);
    let z_min = c.location[2] - half_h;
    let z_max = c.location[2] + half_h;

    let ox = origin[0] - c.location[0];
    let oy = origin[1] - c.location[1];
    let a = dir[0] * dir[0] + dir[1] * dir[1];
    let b = 2.0 * (ox * dir[0] + oy * dir[1]);
    let cc = ox * ox + oy * oy - radius * radius;

    let mut best_t: Option<f64> = None;

    // 1. Cylindrical side wall intersections.
    if a > 1.0e-12 {
        let disc = b * b - 4.0 * a * cc;
        if disc.is_finite() && disc >= 0.0 {
            let root = sqrt_f64(disc);
            for t in [(-b - root) / (2.0 * a), (-b + root) / (2.0 * a)] {
                if t.is_finite() && t >= 0.0 && t <= max_range_uu {
                    let hz = origin[2] + dir[2] * t;
                    if hz.is_finite() && hz >= z_min && hz <= z_max {
                        if best_t.is_none_or(|cur| t < cur) {
                            best_t = Some(t);
                        }
                    }
                }
            }
        }
    }

    // 2. Top & bottom horizontal cap discs (handles vertical / steep-angle shots).
    if dir[2].abs() > 1.0e-9 {
        for cap_z in [z_min, z_max] {
            let t = (cap_z - origin[2]) / dir[2];
            if t.is_finite() && t >= 0.0 && t <= max_range_uu {
                let hx = origin[0] + dir[0] * t - c.location[0];
                let hy = origin[1] + dir[1] * t - c.location[1];
                let r_sq = hx * hx + hy * hy;
                if r_sq.is_finite() && r_sq <= radius * radius {
                    if best_t.is_none_or(|cur| t < cur) {
                        best_t = Some(t);
                    }
                }
            }
        }
    }

    // 3. Ray origin already inside the capsule cylinder.
    if cc <= 0.0 && origin[2] >= z_min && origin[2] <= z_max {
        best_t = Some(0.0);
    }

    let t = best_t?;
    let hit = [
        origin[0] + dir[0] * t,
        origin[1] + dir[1] * t,
        origin[2] + dir[2] * t,
    ];
    all_finite_v3(hit).then_some((t, hit))
}

