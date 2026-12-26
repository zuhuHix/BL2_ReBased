use super::*;


// ---------------------------------------------------------------------------------------------------------------
// WorldEncounterDirector: Combat AI, Elemental DoT Ticks, Shield Recharge, Loot Explosions & Respawn
// (HOST STAND-IN, UNVERIFIED in game)
// ---------------------------------------------------------------------------------------------------------------

/// Deterministic loot explosion and XP award emitted once upon an enemy's death (HOST STAND-IN, UNVERIFIED).
#[derive(Debug, Clone, PartialEq)]
pub struct EnemyLootExplosion {
    pub origin: [f32; 3],
    pub enemy_level: u32,
    pub is_boss: bool,
    pub seed: u64,
    pub drop_count: usize,
    pub cash_amount: u32,
    pub xp_awarded: u32,
}

/// Category of ranged/ballistic attack emitted in [`EnemyProjectileShot`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EnemyProjectileKind {
    #[default]
    StandardBullet,
    ThrownBoulder,
    /// Boom's arcing explosive Big Bertha artillery shell (`SouthernShelf_P`; `UNVERIFIED`).
    BigBerthaCannonShell,
    /// Bewm's bouncing/timed Bonus Package MIRV grenade (`SouthernShelf_P`; `UNVERIFIED`).
    BonusPackageGrenade,
    /// Captain Flynt's incendiary fire shot (`SouthernShelf_P`; `UNVERIFIED`).
    IncendiaryShot,
    /// Three Horns Divide (`Ice_P`) Bandit Technical explosive rocket volley (`UNVERIFIED`).
    TechnicalRocket,
    /// Three Horns Divide (`Ice_P`) Bandit Technical mounted machine-gun burst round (`UNVERIFIED`).
    TechnicalMgBurst,
}

/// First-hour enemy & boss behavioral specialization layering cleanly over [`WorldEnemyKind`] without
/// breaking exhaustive matches in other modules (`UNVERIFIED` host combat taxonomy).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FirstHourEnemySubtype {
    #[default]
    Standard,
    /// Bandit Psycho: sprint-rush + buzz-axe melee lunge + reliable stagger on crit (`UNVERIFIED`).
    BanditPsycho,
    /// Bandit Marauder: mid-range strafe + 3..5 round burst rifle + crouch/cover cadence (`UNVERIFIED`).
    BanditMarauder,
    /// Bandit Bruiser: slow heavy shotgun push + high stagger resistance (`UNVERIFIED`).
    BanditBruiser,
    /// Bandit Midget: fast low-profile sprint + compact collision profile (`UNVERIFIED`).
    BanditMidget,
    /// Boom mounted inside Big Bertha turret firing arcing explosive shells (`UNVERIFIED`).
    BoomTurret,
    /// Boom dismounted from Big Bertha fighting aggressively on foot (`UNVERIFIED`).
    BoomOnFoot,
    /// Bewm flanking and lobbing bouncing/timed Bonus Package MIRV grenades (`UNVERIFIED`).
    BewmGrenadier,
    /// Captain Flynt with perch jump-down + Incendiary Flame Cloak / cooldown vulnerability phases (`UNVERIFIED`).
    CaptainFlynt,
    BullymongMonglet,
    BullymongBrute,
    KnuckleDragger,
    /// Three Horns Divide (`Ice_P`) Bandit Technical vehicle-raider (`PopPoint_130` style orbiting/strafing
    /// MG bursts + telegraphed rocket volley with vulnerable cooldown window; `UNVERIFIED`).
    BanditTechnical,
    /// Three Horns (`Ice_P` / `Frost_P`) Nomad shield-bearer boss Bad Maw: heavy shotgun push, high poise,
    /// boss stagger immunity & `< 50%` HP enraged phase (`UNVERIFIED`).
    BadMaw,
    /// Nomad carrying a heavy frontal door-shield: deflects non-explosive frontal body hits while head,
    /// feet, flank, explosive splash, and sustained-stagger expose windows bypass (`UNVERIFIED` host stand-in).
    NomadShieldBearer,
    /// Suicide Psycho rushing with a live grenade: arms a proximity fuse (`1.8 s` -> `240 uu` blast) when
    /// closing in, or drops the live grenade on headshot/kill before detonation (`UNVERIFIED` host stand-in).
    SuicidePsycho,
}

/// Target anatomical zone evaluated against frontal physical door/riot shields (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EnemyShieldHitZone {
    /// Center-mass / torso covered by a frontal Nomad or Bad Maw physical shield (`UNVERIFIED`).
    #[default]
    Body,
    /// Exposed head/top margin above the shield rim — bypasses frontal deflection (`UNVERIFIED`).
    Head,
    /// Exposed lower shins/feet below the shield rim — bypasses frontal deflection (`UNVERIFIED`).
    Feet,
}

/// Minimum visual/physical scale factor for Badass tier enemies (`UNVERIFIED` host stand-in).
pub const BADASS_SCALE_MIN: f32 = 1.25;
/// Maximum visual/physical scale factor for Badass tier enemies (`UNVERIFIED` host stand-in).
pub const BADASS_SCALE_MAX: f32 = 1.40;

/// Host stand-in Nomad / Badass Nomad frontal door-shield deflection cone half-angle cosine (~50 deg; `UNVERIFIED`).
pub const NOMAD_SHIELD_CONE_COS: f64 = 0.642_787_6;
/// Host stand-in expose window (seconds) opened when a Nomad shield bearer absorbs sustained stagger (`UNVERIFIED`).
pub const NOMAD_SHIELD_EXPOSE_WINDOW_SEC: f32 = 1.80;
/// Cumulative damage fraction of `max_hp` triggering a Nomad door-shield stagger-expose window (`UNVERIFIED`).
pub const NOMAD_SHIELD_STAGGER_ACCUM_THRESHOLD_FRAC: f32 = 0.18;
/// Host stand-in expose window (seconds) opened when Bad Maw's boss riot shield breaks under sustained
/// stagger or heavy explosive impact (`UNVERIFIED`).
pub const BAD_MAW_SHIELD_EXPOSE_WINDOW_SEC: f32 = 1.60;
/// Cumulative damage fraction of `max_hp` triggering a Bad Maw riot-shield stagger-expose window (`UNVERIFIED`).
pub const BAD_MAW_SHIELD_STAGGER_ACCUM_THRESHOLD_FRAC: f32 = 0.25;
/// Symbolic SFX cue tag emitted when a Nomad door-shield deflects a frontal body hit (`UNVERIFIED`).
pub const NOMAD_SHIELD_RICOCHET_SFX: &str = "nomad_door_shield_ricochet";

/// Psycho frenzy health fraction threshold (`< 40%` HP; `UNVERIFIED` host stand-in).
pub const PSYCHO_FRENZY_HEALTH_FRAC: f32 = 0.40;
/// Psycho frenzy movement speed multiplier below `40%` HP (`UNVERIFIED` host stand-in).
pub const PSYCHO_FRENZY_SPEED_MULT: f32 = 1.38;
/// Psycho frenzy melee damage multiplier below `40%` HP (`UNVERIFIED` host stand-in).
pub const PSYCHO_FRENZY_MELEE_DAMAGE_MULT: f32 = 1.30;
/// Psycho frenzy attack cooldown multiplier below `40%` HP (`UNVERIFIED` host stand-in).
pub const PSYCHO_FRENZY_COOLDOWN_MULT: f32 = 0.72;

/// Suicide Psycho proximity arm range, uu (`UNVERIFIED` host stand-in).
pub const SUICIDE_PSYCHO_ARM_RANGE_UU: f64 = 480.0;
/// Suicide Psycho live-grenade arm-to-detonation fuse duration, seconds (`UNVERIFIED` host stand-in).
pub const SUICIDE_PSYCHO_FUSE_SEC: f32 = 1.80;
/// Suicide Psycho grenade detonation blast radius, uu (`UNVERIFIED` host stand-in).
pub const SUICIDE_PSYCHO_BLAST_RADIUS_UU: f32 = 240.0;
/// Suicide Psycho grenade blast damage multiplier over base melee damage (`UNVERIFIED` host stand-in).
pub const SUICIDE_PSYCHO_BLAST_DAMAGE_MULT: f32 = 2.50;
/// Maximum simultaneous dropped live grenades tracked by [`WorldEncounterDirector`] (`UNVERIFIED`).
pub const MAX_DROPPED_LIVE_GRENADES: usize = 16;

/// Explicit readable telegraph window (seconds) before a Bullymong boulder release, interruptible by crit
/// stagger (`UNVERIFIED` host stand-in; `BULLYMONG_THROW_DURATION_SEC` stays `1.36 s` for throw animation parity).
pub const BULLYMONG_BOULDER_TELEGRAPH_SEC: f32 = 0.65;

/// Badass tier & optional elemental aura modifier attached to an enemy instance (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BadassModifier {
    /// Physical/visual scale multiplier clamped strictly to `1.25..=1.40` (`UNVERIFIED`).
    pub scale_factor: f32,
    /// Maximum health multiplier (`UNVERIFIED`).
    pub hp_mult: f32,
    /// Maximum shield multiplier (`UNVERIFIED`).
    pub shield_mult: f32,
    /// Outgoing attack damage multiplier (`UNVERIFIED`).
    pub damage_mult: f32,
    /// XP award multiplier (`UNVERIFIED`).
    pub xp_mult: f32,
    /// Bonus loot drop count added on death (`UNVERIFIED`).
    pub loot_bonus_drops: usize,
    /// Optional elemental aura infusing attacks and granting matching elemental resistance (`UNVERIFIED`).
    pub elemental_aura: Option<ElementalDotKind>,
    /// Incoming damage multiplier when struck by `elemental_aura` (`0.25` = 75% resistance; `UNVERIFIED`).
    pub elemental_resistance_mult: f32,
}

impl Default for BadassModifier {
    fn default() -> Self {
        Self::standard()
    }
}

impl BadassModifier {
    /// Standard non-elemental Badass modifier (`UNVERIFIED` host stand-in).
    pub const fn standard() -> Self {
        Self {
            scale_factor: 1.30,
            hp_mult: 2.60,
            shield_mult: 2.20,
            damage_mult: 1.45,
            xp_mult: 3.0,
            loot_bonus_drops: 2,
            elemental_aura: None,
            elemental_resistance_mult: 1.0,
        }
    }

    /// Elemental Badass modifier granting matching resistance and elemental-infused attacks (`UNVERIFIED`).
    pub const fn elemental(element: ElementalDotKind) -> Self {
        Self {
            scale_factor: 1.35,
            hp_mult: 2.85,
            shield_mult: 2.40,
            damage_mult: 1.55,
            xp_mult: 3.5,
            loot_bonus_drops: 3,
            elemental_aura: Some(element),
            elemental_resistance_mult: 0.25,
        }
    }

    /// Overrides `scale_factor`, clamped strictly to `BADASS_SCALE_MIN..=BADASS_SCALE_MAX` (`UNVERIFIED`).
    pub fn with_scale(mut self, scale_factor: f32) -> Self {
        self.scale_factor = if scale_factor.is_finite() {
            scale_factor.clamp(BADASS_SCALE_MIN, BADASS_SCALE_MAX)
        } else {
            BADASS_SCALE_MIN
        };
        self
    }

    /// Returns a NaN/Inf-safe sanitized copy with bounded multipliers (`UNVERIFIED`).
    pub fn sanitized(self) -> Self {
        let safe_pos = |v: f32, fallback: f32, max_v: f32| {
            if v.is_finite() && v > 0.0 {
                v.clamp(0.1, max_v)
            } else {
                fallback
            }
        };
        Self {
            scale_factor: if self.scale_factor.is_finite() {
                self.scale_factor.clamp(BADASS_SCALE_MIN, BADASS_SCALE_MAX)
            } else {
                1.30
            },
            hp_mult: safe_pos(self.hp_mult, 2.60, 20.0),
            shield_mult: safe_pos(self.shield_mult, 2.20, 20.0),
            damage_mult: safe_pos(self.damage_mult, 1.45, 10.0),
            xp_mult: safe_pos(self.xp_mult, 3.0, 20.0),
            loot_bonus_drops: self.loot_bonus_drops.min(8),
            elemental_aura: self.elemental_aura,
            elemental_resistance_mult: if self.elemental_resistance_mult.is_finite() {
                self.elemental_resistance_mult.clamp(0.0, 1.0)
            } else {
                0.25
            },
        }
    }

    /// Incoming elemental damage multiplier granted by this modifier's aura (`UNVERIFIED`).
    pub fn incoming_element_mult(self, element: Option<ElementalDotKind>) -> f32 {
        match (self.elemental_aura, element) {
            (Some(aura), Some(hit)) if aura == hit => {
                if self.elemental_resistance_mult.is_finite() {
                    self.elemental_resistance_mult.clamp(0.0, 1.0)
                } else {
                    0.25
                }
            }
            _ => 1.0,
        }
    }
}

/// Live-grenade proximity fuse state carried by a [`FirstHourEnemySubtype::SuicidePsycho`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SuicidePsychoFuseState {
    pub armed: bool,
    pub remaining_fuse_sec: f32,
    pub blast_radius_uu: f32,
    pub dropped_on_kill: bool,
}

impl Default for SuicidePsychoFuseState {
    fn default() -> Self {
        Self {
            armed: false,
            remaining_fuse_sec: SUICIDE_PSYCHO_FUSE_SEC,
            blast_radius_uu: SUICIDE_PSYCHO_BLAST_RADIUS_UU,
            dropped_on_kill: false,
        }
    }
}

/// Live grenade dropped when an armed Suicide Psycho is headshotted/killed before detonation (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DroppedLiveGrenade {
    pub source_entity_id: u64,
    pub origin_uu: [f64; 3],
    pub remaining_fuse_sec: f32,
    pub blast_radius_uu: f32,
    pub damage: f32,
    pub element: Option<ElementalDotKind>,
}

/// Detonation event emitted when a Suicide Psycho's live grenade explodes (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SuicideDetonationEvent {
    pub source_entity_id: u64,
    pub origin_uu: [f32; 3],
    pub blast_radius_uu: f32,
    pub damage: f32,
    pub player_hit: bool,
    pub from_dropped_grenade: bool,
    pub element: Option<ElementalDotKind>,
}

/// Three Horns Divide (`Ice_P`) Bandit Technical vehicle-raider combat phase (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TechnicalRaiderPhase {
    #[default]
    OrbitStrafe,
    VolleyTelegraph,
    VolleyFiring,
    /// Post-volley overheat / reload vulnerability window: reduced speed + 1.25x damage taken (`UNVERIFIED`).
    VulnerableCooldown,
}

/// Per-instance Bandit Technical vehicle-raider combat state (`Ice_P`; `UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BanditTechnicalState {
    pub phase: TechnicalRaiderPhase,
    pub orbit_dir: f32,
    pub orbit_switch_timer_sec: f32,
    pub mg_burst_cooldown_sec: f32,
    pub volley_cooldown_sec: f32,
    pub vulnerable_remaining_sec: f32,
    pub rockets_remaining: u8,
    pub rocket_interval_sec: f32,
}

impl Default for BanditTechnicalState {
    fn default() -> Self {
        Self {
            phase: TechnicalRaiderPhase::OrbitStrafe,
            orbit_dir: 1.0,
            orbit_switch_timer_sec: 4.5,
            mg_burst_cooldown_sec: 0.4,
            volley_cooldown_sec: 2.2,
            vulnerable_remaining_sec: 0.0,
            rockets_remaining: 0,
            rocket_interval_sec: 0.0,
        }
    }
}

/// Reason Boom dismounted Big Bertha to fight on foot (`UNVERIFIED` host boss phase).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BoomDismountReason {
    TurretHealthThreshold,
    BewmDefeated,
    CloseRangePressure,
}

/// Captain Flynt multi-phase boss combat state (`SouthernShelf_P`; `UNVERIFIED` host boss phases).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FlyntPhase {
    PerchIntro,
    #[default]
    NormalCombat,
    /// Ignited Incendiary Flame Cloak active: 100% fire damage immunity + blazing melee charge/shockwave
    /// + incendiary DoT aura (`UNVERIFIED`).
    FlameCloakActive,
    /// Clear post-cloak cooldown vulnerability window (`8.5 s` default; `UNVERIFIED`).
    FlameCloakCooldownVulnerable,
}

/// Per-instance Captain Flynt boss phase timers & aura tracker (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlyntBossState {
    pub phase: FlyntPhase,
    pub has_jumped_from_perch: bool,
    pub cloak_remaining_sec: f32,
    pub cloak_cooldown_sec: f32,
    pub aura_tick_accum_sec: f32,
    pub engaged_sec: f32,
    pub charge_shockwave_cooldown_sec: f32,
    /// Monotonic count of readable phase transitions (`PerchJump`, `FlameCloakActive`,
    /// `FlameCloakCooldownVulnerable`; `UNVERIFIED`).
    pub phase_transition_count: u32,
}

impl Default for FlyntBossState {
    fn default() -> Self {
        Self {
            phase: FlyntPhase::NormalCombat,
            has_jumped_from_perch: false,
            cloak_remaining_sec: 0.0,
            cloak_cooldown_sec: 0.0,
            aura_tick_accum_sec: 0.0,
            engaged_sec: 0.0,
            charge_shockwave_cooldown_sec: 0.0,
            phase_transition_count: 0,
        }
    }
}

/// Telegraphed boss or elite enemy warning emitted during [`WorldEncounterDirector::step_with_collision`]
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BossTelegraphKind {
    BigBerthaCannon,
    BewmGrenade,
    FlyntFlameCloak,
    /// Captain Flynt Flame Cloak vented and entered its post-cloak vulnerable cooldown window (`UNVERIFIED`).
    FlyntCloakCooldown,
    FlyntPerchJump,
    BullymongLeap,
    BullymongBoulder,
    /// Three Horns Divide (`Ice_P`) Bandit Technical rocket volley telegraph (`UNVERIFIED`).
    TechnicalRocketVolley,
}

/// World-space boss/archetype telegraph warning emitted on windup or phase activation (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BossTelegraphEvent {
    pub attacker_id: u64,
    pub kind: BossTelegraphKind,
    pub origin: [f32; 3],
    pub target: [f32; 3],
    pub radius_uu: f32,
    pub windup_sec: f32,
}

/// Host stand-in Boom Big Bertha cannon telegraph windup duration, seconds (`UNVERIFIED`).
pub const BOOM_CANNON_TELEGRAPH_SEC: f32 = 0.95;
/// Host stand-in Boom Big Bertha cannon cooldown between shots, seconds (`UNVERIFIED`).
pub const BOOM_CANNON_COOLDOWN_SEC: f32 = 3.2;
/// Host stand-in Boom Big Bertha shell AoE blast radius, uu (`UNVERIFIED`).
pub const BOOM_CANNON_BLAST_RADIUS_UU: f32 = 360.0;
/// Host stand-in Boom Big Bertha shell nominal speed, uu/s (`UNVERIFIED`).
pub const BOOM_CANNON_SPEED_UU_S: f32 = 1_500.0;
/// Host stand-in Boom Big Bertha shell gravity, uu/s^2 (`UNVERIFIED`).
pub const BOOM_CANNON_GRAVITY_UU_S2: f32 = 900.0;
/// Host stand-in Boom Big Bertha shell knockback impulse speed, uu/s (`UNVERIFIED`).
pub const BOOM_CANNON_KNOCKBACK_SPEED_UU_S: f32 = 540.0;
/// Host stand-in Boom turret dismount health fraction threshold (`<= 60%` HP; `UNVERIFIED`).
pub const BOOM_DISMOUNT_HEALTH_FRAC: f32 = 0.60;

/// Host stand-in Bewm Bonus Package MIRV grenade throw telegraph windup, seconds (`UNVERIFIED`).
pub const BEWM_GRENADE_WINDUP_SEC: f32 = 0.65;
/// Host stand-in Bewm grenade cooldown between throws, seconds (`UNVERIFIED`).
pub const BEWM_GRENADE_COOLDOWN_SEC: f32 = 3.6;
/// Host stand-in Bewm Bonus Package MIRV grenade fuse duration, seconds (`UNVERIFIED`).
pub const BEWM_GRENADE_FUSE_SEC: f32 = 1.65;
/// Host stand-in Bewm Bonus Package MIRV grenade blast radius, uu (`UNVERIFIED`).
pub const BEWM_GRENADE_BLAST_RADIUS_UU: f32 = 340.0;
/// Host stand-in Bewm Bonus Package MIRV grenade child cluster count (`UNVERIFIED`).
pub const BEWM_GRENADE_MIRV_CHILDREN: u8 = 4;

/// Host stand-in Captain Flynt Flame Cloak active duration, seconds (`UNVERIFIED`).
pub const FLYNT_FLAME_CLOAK_DURATION_SEC: f32 = 6.0;
/// Host stand-in Captain Flynt post-cloak vulnerable cooldown window, seconds (`UNVERIFIED`).
pub const FLYNT_FLAME_CLOAK_COOLDOWN_SEC: f32 = 8.5;
/// Host stand-in Captain Flynt incendiary aura radius during Flame Cloak, uu (`UNVERIFIED`).
pub const FLYNT_FLAME_AURA_RADIUS_UU: f64 = 260.0;
/// Host stand-in Captain Flynt incendiary aura tick period, seconds (`UNVERIFIED`).
pub const FLYNT_FLAME_AURA_TICK_SEC: f32 = 0.50;
/// Host stand-in Captain Flynt melee shockwave radius during Flame Cloak charge, uu (`UNVERIFIED`).
pub const FLYNT_SHOCKWAVE_RADIUS_UU: f64 = 300.0;

/// Host stand-in Three Horns Divide (`Ice_P`) Bandit Technical minimum orbit radius, uu (`UNVERIFIED`).
pub const TECHNICAL_ORBIT_MIN_RANGE_UU: f64 = 750.0;
/// Host stand-in Three Horns Divide (`Ice_P`) Bandit Technical maximum orbit radius, uu (`UNVERIFIED`).
pub const TECHNICAL_ORBIT_MAX_RANGE_UU: f64 = 1_450.0;
/// Host stand-in Bandit Technical rocket volley telegraph duration, seconds (`UNVERIFIED`).
pub const TECHNICAL_VOLLEY_TELEGRAPH_SEC: f32 = 0.85;
/// Host stand-in Bandit Technical cooldown between rocket volleys, seconds (`UNVERIFIED`).
pub const TECHNICAL_VOLLEY_COOLDOWN_SEC: f32 = 6.5;
/// Host stand-in Bandit Technical vulnerable overheat/reload window after rocket volley, seconds (`UNVERIFIED`).
pub const TECHNICAL_VULNERABLE_WINDOW_SEC: f32 = 3.2;
/// Host stand-in Bandit Technical rockets fired per volley (`UNVERIFIED`).
pub const TECHNICAL_ROCKET_VOLLEY_COUNT: u8 = 3;
/// Host stand-in Bandit Technical rocket speed, uu/s (`UNVERIFIED`).
pub const TECHNICAL_ROCKET_SPEED_UU_S: f32 = 1_650.0;
/// Host stand-in Bandit Technical rocket AoE blast radius, uu (`UNVERIFIED`).
pub const TECHNICAL_ROCKET_BLAST_RADIUS_UU: f32 = 240.0;
/// Host stand-in Bandit Technical mounted MG burst round speed, uu/s (`UNVERIFIED`).
pub const TECHNICAL_MG_BURST_SPEED_UU_S: f32 = 2_800.0;
/// Host stand-in damage multiplier taken by Bandit Technical during its vulnerable cooldown window (`UNVERIFIED`).
pub const TECHNICAL_VULNERABLE_DAMAGE_MULT: f32 = 1.25;

/// Host stand-in minimum horizontal separation between Bullymong pack members so they never stack on one pixel, uu (`UNVERIFIED`).
pub const BULLYMONG_PACK_MIN_SEPARATION_UU: f64 = 110.0;
/// Host stand-in Bullymong pack separation steering speed, uu/s (`UNVERIFIED`).
pub const BULLYMONG_PACK_SEPARATION_SPEED_UU_S: f64 = 240.0;
/// Host stand-in post-leash re-aggro grace period after returning home before auto-re-engaging, seconds (`UNVERIFIED`).
pub const LEASH_REAGGRO_GRACE_SEC: f32 = 1.5;

/// One reinforcement wave stage in a [`MultiWaveEncounterSpec`] (`UNVERIFIED` host pacing helper).
#[derive(Debug, Clone, PartialEq)]
pub struct WaveReinforcementStage {
    pub wave_index: usize,
    /// Trigger this wave once active alive enemies in the encounter drop to `<= trigger_alive_threshold` (`UNVERIFIED`).
    pub trigger_alive_threshold: usize,
    /// Minimum pacing delay (seconds) since the previous wave spawned (`UNVERIFIED`).
    pub min_delay_after_prev_sec: f32,
    pub spawns: Vec<ScriptedEnemySpawn>,
}

/// Multi-wave encounter specification for first-hour arenas such as Liar's Berg & Flynt's Ship (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct MultiWaveEncounterSpec {
    pub encounter_tag: String,
    pub initial_wave: Vec<ScriptedEnemySpawn>,
    pub reinforcement_waves: Vec<WaveReinforcementStage>,
    /// Optional per-encounter leash range override applied to every enemy spawned by this encounter (`UNVERIFIED`).
    pub leash_range_uu: Option<f64>,
}

/// Event emitted when a multi-wave encounter spawns a reinforcement wave (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WavePacingEvent {
    pub encounter_tag: String,
    pub wave_index: usize,
    pub spawned_entity_ids: Vec<u64>,
    pub alive_before_spawn: usize,
}

#[derive(Debug, Clone)]
pub(super) struct MultiWaveRuntimeState {
    pub(super) encounter_tag: String,
    pub(super) leash_range_uu: Option<f64>,
    pub(super) next_stage_cursor: usize,
    pub(super) total_waves: usize,
    pub(super) elapsed_since_last_wave_sec: f32,
    pub(super) stages: Vec<WaveReinforcementStage>,
}

/// Builds a synthetic host stand-in multi-wave encounter spec for Liar's Berg (`SouthernShelf_P`; `UNVERIFIED`).
pub fn liars_berg_multi_wave_spec(anchor: [f64; 3], enemy_level: u32) -> MultiWaveEncounterSpec {
    let lvl = enemy_level.max(1);
    let mk = |id: &str, dx: f64, dy: f64, archetype: WorldEnemyKind, name: &str| ScriptedEnemySpawn {
        scripted_id: id.to_string(),
        level_name: "SouthernShelf_P".to_string(),
        location: [anchor[0] + dx, anchor[1] + dy, anchor[2]],
        yaw_deg: 180.0,
        archetype,
        level: lvl,
        max_hp_override: None,
        max_shield_override: None,
        display_name_override: Some(name.to_string()),
        boss_id: None,
        encounter_tag: Some("liars_berg_wave".to_string()),
        blueprint: None,
    };
    MultiWaveEncounterSpec {
        encounter_tag: "liars_berg_wave".to_string(),
        initial_wave: vec![
            mk("lb_w1_psycho_0", 420.0, -140.0, WorldEnemyKind::PsychoMelee, "Bandit Psycho"),
            mk("lb_w1_marauder_0", 620.0, 140.0, WorldEnemyKind::MarauderRanged, "Bandit Marauder"),
            mk("lb_w1_midget_0", 480.0, 260.0, WorldEnemyKind::PsychoMelee, "Bandit Midget"),
        ],
        reinforcement_waves: vec![
            WaveReinforcementStage {
                wave_index: 2,
                trigger_alive_threshold: 1,
                min_delay_after_prev_sec: 0.25,
                spawns: vec![
                    mk("lb_w2_psycho_0", 720.0, -220.0, WorldEnemyKind::PsychoMelee, "Bandit Psycho"),
                    mk("lb_w2_marauder_0", 840.0, 180.0, WorldEnemyKind::MarauderRanged, "Bandit Marauder"),
                ],
            },
            WaveReinforcementStage {
                wave_index: 3,
                trigger_alive_threshold: 0,
                min_delay_after_prev_sec: 0.25,
                spawns: vec![
                    mk("lb_w3_bruiser_0", 780.0, 0.0, WorldEnemyKind::MarauderRanged, "Bandit Bruiser"),
                    mk("lb_w3_marauder_0", 900.0, -180.0, WorldEnemyKind::MarauderRanged, "Bandit Marauder"),
                ],
            },
        ],
        leash_range_uu: Some(2_400.0),
    }
}

/// Builds a synthetic host stand-in multi-wave encounter spec for Captain Flynt's Ship (`SouthernShelf_P`; `UNVERIFIED`).
pub fn flynt_ship_multi_wave_spec(anchor: [f64; 3], enemy_level: u32) -> MultiWaveEncounterSpec {
    let lvl = enemy_level.max(1);
    let mk = |id: &str, dx: f64, dy: f64, archetype: WorldEnemyKind, name: &str| ScriptedEnemySpawn {
        scripted_id: id.to_string(),
        level_name: "SouthernShelf_P".to_string(),
        location: [anchor[0] + dx, anchor[1] + dy, anchor[2]],
        yaw_deg: 180.0,
        archetype,
        level: lvl,
        max_hp_override: None,
        max_shield_override: None,
        display_name_override: Some(name.to_string()),
        boss_id: None,
        encounter_tag: Some("flynt_ship_wave".to_string()),
        blueprint: None,
    };
    MultiWaveEncounterSpec {
        encounter_tag: "flynt_ship_wave".to_string(),
        initial_wave: vec![
            mk("fs_w1_marauder_0", 540.0, -180.0, WorldEnemyKind::MarauderRanged, "Bandit Marauder"),
            mk("fs_w1_psycho_0", 460.0, 180.0, WorldEnemyKind::PsychoMelee, "Bandit Psycho"),
        ],
        reinforcement_waves: vec![WaveReinforcementStage {
            wave_index: 2,
            trigger_alive_threshold: 1,
            min_delay_after_prev_sec: 0.25,
            spawns: vec![
                mk("fs_w2_bruiser_0", 680.0, -120.0, WorldEnemyKind::MarauderRanged, "Bandit Bruiser"),
                mk("fs_w2_midget_0", 560.0, 220.0, WorldEnemyKind::PsychoMelee, "Bandit Midget"),
            ],
        }],
        leash_range_uu: Some(2_600.0),
    }
}

/// Builds a synthetic host stand-in encounter spec for the Three Horns Divide (`Ice_P`) Bloodshot Ramparts
/// Gatekeeper **Bad Maw** flanked by his **Merry Midgets** escort (`UNVERIFIED` clean-room stand-in).
pub fn bad_maw_gatekeeper_encounter_spec(anchor: [f64; 3], enemy_level: u32) -> MultiWaveEncounterSpec {
    let safe_anchor = if anchor.iter().all(|c| c.is_finite()) {
        anchor
    } else {
        [0.0, 0.0, 0.0]
    };
    let lvl = enemy_level.max(1);
    let mk = |id: &str, dx: f64, dy: f64, archetype: WorldEnemyKind, name: &str, boss_id: Option<&str>| {
        ScriptedEnemySpawn {
            scripted_id: id.to_string(),
            level_name: "Ice_P".to_string(),
            location: [safe_anchor[0] + dx, safe_anchor[1] + dy, safe_anchor[2]],
            yaw_deg: 180.0,
            archetype,
            level: lvl,
            max_hp_override: None,
            max_shield_override: None,
            display_name_override: Some(name.to_string()),
            boss_id: boss_id.map(str::to_string),
            encounter_tag: Some("bad_maw_gatekeeper".to_string()),
            blueprint: None,
        }
    };
    MultiWaveEncounterSpec {
        encounter_tag: "bad_maw_gatekeeper".to_string(),
        initial_wave: vec![
            mk("bad_maw", 0.0, 0.0, WorldEnemyKind::MarauderRanged, "Bad Maw", Some("bad_maw")),
            mk("merry_midget_0", 120.0, -140.0, WorldEnemyKind::PsychoMelee, "Merry Midget", None),
            mk("merry_midget_1", 120.0, 140.0, WorldEnemyKind::PsychoMelee, "Merry Midget", None),
            mk("merry_midget_2", -90.0, 180.0, WorldEnemyKind::PsychoMelee, "Merry Midget", None),
        ],
        reinforcement_waves: vec![WaveReinforcementStage {
            wave_index: 2,
            trigger_alive_threshold: 2,
            min_delay_after_prev_sec: 0.50,
            spawns: vec![
                mk("merry_midget_3", 260.0, -190.0, WorldEnemyKind::PsychoMelee, "Merry Midget", None),
                mk("merry_midget_4", 260.0, 190.0, WorldEnemyKind::PsychoMelee, "Merry Midget", None),
            ],
        }],
        leash_range_uu: Some(2_800.0),
    }
}

/// Infers [`FirstHourEnemySubtype`] from `archetype`, `scripted_id`, `spawn_id`, and `display_name` (`UNVERIFIED`).
pub fn infer_first_hour_subtype(
    archetype: WorldEnemyKind,
    scripted_id: Option<&str>,
    spawn_id: &str,
    display_name: &str,
) -> FirstHourEnemySubtype {
    let has_token = |needle: &str| -> bool {
        for cand in [scripted_id.unwrap_or(""), spawn_id, display_name] {
            let lower = cand.to_ascii_lowercase();
            if lower.contains(needle) {
                return true;
            }
        }
        false
    };
    if archetype == WorldEnemyKind::BossBoomBewm {
        if has_token("boomboom") || has_token("cannonturret") || has_token("big_boom") {
            return FirstHourEnemySubtype::BoomTurret;
        }
        if has_token("little_boom") {
            return FirstHourEnemySubtype::BewmGrenadier;
        }
        return match infer_dual_boss_member_id("boom_bewm", scripted_id, spawn_id, display_name) {
            Some("bewm") => FirstHourEnemySubtype::BewmGrenadier,
            _ => FirstHourEnemySubtype::BoomTurret,
        };
    }
    if archetype == WorldEnemyKind::BossCaptainFlynt {
        return FirstHourEnemySubtype::CaptainFlynt;
    }
    if archetype == WorldEnemyKind::BossKnuckleDragger {
        return FirstHourEnemySubtype::KnuckleDragger;
    }
    if has_token("bad_maw") || has_token("badmaw") || has_token("bad maw") {
        return FirstHourEnemySubtype::BadMaw;
    }
    if has_token("suicide_psycho") || has_token("suicidepsycho") || has_token("suicide") {
        return FirstHourEnemySubtype::SuicidePsycho;
    }
    if has_token("nomad_shield")
        || has_token("nomadshield")
        || has_token("nomad shield")
        || has_token("shield_bearer")
        || has_token("shieldbearer")
        || has_token("shield bearer")
        || has_token("door_shield")
        || has_token("door shield")
    {
        return FirstHourEnemySubtype::NomadShieldBearer;
    }
    if has_token("technical") || has_token("bandit_vehicle") || has_token("poppoint_130") {
        return FirstHourEnemySubtype::BanditTechnical;
    }
    if has_token("bruiser") || has_token("nomad") {
        return FirstHourEnemySubtype::BanditBruiser;
    }
    if has_token("midget") || has_token("tink") {
        return FirstHourEnemySubtype::BanditMidget;
    }
    match archetype {
        WorldEnemyKind::PsychoMelee => FirstHourEnemySubtype::BanditPsycho,
        WorldEnemyKind::MarauderRanged => FirstHourEnemySubtype::BanditMarauder,
        WorldEnemyKind::BullymongMonglet => FirstHourEnemySubtype::BullymongMonglet,
        WorldEnemyKind::BullymongAdult => FirstHourEnemySubtype::BullymongBrute,
        _ => FirstHourEnemySubtype::Standard,
    }
}

/// Ranged projectile or parabolic boulder fired by an enemy toward the player (HOST STAND-IN, UNVERIFIED in game).
#[derive(Debug, Clone, PartialEq)]
pub struct EnemyProjectileShot {
    pub attacker_id: u64,
    pub origin: [f32; 3],
    pub direction: [f32; 3],
    pub speed_uu: f32,
    /// Exact launch velocity vector `(vx, vy, vz)` in uu/s (`direction * speed_uu`; for parabolic boulders this
    /// includes the ballistic upward lift `vz = (dz + 0.5 * g * T * T) / T`, UNVERIFIED in game).
    pub initial_velocity: [f32; 3],
    /// Downward gravity magnitude in uu/s^2 (`0.0` for straight ranged projectiles, [`BOULDER_GRAVITY_UU_S2`]
    /// for parabolic Bullymong / Knuckle Dragger boulders; UNVERIFIED in game).
    pub gravity_uu_s2: f32,
    /// Estimated ballistic flight duration `T` in seconds (`clamp(dist / speed, 0.35, 1.8)` for boulders; UNVERIFIED).
    pub flight_time_sec: f32,
    /// True when this shot is a parabolic ballistic boulder throw subject to `gravity_uu_s2`.
    pub is_ballistic: bool,
    pub damage: f32,
    pub element: Option<ElementalDotKind>,
    /// Specific projectile class (bullet, boulder, Big Bertha cannon shell, Bewm MIRV grenade, fire shot; `UNVERIFIED`).
    pub projectile_kind: EnemyProjectileKind,
    /// AoE blast radius in uu (`> 0.0` for Big Bertha cannon shells and Bewm grenades; `UNVERIFIED`).
    pub blast_radius_uu: f32,
    /// Outward knockback impulse speed on detonation, uu/s (`UNVERIFIED`).
    pub knockback_speed_uu_s: f32,
    /// Timed fuse in seconds for bouncing/MIRV grenades (`0.0` for impact-detonated shots; `UNVERIFIED`).
    pub fuse_time_sec: f32,
    /// MIRV child count for Bonus Package grenades (`0` for non-MIRV projectiles; `UNVERIFIED`).
    pub mirv_child_count: u8,
}

/// Melee hit landed by a rushing enemy on the player during a director step (HOST STAND-IN, UNVERIFIED in game).
#[derive(Debug, Clone, PartialEq)]
pub struct EnemyMeleeHit {
    pub attacker_id: u64,
    pub archetype: WorldEnemyKind,
    pub origin: [f32; 3],
    pub damage: f32,
    pub element: Option<ElementalDotKind>,
}

/// Outcome returned by [`WorldEncounterDirector::apply_damage`] (HOST STAND-IN, UNVERIFIED in game).
#[derive(Debug, Clone, PartialEq)]
pub struct WorldEnemyDamageOutcome {
    pub shield_damage: f32,
    pub health_damage: f32,
    pub total_damage: f32,
    pub killed: bool,
    pub loot: Option<EnemyLootExplosion>,
}

/// Combat AI state machine state for one live world enemy (HOST STAND-IN, UNVERIFIED in game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorldEnemyAiState {
    Idle,
    RushMelee,
    StrafeCover,
    LeashReturn,
    Dead,
}

/// Fine-grained combat action sub-state for an enemy managed by [`WorldEncounterDirector`]
/// (Wave 5B lane P5-15; live/cooked timings where cited, host state machine UNVERIFIED).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EnemyCombatAction {
    Idle,
    Approaching,
    /// Telegraphed melee windup before strike connects (Bullymong Adult `0.41 s` live-confirmed).
    MeleeWindup {
        remaining_sec: f32,
        total_sec: f32,
    },
    /// Post-melee or post-leap landing recovery window (`Attack_Leap_End = 1.233 s` cooked).
    MeleeRecovery {
        remaining_sec: f32,
    },
    /// Bullymong / Flynt leap launch windup (`Attack_Leap_Start = 0.833 s` cooked).
    LeapWindup {
        remaining_sec: f32,
        target: [f64; 3],
    },
    /// Active ballistic leap flight using BL2's fixed-speed custom-gravity solver with strict apex (`<= 220 uu`)
    /// and airborne duration (`<= 1.35 s`) physical safety caps.
    Leaping {
        remaining_flight_sec: f32,
        velocity_uu_s: [f64; 3],
        gravity_uu_s2: f64,
        start_z: f64,
        elapsed_flight_sec: f32,
    },
    /// Animation-driven Bullymong / Knuckle Dragger rock throw: plays wind-up (`0..release_sec`), releases
    /// a visible ballistic rock projectile at `release_sec` from the raised hand/forearm world position, and
    /// finishes follow-through (`release_sec..total_sec`) before returning to chase/idle (HOST STAND-IN, UNVERIFIED).
    ThrowRock {
        elapsed_sec: f32,
        release_sec: f32,
        total_sec: f32,
        released: bool,
        target: [f64; 3],
    },
    /// Active Bandit / Loader multi-shot weapon burst (`AIBurstCount = 3..=5`, `FireRate = 0.15 s` cooked).
    RangedBurst {
        shots_remaining: u32,
        shot_timer_sec: f32,
    },
    /// Bandit lateral strafe / cover peek cadence.
    CoverPeek {
        peeking: bool,
        timer_sec: f32,
    },
    /// Ranged enemy ducked into cover to reload an empty magazine before peeking on a new flank (`UNVERIFIED`).
    ReloadingInCover {
        remaining_sec: f32,
        total_sec: f32,
    },
    /// Boom Big Bertha visible artillery telegraph windup before launching an arcing explosive shell (`UNVERIFIED`).
    CannonTelegraph {
        remaining_sec: f32,
        total_sec: f32,
        target: [f64; 3],
        blast_radius_uu: f32,
    },
    /// Bewm visible Bonus Package MIRV grenade throw windup & fuse warning (`UNVERIFIED`).
    GrenadeWindup {
        remaining_sec: f32,
        total_sec: f32,
        target: [f64; 3],
        fuse_time_sec: f32,
        blast_radius_uu: f32,
    },
    /// Captain Flynt blazing Flame Cloak melee charge toward the player (`UNVERIFIED`).
    FlameCloakCharge {
        remaining_sec: f32,
        target: [f64; 3],
    },
    /// Three Horns Divide (`Ice_P`) Bandit Technical rocket volley telegraph windup (`UNVERIFIED`).
    TechnicalVolleyTelegraph {
        remaining_sec: f32,
        total_sec: f32,
        target: [f64; 3],
        blast_radius_uu: f32,
    },
    /// Three Horns Divide (`Ice_P`) Bandit Technical post-volley vulnerable overheat/reload window (`UNVERIFIED`).
    TechnicalVulnerable {
        remaining_sec: f32,
    },
    /// Heavy-hit stagger / flinch interrupt (`StaggeredRestTimeMin = 0.5 s` cooked).
    Staggered {
        remaining_sec: f32,
    },
    /// Suspended & frozen by Siren Phaselock.
    Phaselocked,
    /// Disengaging back to den home location.
    Leashing,
    /// Dead enemy settling vertically onto floor under gravity with zero horizontal slide or attacks.
    CorpseSettling {
        remaining_sec: f32,
    },
    /// Dead enemy locked cleanly on floor (no slide, no yaw turn, no attacks).
    CorpseSettled,
}

/// Live enemy instance managed by [`WorldEncounterDirector`] (HOST STAND-IN, UNVERIFIED in game).
#[derive(Debug, Clone, PartialEq)]
pub struct WorldEnemyInstance {
    pub entity_id: u64,
    pub spawn_id: String,
    pub level_name: String,
    pub archetype: WorldEnemyKind,
    pub is_boss: bool,
    pub enemy_level: u32,
    pub home_location: [f64; 3],
    pub location: [f64; 3],
    pub yaw_deg: f32,
    pub hp: f32,
    pub max_hp: f32,
    pub shield: f32,
    pub max_shield: f32,
    pub shield_recharge_delay_sec: f32,
    pub state: WorldEnemyAiState,
    pub attack_cooldown_sec: f32,
    pub boulder_cooldown_sec: f32,
    pub strafe_dir: f32,
    pub strafe_timer_sec: f32,
    pub active_dots: Vec<ActiveElementalDot>,
    pub loot_emitted: bool,
    /// Remaining Phaselock duration (seconds); `> 0.0` freezes attacks & horizontal locomotion and lifts enemy (UNVERIFIED).
    pub phaselock_remaining_sec: f32,
    /// Elapsed seconds since Phaselock began, driving the smooth vertical lift curve (UNVERIFIED).
    pub phaselock_elapsed_sec: f32,
    /// Target vertical hover lift above [`Self::phaselock_base_z`] while Phaselock is active (uu, UNVERIFIED).
    pub phaselock_hover_lift_uu: f64,
    /// Enemy Z coordinate recorded when Phaselock began, used as lift origin and fallback landing height (UNVERIFIED).
    pub phaselock_base_z: f64,
    /// Active decaying knockback velocity `(vx, vy, vz)` in uu/s (UNVERIFIED).
    pub knockback_velocity_uu_s: [f64; 3],
    /// Active vertical velocity (uu/s) during post-Phaselock fall, knockback lift, or ledge drop (UNVERIFIED).
    pub vertical_velocity_uu_s: f64,
    /// Last known grounded centre Z coordinate (uu), used as fallback landing plane when no floor brush is present.
    pub grounded_z: f64,
    /// True while falling under gravity back to a walkable floor (UNVERIFIED).
    pub airborne: bool,
    /// Last unobstructed player position observed by this enemy, used to advance/flank when LOS is occluded (UNVERIFIED).
    pub last_known_player_pos: Option<[f64; 3]>,
    /// True when the latest step had unobstructed eye-to-eye line of sight to the player (UNVERIFIED).
    pub has_los_to_player: bool,
    /// True once damaged or displaced, allowing idle enemies to engage even if initially occluded (UNVERIFIED).
    pub provoked: bool,
    /// Fine-grained combat action sub-state (telegraphed windup, leap, burst, stagger, corpse settle).
    pub combat_action: EnemyCombatAction,
    /// Remaining cooldown (seconds) before this enemy may initiate another leap (UNVERIFIED).
    pub leap_cooldown_sec: f32,
    /// Remaining stagger / flinch interrupt duration (seconds; anchored to cooked `StaggeredRestTimeMin`).
    pub stagger_remaining_sec: f32,
    /// Remaining post-stagger immunity window preventing stun-lock (seconds; UNVERIFIED).
    pub stagger_immunity_sec: f32,
    /// Remaining cryo / chill movement-slow duration (seconds; UNVERIFIED host stand-in).
    pub cryo_slow_remaining_sec: f32,
    /// Speed-reduction fraction `[0.0, 0.75]` while cryo-slowed (UNVERIFIED host stand-in).
    pub cryo_slow_factor: f32,
    /// Continuous seconds since the enemy last had clear LOS to the player while engaged (drives den forget).
    pub time_since_los_sec: f32,
    /// Remaining shots queued in the current ranged weapon burst.
    pub burst_shots_remaining: u32,
    /// Countdown (seconds) until the next shot in an active ranged burst.
    pub burst_shot_timer_sec: f32,
    /// True during a ranged enemy's peek/fire window; false during a brief cover-reposition dip.
    pub cover_peeking: bool,
    /// Remaining seconds in the current peek or cover-dip window.
    pub cover_peek_timer_sec: f32,
    /// True when a non-boss Bullymong drops to `<= 20%` HP (`InjuredHealthPct = 0.20` cooked), slowing to `0.5x` and blocking leaps.
    pub injured_crawl: bool,
    /// True once Knuckle Dragger drops strictly below `50%` HP and enters enraged mode (speed boost,
    /// faster attack/leap/boulder cadence, and roar SFX; **UNVERIFIED** host boss phase).
    pub enraged: bool,
    /// Monotonic alive animation elapsed timer (seconds) driving `Idle`, `Run`, `HitStagger`, etc.
    /// so skeletal meshes never freeze at `0.0` (Wave G2-1; **UNVERIFIED**).
    pub anim_elapsed_sec: f32,
    /// Monotonic death-collapse elapsed timer (seconds) advancing while `!is_alive()` so dead
    /// enemies play their death collapse clip before settling (Wave G2-1; **UNVERIFIED**).
    pub death_elapsed_sec: f32,
    /// Optional cooked [`EnemyBlueprint`] overriding legacy [`WorldEnemyKind`] stats when decoded from `.upk` data.
    pub blueprint: Option<Arc<EnemyBlueprint>>,
    /// Cooked data-driven behavior triggers (`OnSpawn`, `OnDamaged`, `OnHealthThreshold`, `OnDeath`).
    pub behavior_hooks: EnemyBehaviorHooks,
    /// Ordered history of fired behavior hook keys (`sequence:event`, bounded for diagnostics/tests).
    pub fired_behavior_events: Vec<String>,
    /// Optional story/Kismet encounter tag (e.g. `"knuckle_dragger_wave"`, `"liars_berg_wave"`).
    pub encounter_tag: Option<String>,
    /// Optional canonical story boss identifier (e.g. `"knuckle_dragger"`, `"boom_bewm"`, `"captain_flynt"`).
    pub boss_id: Option<String>,
    /// Optional deterministic scripted actor identifier (e.g. `"knuckle_dragger"`, `"boom"`, `"bewm"`).
    pub scripted_id: Option<String>,
    /// First-hour combat specialization (Psycho, Marauder, Bruiser, Midget, Boom turret/foot, Bewm, Flynt, Bullymong; `UNVERIFIED`).
    pub subtype: FirstHourEnemySubtype,
    /// True while Boom is mounted inside Big Bertha firing explosive shells (`UNVERIFIED`).
    pub boom_turret_mounted: bool,
    /// Cooldown between Boom's Big Bertha cannon volleys, seconds (`UNVERIFIED`).
    pub boom_cannon_cooldown_sec: f32,
    /// Trigger reason recorded once Boom dismounts Big Bertha to fight on foot (`UNVERIFIED`).
    pub boom_dismount_reason: Option<BoomDismountReason>,
    /// Cooldown between Bewm's Bonus Package MIRV grenade throws, seconds (`UNVERIFIED`).
    pub grenade_cooldown_sec: f32,
    /// Multi-phase boss state for Captain Flynt (`Some` only for `BossCaptainFlynt`; `UNVERIFIED`).
    pub flynt_state: Option<FlyntBossState>,
    /// Vehicle-raider combat state for Three Horns Divide (`Ice_P`) Bandit Technical (`UNVERIFIED`).
    pub technical_state: Option<BanditTechnicalState>,
    /// Optional per-enemy aggro leash distance override, uu (`UNVERIFIED`).
    pub leash_range_override_uu: Option<f64>,
    /// Optional idle/return patrol waypoints walked smoothly when in `Idle` state (`UNVERIFIED`).
    pub patrol_waypoints: Vec<[f64; 3]>,
    /// Active patrol waypoint index into [`Self::patrol_waypoints`] (`UNVERIFIED`).
    pub patrol_waypoint_index: usize,
    /// Brief pause timer (seconds) at each patrol waypoint before advancing (`UNVERIFIED`).
    pub patrol_wait_sec: f32,
    /// Post-leash re-aggro grace timer (seconds) preventing immediate thrashing after returning home (`UNVERIFIED`).
    pub leash_reaggro_grace_sec: f32,
    /// Magazine capacity for ranged enemies (`0` for pure melee / turret / vehicle phases; `UNVERIFIED`).
    pub mag_capacity: u32,
    /// Rounds remaining in the current magazine before triggering a cover-reload pause (`UNVERIFIED`).
    pub mag_rounds_remaining: u32,
    /// Remaining cover-reload duration in seconds (`> 0.0` holds fire while reloading; `UNVERIFIED`).
    pub reload_remaining_sec: f32,
    /// Monotonic count of flanking strafe direction switches executed during combat (`UNVERIFIED`).
    pub flank_switch_count: u32,
    /// Ensures a killed enemy emits at most one `DeathCry` vocal bark on the fatal transition (`UNVERIFIED`).
    pub death_bark_emitted: bool,
    /// Remaining frontal shield expose window (seconds) opened by sustained stagger (`UNVERIFIED`).
    pub shield_expose_remaining_sec: f32,
    /// Cumulative damage fraction of `max_hp` absorbed toward opening a Nomad door-shield expose window (`UNVERIFIED`).
    pub shield_stagger_accum_frac: f32,
    /// True once a Psycho / Suicide Psycho drops below [`PSYCHO_FRENZY_HEALTH_FRAC`] (`40%` HP; `UNVERIFIED`).
    pub psycho_frenzy_active: bool,
    /// Proximity fuse state for [`FirstHourEnemySubtype::SuicidePsycho`] (`UNVERIFIED`).
    pub suicide_fuse: Option<SuicidePsychoFuseState>,
    /// Optional Badass tier / elemental aura modifier (`UNVERIFIED`).
    pub badass_modifier: Option<BadassModifier>,
}

/// Specification for spawning a scripted story enemy or boss directly into [`WorldEncounterDirector`]
/// (e.g. from `EarlyCampaignController` or Kismet `WillowSeqAct_Population*`) so ALL combat runs in ONE
/// grounded collision-swept engine with cooked [`EnemyBlueprint`] overrides when available.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptedEnemySpawn {
    pub scripted_id: String,
    pub level_name: String,
    pub location: [f64; 3],
    pub yaw_deg: f32,
    pub archetype: WorldEnemyKind,
    pub level: u32,
    pub max_hp_override: Option<f32>,
    pub max_shield_override: Option<f32>,
    pub display_name_override: Option<String>,
    pub boss_id: Option<String>,
    pub encounter_tag: Option<String>,
    pub blueprint: Option<Arc<EnemyBlueprint>>,
}

impl WorldEnemyInstance {
    pub fn is_alive(&self) -> bool {
        self.state != WorldEnemyAiState::Dead && self.hp > 0.0
    }

    /// True while this enemy is alive and held frozen/lifted by Phaselock (UNVERIFIED in game).
    pub fn is_phaselocked(&self) -> bool {
        self.is_alive() && self.phaselock_remaining_sec > 0.0
    }

    /// True while this enemy is alive and interrupted by stagger / flinch.
    pub fn is_staggered(&self) -> bool {
        self.is_alive() && self.stagger_remaining_sec > 0.0
    }

    /// True while this enemy is alive and winding up or mid-flight in a ballistic leap.
    pub fn is_leaping(&self) -> bool {
        self.is_alive()
            && matches!(
                self.combat_action,
                EnemyCombatAction::LeapWindup { .. } | EnemyCombatAction::Leaping { .. }
            )
    }

    /// True while this enemy is alive and executing a telegraphed melee windup.
    pub fn is_winding_up_melee(&self) -> bool {
        self.is_alive() && matches!(self.combat_action, EnemyCombatAction::MeleeWindup { .. })
    }

    /// True while this enemy is alive and executing an animation-driven rock throw (wind-up or follow-through).
    pub fn is_throwing_rock(&self) -> bool {
        self.is_alive() && matches!(self.combat_action, EnemyCombatAction::ThrowRock { .. })
    }

    /// True while a ranged bandit (e.g. Marauder) is actively crouched / taking cover or reloading in cover
    /// between peek bursts (`UNVERIFIED`).
    pub fn is_crouched_in_cover(&self) -> bool {
        self.is_alive()
            && self.state == WorldEnemyAiState::StrafeCover
            && (!self.cover_peeking || self.is_reloading())
            && matches!(
                self.subtype,
                FirstHourEnemySubtype::BanditMarauder
                    | FirstHourEnemySubtype::BanditBruiser
                    | FirstHourEnemySubtype::BadMaw
                    | FirstHourEnemySubtype::NomadShieldBearer
                    | FirstHourEnemySubtype::Standard
            )
    }

    /// True if this enemy carries a frontal physical door/riot shield (`BadMaw` or `NomadShieldBearer`; `UNVERIFIED`).
    pub const fn has_frontal_shield(&self) -> bool {
        matches!(
            self.subtype,
            FirstHourEnemySubtype::BadMaw | FirstHourEnemySubtype::NomadShieldBearer
        )
    }

    /// True while a frontal physical shield is currently exposed by stagger, Phaselock, or a sustained-stagger
    /// expose window (`UNVERIFIED` host stand-in).
    pub fn is_shield_exposed(&self) -> bool {
        self.shield_expose_remaining_sec > 0.0 || self.is_staggered() || self.is_phaselocked()
    }

    /// True while a Psycho or Suicide Psycho is enraged in low-HP frenzy (`< 40%` HP; `UNVERIFIED`).
    pub fn is_psycho_frenzy_active(&self) -> bool {
        self.is_alive() && self.psycho_frenzy_active
    }

    /// True while a Suicide Psycho has armed its live proximity grenade fuse (`UNVERIFIED`).
    pub fn is_suicide_fuse_armed(&self) -> bool {
        self.is_alive() && self.suicide_fuse.is_some_and(|f| f.armed && !f.dropped_on_kill)
    }

    /// Visual/physical scale factor from an attached [`BadassModifier`] (`1.25..=1.40`), else `1.0` (`UNVERIFIED`).
    pub fn effective_scale_factor(&self) -> f32 {
        self.badass_modifier
            .map(|m| m.sanitized().scale_factor)
            .unwrap_or(1.0)
    }

    /// Effective elemental affinity carried by this enemy's attacks (`BadassModifier.elemental_aura` overrides base; `UNVERIFIED`).
    pub fn effective_attack_element(&self) -> Option<ElementalDotKind> {
        self.badass_modifier
            .and_then(|m| m.elemental_aura)
            .or_else(|| self.archetype.attack_element())
    }

    /// Effective loot drop count including any Badass bonus drops (`UNVERIFIED`).
    pub fn effective_loot_drop_count(&self) -> usize {
        self.archetype.loot_drop_count().saturating_add(
            self.badass_modifier
                .map(|m| m.sanitized().loot_bonus_drops)
                .unwrap_or(0),
        )
    }

    /// True while this ranged enemy is actively pausing in cover to reload its magazine (`UNVERIFIED`).
    pub fn is_reloading(&self) -> bool {
        self.is_alive()
            && (self.reload_remaining_sec > 0.0
                || matches!(self.combat_action, EnemyCombatAction::ReloadingInCover { .. }))
    }

    /// True while this enemy is currently immune to stagger/flinch (either on post-stagger cooldown immunity
    /// or while Captain Flynt's Flame Cloak is active; `UNVERIFIED`).
    pub fn is_stagger_immune(&self) -> bool {
        self.stagger_immunity_sec > 0.0 || self.is_flynt_flame_cloak_active()
    }

    /// True while this enemy is executing an interruptible telegraphed attack windup (`MeleeWindup`,
    /// `LeapWindup`, unreleased `ThrowRock`, `CannonTelegraph`, `GrenadeWindup`, `TechnicalVolleyTelegraph`).
    pub fn is_winding_up_attack(&self) -> bool {
        self.is_alive()
            && matches!(
                self.combat_action,
                EnemyCombatAction::MeleeWindup { .. }
                    | EnemyCombatAction::LeapWindup { .. }
                    | EnemyCombatAction::ThrowRock { released: false, .. }
                    | EnemyCombatAction::CannonTelegraph { .. }
                    | EnemyCombatAction::GrenadeWindup { .. }
                    | EnemyCombatAction::TechnicalVolleyTelegraph { .. }
            )
    }

    /// Differentiated archetype stagger/crit-flinch profile (`UNVERIFIED` host stand-in).
    pub fn stagger_profile(&self) -> ArchetypeStaggerProfile {
        archetype_stagger_profile(self.archetype, self.subtype, self.is_boss)
    }

    /// Per-archetype clean-room vocal bark voice profile (`UNVERIFIED`).
    pub fn voice_profile(&self) -> EnemyBarkVoiceProfile {
        EnemyBarkVoiceProfile::for_enemy(self)
    }

    /// True while Captain Flynt's Incendiary Flame Cloak is active (temporary 100% fire damage immunity; `UNVERIFIED`).
    pub fn is_flynt_flame_cloak_active(&self) -> bool {
        self.is_alive()
            && self
                .flynt_state
                .is_some_and(|fs| fs.phase == FlyntPhase::FlameCloakActive && fs.cloak_remaining_sec > 0.0)
    }

    /// True while Captain Flynt is in his clear post-cloak cooldown vulnerability window (`UNVERIFIED`).
    pub fn is_flynt_vulnerable_window(&self) -> bool {
        self.is_alive()
            && self
                .flynt_state
                .is_some_and(|fs| fs.phase == FlyntPhase::FlameCloakCooldownVulnerable && fs.cloak_cooldown_sec > 0.0)
    }

    /// True while Boom is mounted inside Big Bertha (`UNVERIFIED`).
    pub fn is_boom_mounted(&self) -> bool {
        self.is_alive() && self.boom_turret_mounted && self.subtype == FirstHourEnemySubtype::BoomTurret
    }

    /// True if this enemy is a Three Horns Divide (`Ice_P`) Bandit Technical vehicle-raider (`UNVERIFIED`).
    pub fn is_bandit_technical(&self) -> bool {
        self.subtype == FirstHourEnemySubtype::BanditTechnical
    }

    /// True while a Bandit Technical is in its post-volley vulnerable overheat/reload window (`UNVERIFIED`).
    pub fn is_technical_vulnerable_window(&self) -> bool {
        self.is_alive()
            && self.is_bandit_technical()
            && self
                .technical_state
                .is_some_and(|ts| ts.phase == TechnicalRaiderPhase::VulnerableCooldown)
    }

    /// Subtype-aware `(stagger_damage_threshold_frac, stagger_duration_sec, stagger_immunity_sec)` (`UNVERIFIED`).
    pub fn effective_stagger_params(&self) -> (f32, f32, f32) {
        let p = self.stagger_profile();
        (p.body_threshold_frac, p.body_stagger_sec, p.immunity_cooldown_sec)
    }

    /// True for non-flying ground enemy classes that must remain collision-swept onto walkable floors every tick.
    pub const fn is_ground_enemy(&self) -> bool {
        true
    }

    /// Effective collision cylinder `(radius_uu, half_height_uu)`, preferring cooked [`EnemyBlueprint`]
    /// `CylinderComponent` dimensions when decoded from `.upk` data, or subtype overrides for Midget/Bruiser/Technical (`UNVERIFIED`).
    pub fn collision_cylinder_uu(&self) -> (f64, f64) {
        if let Some(cyl) = self.blueprint.as_ref().and_then(|bp| bp.collision_cylinder_uu) {
            return cyl;
        }
        match self.subtype {
            FirstHourEnemySubtype::BanditMidget => (22.0, 44.0),
            FirstHourEnemySubtype::BanditBruiser => (44.0, 92.0),
            FirstHourEnemySubtype::NomadShieldBearer => (42.0, 90.0),
            FirstHourEnemySubtype::BadMaw => (46.0, 94.0),
            FirstHourEnemySubtype::BanditTechnical => (110.0, 72.0),
            _ => self.archetype.collision_cylinder_uu(),
        }
    }

    /// Collision cylinder [`Shape`] used when sweeping this instance against [`CollisionWorld`].
    pub fn collision_shape(&self) -> Shape {
        let (radius, half_height) = self.collision_cylinder_uu();
        Shape::Cylinder { radius, half_height }
    }

    /// Effective aggro radius (uu), preferring cooked `AIDefinition.TargetSearchRadius` when present,
    /// clamped to `64.0..=MAX_BLUEPRINT_AGGRO_RADIUS_UU`.
    pub fn aggro_radius_uu(&self, director_default: f64) -> f64 {
        self.blueprint
            .as_ref()
            .and_then(|bp| bp.aggro_radius_uu)
            .filter(|r| r.is_finite() && *r > 0.0)
            .map(|r| r.clamp(64.0, MAX_BLUEPRINT_AGGRO_RADIUS_UU))
            .unwrap_or(director_default)
    }

    /// Infers the individual dual-boss member key (`"boom"` vs `"bewm"`) when this enemy belongs to
    /// a multi-actor boss encounter such as Boom & Bewm (checking `scripted_id`, `spawn_id`, and
    /// `display_name()` so cooked dens with `scripted_id: None` never duplicate or double-kill members).
    pub fn inferred_boss_member_id(&self) -> Option<&'static str> {
        let boss_key = self
            .boss_id
            .as_deref()
            .or_else(|| canonical_boss_id_for_archetype(self.archetype))?;
        infer_dual_boss_member_id(
            boss_key,
            self.scripted_id.as_deref(),
            &self.spawn_id,
            self.display_name(),
        )
    }

    /// Effective base XP reward, preferring cooked `EnemyBlueprint::xp_reward` when present, scaled by
    /// any attached [`BadassModifier`] (`UNVERIFIED`).
    pub fn xp_reward(&self) -> u32 {
        let base = self
            .blueprint
            .as_ref()
            .and_then(|bp| bp.xp_reward)
            .unwrap_or_else(|| self.archetype.xp_reward());
        match self.badass_modifier {
            Some(m) => ((base as f32) * m.sanitized().xp_mult).round().max(1.0) as u32,
            None => base,
        }
    }

    /// Effective per-attack damage, preferring cooked `Attribute_EnemyNonWeaponDamageMultiplier` when present,
    /// scaled by Psycho frenzy and any attached [`BadassModifier`] (`UNVERIFIED`).
    pub fn attack_damage(&self) -> f32 {
        let mut dmg = self
            .blueprint
            .as_ref()
            .and_then(|bp| bp.compute_applied_melee_damage(self.enemy_level))
            .unwrap_or_else(|| self.archetype.damage());
        if self.psycho_frenzy_active {
            dmg *= PSYCHO_FRENZY_MELEE_DAMAGE_MULT;
        }
        if let Some(m) = self.badass_modifier {
            dmg *= m.sanitized().damage_mult;
        }
        if dmg.is_finite() && dmg >= 0.0 { dmg } else { 0.0 }
    }

    /// Effective `(engagement_forget_sec, provoked_forget_sec)`, preferring cooked den definition timers.
    pub fn den_forget_times_sec(&self) -> (f32, f32) {
        let profile = self.archetype.combat_profile();
        let eng = self
            .blueprint
            .as_ref()
            .and_then(|bp| bp.min_engagement_time_sec)
            .unwrap_or(profile.den_engagement_forget_sec);
        let prov = self
            .blueprint
            .as_ref()
            .and_then(|bp| bp.min_provoked_time_sec)
            .unwrap_or(profile.den_provoked_forget_sec);
        (eng, prov)
    }

    /// World-space raised hand/forearm rock release origin computed from `location`, `yaw_deg`, and the
    /// instance's collision cylinder (raised above shoulder height, never out of the feet; HOST STAND-IN, UNVERIFIED).
    pub fn hand_throw_origin(&self) -> [f64; 3] {
        let (radius, half_h) = self.collision_cylinder_uu();
        let safe_yaw = if self.yaw_deg.is_finite() { self.yaw_deg } else { 0.0 };
        let yaw_rad = f64::from(safe_yaw) * (std::f64::consts::PI / 180.0);
        let fwd_x = cos_f64(yaw_rad);
        let fwd_y = sin_f64(yaw_rad);
        // Right-hand lateral offset perpendicular to forward yaw direction.
        let right_x = -fwd_y;
        let right_y = fwd_x;
        let fwd_off = radius * 0.65;
        let side_off = radius * 0.55;
        let up_off = (half_h * 0.90).max(40.0);
        [
            self.location[0] + fwd_x * fwd_off + right_x * side_off,
            self.location[1] + fwd_y * fwd_off + right_y * side_off,
            self.location[2] + up_off,
        ]
    }

    /// Maps this enemy's live AI & combat action state onto the canonical cooked [`crate::anim::pawns::EnemyAnimClipKind`]
    /// and playback time in seconds so skeletal pawns never freeze in Idle during attacks, leaps, or throws
    /// (HOST STAND-IN, UNVERIFIED in game).
    pub fn recommended_anim_clip(&self) -> (crate::anim::pawns::EnemyAnimClipKind, f32) {
        use crate::anim::pawns::EnemyAnimClipKind;
        if !self.is_alive() {
            return (EnemyAnimClipKind::Death, self.death_elapsed_sec.max(0.0));
        }
        let alive_t = self.anim_elapsed_sec.max(0.0);
        match self.combat_action {
            EnemyCombatAction::Idle => (EnemyAnimClipKind::Idle, alive_t),
            EnemyCombatAction::Approaching | EnemyCombatAction::Leashing => (EnemyAnimClipKind::Run, alive_t),
            EnemyCombatAction::MeleeWindup { remaining_sec, total_sec } => {
                (EnemyAnimClipKind::MeleeWindup, (total_sec - remaining_sec).max(0.0))
            }
            EnemyCombatAction::MeleeRecovery { remaining_sec } => {
                let profile = self.archetype.combat_profile();
                let elapsed = (profile.melee_recovery_sec - remaining_sec).max(0.0);
                (EnemyAnimClipKind::MeleeStrike, elapsed)
            }
            EnemyCombatAction::LeapWindup { remaining_sec, .. } => {
                let profile = self.archetype.combat_profile();
                let elapsed = (profile.leap_launch_windup_sec - remaining_sec).max(0.0);
                (EnemyAnimClipKind::Leap, elapsed)
            }
            EnemyCombatAction::Leaping { elapsed_flight_sec, .. } => {
                (EnemyAnimClipKind::Leap, elapsed_flight_sec.max(0.0))
            }
            EnemyCombatAction::ThrowRock { elapsed_sec, .. } => {
                (EnemyAnimClipKind::ThrowRock, elapsed_sec.max(0.0))
            }
            EnemyCombatAction::RangedBurst { .. } => (EnemyAnimClipKind::MeleeStrike, alive_t),
            EnemyCombatAction::CoverPeek { peeking, .. } => {
                if peeking {
                    (EnemyAnimClipKind::Run, alive_t)
                } else {
                    (EnemyAnimClipKind::Idle, alive_t)
                }
            }
            EnemyCombatAction::ReloadingInCover { .. } => (EnemyAnimClipKind::Idle, alive_t),
            EnemyCombatAction::CannonTelegraph { remaining_sec, total_sec, .. } => {
                (EnemyAnimClipKind::MeleeWindup, (total_sec - remaining_sec).max(0.0))
            }
            EnemyCombatAction::GrenadeWindup { remaining_sec, total_sec, .. } => {
                (EnemyAnimClipKind::ThrowRock, (total_sec - remaining_sec).max(0.0))
            }
            EnemyCombatAction::FlameCloakCharge { .. } => (EnemyAnimClipKind::Run, alive_t),
            EnemyCombatAction::TechnicalVolleyTelegraph { remaining_sec, total_sec, .. } => {
                (EnemyAnimClipKind::MeleeWindup, (total_sec - remaining_sec).max(0.0))
            }
            EnemyCombatAction::TechnicalVulnerable { .. } => (EnemyAnimClipKind::Idle, alive_t),
            EnemyCombatAction::Staggered { .. } => (EnemyAnimClipKind::HitStagger, alive_t),
            EnemyCombatAction::Phaselocked => (EnemyAnimClipKind::PhaselockLifted, self.phaselock_elapsed_sec.max(0.0)),
            EnemyCombatAction::CorpseSettling { .. } | EnemyCombatAction::CorpseSettled => {
                (EnemyAnimClipKind::Death, self.death_elapsed_sec.max(0.0))
            }
        }
    }

    /// Maps this world enemy instance onto the corresponding cooked 3D [`ow_assets::story_cast::StoryActorArchetype`]
    /// for unified `StoryActorLayer` rendering (Wave G2-1; **UNVERIFIED**).
    pub fn story_actor_archetype(&self) -> ow_assets::story_cast::StoryActorArchetype {
        use ow_assets::story_cast::StoryActorArchetype;
        match self.archetype {
            WorldEnemyKind::BullymongMonglet => StoryActorArchetype::BullymongMonglet,
            WorldEnemyKind::BullymongAdult => StoryActorArchetype::BullymongAdult,
            WorldEnemyKind::BossKnuckleDragger => StoryActorArchetype::BossKnuckleDragger,
            WorldEnemyKind::PsychoMelee => StoryActorArchetype::BanditPsycho,
            WorldEnemyKind::MarauderRanged | WorldEnemyKind::LoaderBot => {
                StoryActorArchetype::BanditMarauder
            }
            WorldEnemyKind::BossBoomBewm => {
                if self.inferred_boss_member_id() == Some("bewm") {
                    StoryActorArchetype::BossBewm
                } else {
                    StoryActorArchetype::BossBoom
                }
            }
            WorldEnemyKind::BossCaptainFlynt => StoryActorArchetype::BossCaptainFlynt,
            WorldEnemyKind::SkagPup => StoryActorArchetype::SkagPup,
        }
    }

    /// Computes world-space anatomical critical-hit weakpoint spheres `(center_uu, radius_uu)` from
    /// this enemy's archetype proportions, live center location, collision cylinder, and facing yaw
    /// (Bullymong / Knuckle Dragger forward face/head, Skag snout, Bandit head; Wave G2-1; **UNVERIFIED**).
    pub fn anatomical_crit_spheres(&self) -> Vec<([f32; 3], f32)> {
        if !self.location.iter().all(|c| c.is_finite()) {
            return Vec::new();
        }
        let (radius, half_h) = self.collision_cylinder_uu();
        let height = (half_h * 2.0).max(40.0);
        let feet_z = self.location[2] - half_h;
        let yaw_rad = f64::from(if self.yaw_deg.is_finite() { self.yaw_deg } else { 0.0 })
            * (std::f64::consts::PI / 180.0);
        let fwd_x = cos_f64(yaw_rad);
        let fwd_y = sin_f64(yaw_rad);

        if self.archetype == WorldEnemyKind::LoaderBot {
            // LoaderBot anatomical crit spots: central red eye + left/right shoulder joints.
            let right_x = -fwd_y;
            let right_y = fwd_x;
            let eye_r = (radius * 0.34).clamp(12.0, 22.0) as f32;
            let sh_r = (radius * 0.30).clamp(11.0, 20.0) as f32;
            let eye_z = (feet_z + height * 0.72) as f32;
            let sh_z = (feet_z + height * 0.78) as f32;
            let sh_off = radius * 0.65;
            return vec![
                (
                    [
                        (self.location[0] + fwd_x * (radius * 0.45)) as f32,
                        (self.location[1] + fwd_y * (radius * 0.45)) as f32,
                        eye_z,
                    ],
                    eye_r,
                ),
                (
                    [
                        (self.location[0] + right_x * sh_off) as f32,
                        (self.location[1] + right_y * sh_off) as f32,
                        sh_z,
                    ],
                    sh_r,
                ),
                (
                    [
                        (self.location[0] - right_x * sh_off) as f32,
                        (self.location[1] - right_y * sh_off) as f32,
                        sh_z,
                    ],
                    sh_r,
                ),
            ];
        }

        let (z_frac, fwd_mul, sphere_r) = match self.archetype {
            WorldEnemyKind::BossKnuckleDragger => (0.76, 0.48, (radius * 0.44).clamp(18.0, 32.0)),
            WorldEnemyKind::BullymongAdult => (0.74, 0.46, (radius * 0.42).clamp(15.0, 26.0)),
            WorldEnemyKind::BullymongMonglet => (0.70, 0.44, (radius * 0.42).clamp(12.0, 22.0)),
            WorldEnemyKind::SkagPup => (0.60, 0.52, (radius * 0.38).clamp(11.0, 18.0)),
            WorldEnemyKind::PsychoMelee
            | WorldEnemyKind::MarauderRanged
            | WorldEnemyKind::BossBoomBewm
            | WorldEnemyKind::BossCaptainFlynt
            | WorldEnemyKind::LoaderBot => (0.88, 0.14, (radius * 0.36).clamp(13.0, 22.0)),
        };
        let cx = self.location[0] + fwd_x * (radius * fwd_mul);
        let cy = self.location[1] + fwd_y * (radius * fwd_mul);
        let cz = feet_z + height * z_frac;
        if !(cx.is_finite() && cy.is_finite() && cz.is_finite() && sphere_r.is_finite() && sphere_r > 0.0) {
            return Vec::new();
        }
        vec![([cx as f32, cy as f32, cz as f32], sphere_r as f32)]
    }

    /// True if this enemy is a Bullymong-family creature (Monglet, Adult, or Knuckle Dragger).
    pub const fn is_bullymong_family(&self) -> bool {
        matches!(
            self.archetype,
            WorldEnemyKind::BullymongMonglet
                | WorldEnemyKind::BullymongAdult
                | WorldEnemyKind::BossKnuckleDragger
        )
    }

    /// True once a dead enemy has finished settling onto the floor and is permanently locked.
    pub fn is_corpse_settled(&self) -> bool {
        !self.is_alive() && matches!(self.combat_action, EnemyCombatAction::CorpseSettled)
    }

    /// True while a cryo / chill movement-slow debuff is active on this alive enemy (UNVERIFIED).
    pub fn is_cryo_slowed(&self) -> bool {
        self.is_alive() && self.cryo_slow_remaining_sec > 0.0 && self.cryo_slow_factor > 0.0
    }

    /// Effective locomotion speed (uu/s) after cooked `GroundSpeed`, first-hour subtype tuning,
    /// Bullymong injured-crawl (`0.5x` cooked), Captain Flynt Flame Cloak surge, and cryo slow (`UNVERIFIED`).
    pub fn effective_move_speed_uu(&self) -> f64 {
        let profile = self.archetype.combat_profile();
        let base_speed = self
            .blueprint
            .as_ref()
            .and_then(|bp| bp.move_speed_uu)
            .filter(|s| s.is_finite() && *s > 0.0)
            .map(|s| s.clamp(10.0, MAX_BLUEPRINT_MOVE_SPEED_UU))
            .unwrap_or_else(|| match self.subtype {
                FirstHourEnemySubtype::BanditBruiser => 260.0,
                FirstHourEnemySubtype::NomadShieldBearer => 255.0,
                FirstHourEnemySubtype::BadMaw => 270.0,
                FirstHourEnemySubtype::BanditMidget => 540.0,
                FirstHourEnemySubtype::SuicidePsycho => 580.0,
                FirstHourEnemySubtype::BewmGrenadier => 420.0,
                FirstHourEnemySubtype::BoomOnFoot => 360.0,
                FirstHourEnemySubtype::BanditTechnical => 620.0,
                _ => self.archetype.move_speed_uu(),
            });
        let mut speed = f64::from(base_speed);
        if self.enraged {
            speed *= 1.30;
        }
        if self.psycho_frenzy_active {
            speed *= f64::from(PSYCHO_FRENZY_SPEED_MULT);
        }
        if self.is_flynt_flame_cloak_active() {
            speed *= 1.45;
        }
        if self.is_technical_vulnerable_window() {
            // Post-volley overheat / reload slowdown for Bandit Technical (`UNVERIFIED`).
            speed *= 0.45;
        }
        if !self.is_boss && self.injured_crawl && profile.injured_speed_scale.is_finite() && profile.injured_speed_scale > 0.0 {
            speed *= f64::from(profile.injured_speed_scale);
        }
        if self.is_cryo_slowed() {
            let slow = if self.cryo_slow_factor.is_finite() {
                f64::from(self.cryo_slow_factor).clamp(0.0, 0.75)
            } else {
                0.0
            };
            speed *= 1.0 - slow;
        }
        if speed.is_finite() { speed.max(1.0) } else { 1.0 }
    }

    /// World-space eye position used for LOS traces and projectile launch origins (HOST STAND-IN, UNVERIFIED).
    pub fn eye_location(&self) -> [f64; 3] {
        let (_, half_h) = self.collision_cylinder_uu();
        [
            self.location[0],
            self.location[1],
            self.location[2] + (half_h * 0.80).max(32.0),
        ]
    }

    pub fn is_slagged(&self) -> bool {
        self.active_dots
            .iter()
            .any(|d| d.kind == ElementalDotKind::Slag && d.remaining_sec > 0.0)
    }

    pub fn health_fraction(&self) -> f32 {
        if self.max_hp <= 0.0 || !self.hp.is_finite() || !self.max_hp.is_finite() {
            0.0
        } else {
            (self.hp / self.max_hp).clamp(0.0, 1.0)
        }
    }

    pub fn shield_fraction(&self) -> f32 {
        if self.max_shield <= 0.0 || !self.shield.is_finite() || !self.max_shield.is_finite() {
            0.0
        } else {
            (self.shield / self.max_shield).clamp(0.0, 1.0)
        }
    }

    pub fn display_name(&self) -> &str {
        self.blueprint
            .as_ref()
            .and_then(|bp| bp.display_name.as_deref())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| self.archetype.display_name())
    }
}

/// Aggregated combat outputs produced by one [`WorldEncounterDirector::step`] tick (HOST STAND-IN, UNVERIFIED).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorldEncounterStepReport {
    pub spawned_ids: Vec<u64>,
    pub projectiles: Vec<EnemyProjectileShot>,
    pub melee_hits: Vec<EnemyMeleeHit>,
    pub player_melee_damage: f32,
    pub dot_damage_dealt: f32,
    pub loot_explosions: Vec<EnemyLootExplosion>,
    /// Enemies killed by elemental DoTs during this step: `(entity_id, archetype, location, loot)`.
    pub dot_killed: Vec<(u64, WorldEnemyKind, [f64; 3], Option<EnemyLootExplosion>)>,
    /// Per-enemy elemental DoT tick events emitted during this step: `(entity_id, world_pos_uu, kind, applied_damage)`.
    pub dot_ticks: Vec<(u64, [f32; 3], ElementalDotKind, f32)>,
    /// 3D-spatialized combat SFX events emitted on live AI transitions (roar, pound, rock grab, death).
    pub world_sfx_events: Vec<crate::early_campaign::StoryWorldSfxEvent>,
    /// Boss & elite windup telegraphs (Big Bertha cannon, Bewm MIRV grenade, Flynt flame cloak, Bullymong leap/rock, Technical rocket volley; `UNVERIFIED`).
    pub boss_telegraphs: Vec<BossTelegraphEvent>,
    /// Multi-wave reinforcement events triggered during this step (Liar's Berg, Flynt's Ship, etc.; `UNVERIFIED`).
    pub wave_pacing_events: Vec<WavePacingEvent>,
    /// Throttled, cooldown-gated, per-archetype combat vocal bark intents emitted during this step
    /// (strictly bounded to [`MAX_PENDING_BARKS`]; `UNVERIFIED` host stand-in).
    pub combat_barks: Vec<EnemyCombatBarkEvent>,
    /// Detonation events emitted by Suicide Psychos or their dropped live grenades during this step (`UNVERIFIED`).
    pub suicide_detonations: Vec<SuicideDetonationEvent>,
    pub xp_awarded: u32,
}

#[derive(Debug, Clone)]
pub(super) struct DenRuntimeState {
    pub(super) active_entity_ids: Vec<u64>,
    pub(super) respawn_timer_sec: f32,
    pub(super) activated_once: bool,
    pub(super) enabled: bool,
    pub(super) encounter_tag: Option<String>,
    pub(super) boss_id: Option<String>,
}

impl Default for DenRuntimeState {
    fn default() -> Self {
        Self {
            active_entity_ids: Vec::new(),
            respawn_timer_sec: 0.0,
            activated_once: false,
            enabled: true,
            encounter_tag: None,
            boss_id: None,
        }
    }
}

pub(super) fn canonical_boss_id_for_archetype(archetype: WorldEnemyKind) -> Option<&'static str> {
    match archetype {
        WorldEnemyKind::BossKnuckleDragger => Some("knuckle_dragger"),
        WorldEnemyKind::BossBoomBewm => Some("boom_bewm"),
        WorldEnemyKind::BossCaptainFlynt => Some("captain_flynt"),
        _ => None,
    }
}

/// Infers the individual dual-boss member key (`"boom"` vs `"bewm"`) from `scripted_id`,
/// `spawn_id`, or `display_name` when `boss_id == "boom_bewm"` so cooked single-member dens
/// (`PopDef_Boom`, `PopDef_Bewm`) match their own member cleanly instead of duplicating or
/// simultaneously defeating both brothers.
pub fn infer_dual_boss_member_id(
    boss_id: &str,
    scripted_id: Option<&str>,
    spawn_id: &str,
    display_name: &str,
) -> Option<&'static str> {
    if !boss_id.eq_ignore_ascii_case("boom_bewm") {
        return None;
    }
    if let Some(sid) = scripted_id {
        if sid.eq_ignore_ascii_case("boom") {
            return Some("boom");
        }
        if sid.eq_ignore_ascii_case("bewm") {
            return Some("bewm");
        }
    }
    for candidate in [display_name, spawn_id] {
        let lower = candidate.to_ascii_lowercase();
        let has_boom = lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|tok| tok == "boom");
        let has_bewm = lower
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|tok| tok == "bewm");
        match (has_boom, has_bewm) {
            (true, false) => return Some("boom"),
            (false, true) => return Some("bewm"),
            _ => {}
        }
    }
    None
}

fn spawn_id_matches_token_boundary(spawn_id: &str, needle: &str) -> bool {
    if spawn_id.eq_ignore_ascii_case(needle) {
        return true;
    }
    let lower_spawn = spawn_id.to_ascii_lowercase();
    if lower_spawn
        .split(['.', '_', '-', '/'])
        .any(|tok| !tok.is_empty() && tok == needle)
    {
        return true;
    }
    // Also allow exact dot-segment match (e.g. `PopDef_KnuckleDragger` or `knuckle_dragger` in
    // `Glacial_Dynamic.PopDef_KnuckleDragger`), but never arbitrary short substrings.
    if needle.len() >= 6
        && lower_spawn
            .split(['.', '/'])
            .any(|seg| seg == needle || seg.ends_with(&format!("_{needle}")))
    {
        return true;
    }
    false
}

pub(super) fn encounter_matches_tag_or_id(
    tag_or_id: &str,
    spawn_id: &str,
    archetype: WorldEnemyKind,
    encounter_tag: Option<&str>,
    boss_id: Option<&str>,
    scripted_id: Option<&str>,
) -> bool {
    let needle = tag_or_id.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return false;
    }
    if spawn_id_matches_token_boundary(spawn_id, &needle) {
        return true;
    }
    if encounter_tag.is_some_and(|t| t.eq_ignore_ascii_case(&needle)) {
        return true;
    }
    if boss_id.is_some_and(|b| b.eq_ignore_ascii_case(&needle)) {
        return true;
    }
    if scripted_id.is_some_and(|s| s.eq_ignore_ascii_case(&needle)) {
        return true;
    }
    if let Some(canon_boss) = canonical_boss_id_for_archetype(archetype)
        && (needle == canon_boss
            || needle == format!("{canon_boss}_wave")
            || (canon_boss == "knuckle_dragger" && needle == "knuckledragger")
            || (canon_boss == "boom_bewm"
                && matches!(needle.as_str(), "boom" | "bewm" | "boombewm" | "boom_and_bewm"))
            || (canon_boss == "captain_flynt"
                && matches!(needle.as_str(), "flynt" | "captainflynt")))
    {
        return true;
    }
    false
}
