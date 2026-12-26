use super::*;


/// Cooked & host-calibrated combat archetype profile for [`WorldEnemyKind`] (Wave 5B lane P5-15).
/// Speeds, leap bands, burst counts, injured thresholds, fire resistance, and forget timers come from
/// installed `.upk` data / live observations where cited; per-host windup/lunge/stagger thresholds remain
/// `UNVERIFIED` host tuning unless explicitly noted.
#[derive(Debug, Clone, Copy, PartialEq)]

pub struct EnemyCombatArchetypeProfile {
    /// Telegraphed melee windup duration before strike connects (seconds; Bullymong Adult `0.41 s` live-confirmed,
    /// others UNVERIFIED host tuning).
    pub melee_windup_sec: f32,
    /// Forward lunge speed multiplier during melee windup (UNVERIFIED host tuning; Flynt sprint `2.5x` cooked).
    pub melee_lunge_speed_mult: f32,
    /// Post-swing recovery cooldown (seconds; Bullymong Adult interval `1.25 s` live-confirmed).
    pub melee_recovery_sec: f32,
    /// True if this archetype performs ballistic gap-closing leaps (cooked `Action_LeapAtTarget`).
    pub can_leap: bool,
    /// Minimum horizontal distance (uu) to initiate a leap (cooked `Action_LeapAtTarget` range).
    pub leap_min_range_uu: f64,
    /// Maximum horizontal distance (uu) to initiate a leap (cooked `Action_LeapAtTarget` range).
    pub leap_max_range_uu: f64,
    /// Launch windup duration before leaving ground (seconds; cooked `Attack_Leap_Start = 0.833 s`).
    pub leap_launch_windup_sec: f32,
    /// Leap launch speed (uu/s; cooked `2500` adult/baby, `2000` regular/default).
    pub leap_speed_uu_s: f64,
    /// Leap launch angle fraction (`0.4` adult/Flynt, `0.45` baby; cooked `Action_LeapAtTarget`).
    pub leap_angle_pct: f64,
    /// Cooldown between leaps (seconds; UNVERIFIED host stand-in spacing for `AIResource_Leap`).
    pub leap_cooldown_sec: f32,
    /// Shots per ranged weapon burst (cooked `AIBurstCount = 3..5`, `Action_AttackLoop` on Boom/Flynt).
    pub ranged_burst_shots: u32,
    /// Time between shots inside a single burst (seconds; cooked `WT_Bandit_AssaultRifle.FireRate = 0.15`).
    pub ranged_burst_shot_interval_sec: f32,
    /// Recovery pause between consecutive bursts (seconds; within cooked `AIBurstDelay = 0.1..1.0`).
    pub ranged_burst_pause_sec: f32,
    /// Preferred minimum standoff fraction of `attack_range_uu` for ranged archetypes (UNVERIFIED).
    pub preferred_range_min_frac: f64,
    /// Preferred maximum standoff fraction of `attack_range_uu` for ranged archetypes (UNVERIFIED).
    pub preferred_range_max_frac: f64,
    /// Single-hit damage fraction of `max_hp` triggering stagger/flinch (UNVERIFIED host tuning).
    pub stagger_damage_threshold_frac: f32,
    /// Stagger interrupt duration (seconds; anchored to cooked `StaggeredRestTimeMin = 0.5 s`, UNVERIFIED split).
    pub stagger_duration_sec: f32,
    /// Post-stagger immunity window preventing infinite stun-lock (seconds; UNVERIFIED host tuning).
    pub stagger_immunity_sec: f32,
    /// Health fraction below which Bullymongs enter injured crawl (`0.20` cooked; `0.0` on Psycho/Flynt).
    pub injured_health_pct: f32,
    /// Movement speed scale while in injured crawl (`0.50` cooked on Bullymongs).
    pub injured_speed_scale: f32,
    /// Incoming Fire elemental multiplier (`0.05` cooked on `CharClass_Flynt`, `1.0` otherwise).
    pub fire_damage_resistance_mult: f32,
    /// Seconds without LOS before unprovoked combat breaks off to leash (live-confirmed `10 s` Bullymong, cooked `5 s` Bandit).
    pub den_engagement_forget_sec: f32,
    /// Seconds without LOS before provoked combat breaks off to leash (live-confirmed `25 s` Bullymong, cooked `15 s` Bandit).
    pub den_provoked_forget_sec: f32,
}

/// Elemental damage-over-time category for world combat encounters (HOST STAND-IN, UNVERIFIED in game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ElementalDotKind {
    Fire,
    Shock,
    Corrosive,
    Slag,
}

impl ElementalDotKind {
    /// Incoming damage multiplier vs flesh targets (HOST STAND-IN, UNVERIFIED in game).
    pub fn vs_flesh_multiplier(self) -> f32 {
        match self {
            ElementalDotKind::Fire => 1.5,
            ElementalDotKind::Shock => 1.0,
            ElementalDotKind::Corrosive => 0.8,
            ElementalDotKind::Slag => 1.0,
        }
    }

    /// Incoming damage multiplier vs shielded targets (HOST STAND-IN, UNVERIFIED in game).
    pub fn vs_shield_multiplier(self) -> f32 {
        match self {
            ElementalDotKind::Shock => 2.0,
            ElementalDotKind::Fire => 0.75,
            ElementalDotKind::Corrosive => 0.75,
            ElementalDotKind::Slag => 1.0,
        }
    }

    /// Incoming damage multiplier vs armored targets (HOST STAND-IN, UNVERIFIED in game).
    pub fn vs_armor_multiplier(self) -> f32 {
        match self {
            ElementalDotKind::Corrosive => 1.5,
            ElementalDotKind::Fire => 0.75,
            ElementalDotKind::Shock => 1.0,
            ElementalDotKind::Slag => 1.0,
        }
    }
}

/// Active elemental status effect ticking on a world enemy (HOST STAND-IN, UNVERIFIED in game).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActiveElementalDot {
    pub kind: ElementalDotKind,
    pub dps: f32,
    pub remaining_sec: f32,
}

/// Classified world enemy archetype driven by installed level population exports (HOST STAND-IN stats, UNVERIFIED).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorldEnemyKind {
    BullymongMonglet,
    BullymongAdult,
    PsychoMelee,
    MarauderRanged,
    BossKnuckleDragger,
    BossBoomBewm,
    BossCaptainFlynt,
    SkagPup,
    LoaderBot,
}

impl WorldEnemyKind {
    /// Base health pool at level 1 (HOST STAND-IN combat tuning, UNVERIFIED in game).
    pub fn base_hp(self) -> f32 {
        match self {
            WorldEnemyKind::BullymongMonglet => 75.0,
            WorldEnemyKind::BullymongAdult => 180.0,
            WorldEnemyKind::PsychoMelee => 130.0,
            WorldEnemyKind::MarauderRanged => 120.0,
            WorldEnemyKind::BossKnuckleDragger => 650.0,
            WorldEnemyKind::BossBoomBewm => 720.0,
            WorldEnemyKind::BossCaptainFlynt => 950.0,
            WorldEnemyKind::SkagPup => 65.0,
            WorldEnemyKind::LoaderBot => 220.0,
        }
    }

    /// Base shield capacity at level 1 (HOST STAND-IN combat tuning, UNVERIFIED in game).
    pub fn shield_hp(self) -> f32 {
        match self {
            WorldEnemyKind::BullymongMonglet => 0.0,
            WorldEnemyKind::BullymongAdult => 0.0,
            WorldEnemyKind::PsychoMelee => 0.0,
            WorldEnemyKind::MarauderRanged => 50.0,
            WorldEnemyKind::BossKnuckleDragger => 0.0,
            WorldEnemyKind::BossBoomBewm => 200.0,
            WorldEnemyKind::BossCaptainFlynt => 300.0,
            WorldEnemyKind::SkagPup => 0.0,
            WorldEnemyKind::LoaderBot => 80.0,
        }
    }

    /// Base movement speed in Unreal units per second.
    /// Bullymong, Psycho, Marauder, Knuckle Dragger, Boom Bewm, and Captain Flynt speeds are calibrated from
    /// cooked `AIClassDefinition.GroundSpeed` & `RunStance0.SpeedScale` in `Glacial_Dynamic.upk` and
    /// `SouthernShelf_Dynamic.upk` (UNVERIFIED live); SkagPup and LoaderBot remain UNVERIFIED host stand-ins.
    pub fn move_speed_uu(self) -> f32 {
        match self {
            // Cooked `CharClass_PrimalBeastBaby.GroundSpeed = 300`, `RunStance0 = 1.0`.
            WorldEnemyKind::BullymongMonglet => 300.0,
            // Cooked `CharClass_PrimalBeast.GroundSpeed = 500 * RunStance0.SpeedScale 0.75 = 375`.
            WorldEnemyKind::BullymongAdult => 375.0,
            // Cooked `CharClass_Psycho.GroundSpeed = 622`, `RunStance0 = 1.0`.
            WorldEnemyKind::PsychoMelee => 622.0,
            // Cooked `CharClass_Marauder{Grunt,Regular,Midget}.GroundSpeed = 400`.
            WorldEnemyKind::MarauderRanged => 400.0,
            // Cooked `CharClass_PrimalBeast_KnuckleDragger.GroundSpeed = 500`.
            WorldEnemyKind::BossKnuckleDragger => 500.0,
            // Composite midpoint of cooked `CharClass_Boom = 300` and `CharClass_BoomBoom = 400`.
            WorldEnemyKind::BossBoomBewm => 350.0,
            // Cooked `CharClass_Flynt.GroundSpeed = 350`.
            WorldEnemyKind::BossCaptainFlynt => 350.0,
            // HOST STAND-IN, UNVERIFIED in game.
            WorldEnemyKind::SkagPup => 350.0,
            // HOST STAND-IN, UNVERIFIED in game.
            WorldEnemyKind::LoaderBot => 230.0,
        }
    }

    /// Effective attack engagement range in Unreal units (HOST STAND-IN combat tuning, UNVERIFIED in game).
    pub fn attack_range_uu(self) -> f32 {
        match self {
            WorldEnemyKind::BullymongMonglet => 140.0,
            WorldEnemyKind::BullymongAdult => 170.0,
            WorldEnemyKind::PsychoMelee => 135.0,
            WorldEnemyKind::MarauderRanged => 1400.0,
            WorldEnemyKind::BossKnuckleDragger => 210.0,
            WorldEnemyKind::BossBoomBewm => 1600.0,
            WorldEnemyKind::BossCaptainFlynt => 1500.0,
            WorldEnemyKind::SkagPup => 125.0,
            WorldEnemyKind::LoaderBot => 1500.0,
        }
    }

    /// Base per-attack damage dealt to the player (HOST STAND-IN combat tuning, UNVERIFIED in game).
    pub fn damage(self) -> f32 {
        match self {
            WorldEnemyKind::BullymongMonglet => 12.0,
            WorldEnemyKind::BullymongAdult => 24.0,
            WorldEnemyKind::PsychoMelee => 22.0,
            WorldEnemyKind::MarauderRanged => 14.0,
            WorldEnemyKind::BossKnuckleDragger => 38.0,
            WorldEnemyKind::BossBoomBewm => 32.0,
            WorldEnemyKind::BossCaptainFlynt => 40.0,
            WorldEnemyKind::SkagPup => 11.0,
            WorldEnemyKind::LoaderBot => 20.0,
        }
    }

    /// Base XP awarded upon kill (HOST STAND-IN combat tuning, UNVERIFIED in game).
    pub fn xp_reward(self) -> u32 {
        match self {
            WorldEnemyKind::BullymongMonglet => 35,
            WorldEnemyKind::BullymongAdult => 80,
            WorldEnemyKind::PsychoMelee => 65,
            WorldEnemyKind::MarauderRanged => 70,
            WorldEnemyKind::BossKnuckleDragger => 420,
            WorldEnemyKind::BossBoomBewm => 520,
            WorldEnemyKind::BossCaptainFlynt => 680,
            WorldEnemyKind::SkagPup => 30,
            WorldEnemyKind::LoaderBot => 110,
        }
    }

    /// Number of loot drops burst on death (HOST STAND-IN combat tuning, UNVERIFIED in game).
    pub fn loot_drop_count(self) -> usize {
        match self {
            WorldEnemyKind::BullymongMonglet => 1,
            WorldEnemyKind::BullymongAdult => 2,
            WorldEnemyKind::PsychoMelee => 2,
            WorldEnemyKind::MarauderRanged => 2,
            WorldEnemyKind::BossKnuckleDragger => 6,
            WorldEnemyKind::BossBoomBewm => 7,
            WorldEnemyKind::BossCaptainFlynt => 8,
            WorldEnemyKind::SkagPup => 1,
            WorldEnemyKind::LoaderBot => 3,
        }
    }

    /// Human-readable display name for HUD health bars and diagnostics (HOST STAND-IN, UNVERIFIED).
    pub fn display_name(self) -> &'static str {
        match self {
            WorldEnemyKind::BullymongMonglet => "Bullymong Monglet",
            WorldEnemyKind::BullymongAdult => "Bullymong",
            WorldEnemyKind::PsychoMelee => "Psycho",
            WorldEnemyKind::MarauderRanged => "Marauder",
            WorldEnemyKind::BossKnuckleDragger => "Knuckle Dragger",
            WorldEnemyKind::BossBoomBewm => "Boom Bewm",
            WorldEnemyKind::BossCaptainFlynt => "Captain Flynt",
            WorldEnemyKind::SkagPup => "Skag Pup",
            WorldEnemyKind::LoaderBot => "Loader Bot",
        }
    }

    /// True for named boss archetypes.
    pub fn is_boss(self) -> bool {
        matches!(
            self,
            WorldEnemyKind::BossKnuckleDragger
                | WorldEnemyKind::BossBoomBewm
                | WorldEnemyKind::BossCaptainFlynt
        )
    }

    /// True for ranged cover/strafe archetypes that emit [`EnemyProjectileShot`]; false for melee rushers.
    pub fn is_ranged(self) -> bool {
        matches!(
            self,
            WorldEnemyKind::MarauderRanged
                | WorldEnemyKind::BossBoomBewm
                | WorldEnemyKind::BossCaptainFlynt
                | WorldEnemyKind::LoaderBot
        )
    }

    /// True for armored mechanical enemies weak to Corrosive (HOST STAND-IN, UNVERIFIED in game).
    pub fn is_armored(self) -> bool {
        matches!(self, WorldEnemyKind::LoaderBot)
    }

    /// Time between successive attacks in seconds.
    /// `BullymongAdult` (`1.25 s`) is live-confirmed (`AI_MELEE_TARGETING_LIVE.md` sec 4, median `1.249 s`);
    /// `MarauderRanged` (`0.85 s`) lies inside cooked `AIBurstDelay = 0.1..1.0` (`WillowGame.upk`);
    /// remaining values are UNVERIFIED host tuning.
    pub fn attack_cooldown_sec(self) -> f32 {
        match self {
            WorldEnemyKind::BullymongMonglet => 1.05,
            WorldEnemyKind::BullymongAdult => BL2_BULLYMONG_MELEE_INTERVAL_SEC,
            WorldEnemyKind::PsychoMelee => 0.90,
            WorldEnemyKind::MarauderRanged => 0.85,
            WorldEnemyKind::BossKnuckleDragger => 1.35,
            WorldEnemyKind::BossBoomBewm => 1.15,
            WorldEnemyKind::BossCaptainFlynt => 0.90,
            WorldEnemyKind::SkagPup => 1.0,
            WorldEnemyKind::LoaderBot => 1.05,
        }
    }

    /// Projectile travel speed in uu/s for ranged archetypes (HOST STAND-IN, UNVERIFIED in game).
    pub fn projectile_speed_uu(self) -> f32 {
        match self {
            WorldEnemyKind::MarauderRanged => 3200.0,
            WorldEnemyKind::BossBoomBewm => 2200.0,
            WorldEnemyKind::BossCaptainFlynt => 2800.0,
            WorldEnemyKind::LoaderBot => 3000.0,
            _ => 0.0,
        }
    }

    /// Optional elemental affinity carried by this enemy's attacks (HOST STAND-IN, UNVERIFIED in game).
    pub fn attack_element(self) -> Option<ElementalDotKind> {
        match self {
            WorldEnemyKind::BossCaptainFlynt => Some(ElementalDotKind::Fire),
            _ => None,
        }
    }

    /// Host stand-in collision cylinder `(radius_uu, half_height_uu)` for swept movement and grounding
    /// (UNVERIFIED in game).
    pub fn collision_cylinder_uu(self) -> (f64, f64) {
        match self {
            WorldEnemyKind::BullymongMonglet | WorldEnemyKind::SkagPup => (28.0, 48.0),
            WorldEnemyKind::BullymongAdult => (44.0, 76.0),
            WorldEnemyKind::PsychoMelee | WorldEnemyKind::MarauderRanged => (34.0, 80.0),
            WorldEnemyKind::LoaderBot => (40.0, 84.0),
            WorldEnemyKind::BossKnuckleDragger => (56.0, 100.0),
            WorldEnemyKind::BossBoomBewm | WorldEnemyKind::BossCaptainFlynt => (44.0, 88.0),
        }
    }

    /// Collision cylinder [`Shape`] used when sweeping this archetype against [`CollisionWorld`]
    /// (HOST STAND-IN, UNVERIFIED in game).
    pub fn collision_shape(self) -> Shape {
        let (radius, half_height) = self.collision_cylinder_uu();
        Shape::Cylinder { radius, half_height }
    }

    /// Eye height offset above cylinder centre `location[2]` (uu) for LOS queries and projectile origins
    /// (HOST STAND-IN, UNVERIFIED in game).
    pub fn eye_height_offset_uu(self) -> f64 {
        let (_, half_h) = self.collision_cylinder_uu();
        (half_h * 0.80).max(32.0)
    }

    /// True for Bullymong / Knuckle Dragger archetypes capable of mid-range parabolic boulder throws
    /// (HOST STAND-IN, UNVERIFIED in game).
    pub fn can_throw_boulder(self) -> bool {
        matches!(
            self,
            WorldEnemyKind::BullymongMonglet
                | WorldEnemyKind::BullymongAdult
                | WorldEnemyKind::BossKnuckleDragger
        )
    }

    /// Cooldown (seconds) between mid-range parabolic boulder throws (HOST STAND-IN, UNVERIFIED in game).
    pub fn boulder_cooldown_sec(self) -> f32 {
        match self {
            WorldEnemyKind::BossKnuckleDragger => 4.0,
            WorldEnemyKind::BullymongAdult => 4.6,
            WorldEnemyKind::BullymongMonglet => 5.2,
            _ => 0.0,
        }
    }

    /// True for archetypes equipped with ballistic gap-closing leaps (cooked `Action_LeapAtTarget` on
    /// Bullymongs, Knuckle Dragger, and Captain Flynt; SkagPup UNVERIFIED host stand-in).
    pub fn can_leap(self) -> bool {
        matches!(
            self,
            WorldEnemyKind::BullymongMonglet
                | WorldEnemyKind::BullymongAdult
                | WorldEnemyKind::BossKnuckleDragger
                | WorldEnemyKind::BossCaptainFlynt
                | WorldEnemyKind::SkagPup
        )
    }

    /// Archetype-specific Fire elemental damage resistance multiplier.
    /// Captain Flynt has cooked `0.05` (`95%` fire resistance; `CharClass_Flynt.BaseIncendiaryDamageModifiers` in
    /// `SouthernShelf_Dynamic.upk`; UNVERIFIED live). All other archetypes default to `1.0`.
    pub fn fire_damage_multiplier(self) -> f32 {
        match self {
            WorldEnemyKind::BossCaptainFlynt => BL2_FLYNT_FIRE_RESISTANCE_MULT,
            _ => 1.0,
        }
    }

    /// Returns the cooked/live-calibrated combat archetype profile for this enemy kind (Wave 5B lane P5-15).
    pub fn combat_profile(self) -> EnemyCombatArchetypeProfile {
        match self {
            WorldEnemyKind::BullymongMonglet => EnemyCombatArchetypeProfile {
                melee_windup_sec: 0.34,
                melee_lunge_speed_mult: 1.25,
                melee_recovery_sec: 1.05,
                can_leap: true,
                // Cooked `AIDef_PrimalBeastBaby`: leap band 480..2048, speed 2500, angle 0.45.
                leap_min_range_uu: 480.0,
                leap_max_range_uu: 2048.0,
                leap_launch_windup_sec: BL2_BULLYMONG_LEAP_LAUNCH_WINDUP_SEC,
                leap_speed_uu_s: BL2_BULLYMONG_LEAP_SPEED_ADULT_UU_S,
                leap_angle_pct: BL2_BULLYMONG_LEAP_ANGLE_PCT_BABY,
                leap_cooldown_sec: 5.0,
                ranged_burst_shots: 0,
                ranged_burst_shot_interval_sec: 0.0,
                ranged_burst_pause_sec: 0.0,
                preferred_range_min_frac: 0.0,
                preferred_range_max_frac: 0.0,
                stagger_damage_threshold_frac: 0.18,
                stagger_duration_sec: BL2_STAGGER_REST_TIME_MIN_SEC,
                stagger_immunity_sec: 2.0,
                injured_health_pct: BL2_BULLYMONG_INJURED_HEALTH_PCT,
                injured_speed_scale: BL2_BULLYMONG_INJURED_SPEED_SCALE,
                fire_damage_resistance_mult: 1.0,
                den_engagement_forget_sec: BL2_DEN_MIN_ENGAGEMENT_TIME_BULLYMONG_SEC,
                den_provoked_forget_sec: BL2_DEN_MIN_PROVOKED_TIME_BULLYMONG_SEC,
            },
            WorldEnemyKind::BullymongAdult => EnemyCombatArchetypeProfile {
                // Live-confirmed `AI_MELEE_TARGETING_LIVE.md` sec 4: windup 0.41 s, interval 1.25 s.
                melee_windup_sec: BL2_BULLYMONG_MELEE_WINDUP_SEC,
                melee_lunge_speed_mult: 1.30,
                melee_recovery_sec: BL2_BULLYMONG_MELEE_INTERVAL_SEC,
                can_leap: true,
                // Cooked `AIDef_PrimalBeastAdult`: leap band 1024..2048, speed 2500, angle 0.40.
                leap_min_range_uu: 1024.0,
                leap_max_range_uu: 2048.0,
                leap_launch_windup_sec: BL2_BULLYMONG_LEAP_LAUNCH_WINDUP_SEC,
                leap_speed_uu_s: BL2_BULLYMONG_LEAP_SPEED_ADULT_UU_S,
                leap_angle_pct: BL2_BULLYMONG_LEAP_ANGLE_PCT_ADULT,
                leap_cooldown_sec: 5.5,
                ranged_burst_shots: 0,
                ranged_burst_shot_interval_sec: 0.0,
                ranged_burst_pause_sec: 0.0,
                preferred_range_min_frac: 0.0,
                preferred_range_max_frac: 0.0,
                stagger_damage_threshold_frac: 0.22,
                stagger_duration_sec: 0.65,
                stagger_immunity_sec: 2.5,
                injured_health_pct: BL2_BULLYMONG_INJURED_HEALTH_PCT,
                injured_speed_scale: BL2_BULLYMONG_INJURED_SPEED_SCALE,
                fire_damage_resistance_mult: 1.0,
                den_engagement_forget_sec: BL2_DEN_MIN_ENGAGEMENT_TIME_BULLYMONG_SEC,
                den_provoked_forget_sec: BL2_DEN_MIN_PROVOKED_TIME_BULLYMONG_SEC,
            },
            WorldEnemyKind::PsychoMelee => EnemyCombatArchetypeProfile {
                melee_windup_sec: 0.32,
                melee_lunge_speed_mult: 1.15,
                melee_recovery_sec: 0.90,
                can_leap: false,
                leap_min_range_uu: 0.0,
                leap_max_range_uu: 0.0,
                leap_launch_windup_sec: 0.0,
                leap_speed_uu_s: 0.0,
                leap_angle_pct: 0.0,
                leap_cooldown_sec: 0.0,
                ranged_burst_shots: 0,
                ranged_burst_shot_interval_sec: 0.0,
                ranged_burst_pause_sec: 0.0,
                preferred_range_min_frac: 0.0,
                preferred_range_max_frac: 0.0,
                stagger_damage_threshold_frac: 0.20,
                stagger_duration_sec: BL2_STAGGER_REST_TIME_MIN_SEC,
                stagger_immunity_sec: 2.2,
                // Cooked `CharClass_Psycho.InjuredHealthPct = 0.0` (Psychos never crawl).
                injured_health_pct: 0.0,
                injured_speed_scale: 1.0,
                fire_damage_resistance_mult: 1.0,
                den_engagement_forget_sec: BL2_DEN_MIN_ENGAGEMENT_TIME_BANDIT_SEC,
                den_provoked_forget_sec: BL2_DEN_MIN_PROVOKED_TIME_BANDIT_SEC,
            },
            WorldEnemyKind::MarauderRanged => EnemyCombatArchetypeProfile {
                melee_windup_sec: 0.35,
                melee_lunge_speed_mult: 1.0,
                melee_recovery_sec: 0.85,
                can_leap: false,
                leap_min_range_uu: 0.0,
                leap_max_range_uu: 0.0,
                leap_launch_windup_sec: 0.0,
                leap_speed_uu_s: 0.0,
                leap_angle_pct: 0.0,
                leap_cooldown_sec: 0.0,
                // Cooked `AIBurstCount = 3..=5`, `WT_Bandit_AssaultRifle.FireRate = 0.15`, `AIBurstDelay = 0.1..=1.0`.
                ranged_burst_shots: 4,
                ranged_burst_shot_interval_sec: BL2_BANDIT_AR_FIRE_INTERVAL_SEC,
                ranged_burst_pause_sec: 0.85,
                preferred_range_min_frac: 0.35,
                preferred_range_max_frac: 0.85,
                stagger_damage_threshold_frac: 0.20,
                stagger_duration_sec: BL2_STAGGER_REST_TIME_MIN_SEC,
                stagger_immunity_sec: 2.2,
                injured_health_pct: 0.0,
                injured_speed_scale: 1.0,
                fire_damage_resistance_mult: 1.0,
                den_engagement_forget_sec: BL2_DEN_MIN_ENGAGEMENT_TIME_BANDIT_SEC,
                den_provoked_forget_sec: BL2_DEN_MIN_PROVOKED_TIME_BANDIT_SEC,
            },
            WorldEnemyKind::BossKnuckleDragger => EnemyCombatArchetypeProfile {
                melee_windup_sec: 0.48,
                melee_lunge_speed_mult: 1.35,
                melee_recovery_sec: 1.35,
                can_leap: true,
                // Cooked `AIDef_PrimalBeast_KnuckleDragger`: leap range 1024..6144, speed 2500, angle 0.40.
                leap_min_range_uu: 1024.0,
                leap_max_range_uu: 6144.0,
                leap_launch_windup_sec: BL2_BULLYMONG_LEAP_LAUNCH_WINDUP_SEC,
                leap_speed_uu_s: BL2_BULLYMONG_LEAP_SPEED_ADULT_UU_S,
                leap_angle_pct: BL2_BULLYMONG_LEAP_ANGLE_PCT_ADULT,
                leap_cooldown_sec: 6.0,
                ranged_burst_shots: 0,
                ranged_burst_shot_interval_sec: 0.0,
                ranged_burst_pause_sec: 0.0,
                preferred_range_min_frac: 0.0,
                preferred_range_max_frac: 0.0,
                stagger_damage_threshold_frac: 0.30,
                stagger_duration_sec: 0.70,
                stagger_immunity_sec: 4.5,
                injured_health_pct: BL2_BULLYMONG_INJURED_HEALTH_PCT,
                injured_speed_scale: BL2_BULLYMONG_INJURED_SPEED_SCALE,
                fire_damage_resistance_mult: 1.0,
                den_engagement_forget_sec: BL2_DEN_MIN_ENGAGEMENT_TIME_BULLYMONG_SEC,
                den_provoked_forget_sec: BL2_DEN_MIN_PROVOKED_TIME_BULLYMONG_SEC,
            },
            WorldEnemyKind::BossBoomBewm => EnemyCombatArchetypeProfile {
                melee_windup_sec: 0.42,
                melee_lunge_speed_mult: 1.0,
                melee_recovery_sec: 1.15,
                can_leap: false,
                leap_min_range_uu: 0.0,
                leap_max_range_uu: 0.0,
                leap_launch_windup_sec: 0.0,
                leap_speed_uu_s: 0.0,
                leap_angle_pct: 0.0,
                leap_cooldown_sec: 0.0,
                ranged_burst_shots: 3,
                ranged_burst_shot_interval_sec: BL2_BANDIT_PISTOL_FIRE_INTERVAL_SEC,
                ranged_burst_pause_sec: 1.15,
                preferred_range_min_frac: 0.40,
                preferred_range_max_frac: 0.88,
                stagger_damage_threshold_frac: 0.30,
                stagger_duration_sec: 0.60,
                stagger_immunity_sec: 4.5,
                injured_health_pct: 0.0,
                injured_speed_scale: 1.0,
                fire_damage_resistance_mult: 1.0,
                den_engagement_forget_sec: BL2_DEN_MIN_ENGAGEMENT_TIME_BANDIT_SEC,
                den_provoked_forget_sec: BL2_DEN_MIN_PROVOKED_TIME_BANDIT_SEC,
            },
            WorldEnemyKind::BossCaptainFlynt => EnemyCombatArchetypeProfile {
                melee_windup_sec: 0.40,
                // Cooked `CharClass_Flynt.SprintStance0 = 2.5`; scaled conservatively for melee lunge.
                melee_lunge_speed_mult: 1.40,
                melee_recovery_sec: 0.90,
                can_leap: true,
                // Cooked `AIDef_Flynt.Action_LeapAtTarget`: band 1024..2048.
                leap_min_range_uu: 1024.0,
                leap_max_range_uu: 2048.0,
                leap_launch_windup_sec: BL2_BULLYMONG_LEAP_LAUNCH_WINDUP_SEC,
                leap_speed_uu_s: BL2_BULLYMONG_LEAP_SPEED_REGULAR_UU_S,
                leap_angle_pct: BL2_BULLYMONG_LEAP_ANGLE_PCT_ADULT,
                leap_cooldown_sec: 7.0,
                ranged_burst_shots: 4,
                ranged_burst_shot_interval_sec: 0.20,
                ranged_burst_pause_sec: 0.90,
                preferred_range_min_frac: 0.30,
                preferred_range_max_frac: 0.85,
                stagger_damage_threshold_frac: 0.35,
                stagger_duration_sec: 0.60,
                stagger_immunity_sec: 5.0,
                // Cooked `CharClass_Flynt.InjuredHealthPct = 0.0`.
                injured_health_pct: 0.0,
                injured_speed_scale: 1.0,
                fire_damage_resistance_mult: BL2_FLYNT_FIRE_RESISTANCE_MULT,
                den_engagement_forget_sec: BL2_DEN_MIN_ENGAGEMENT_TIME_BANDIT_SEC,
                den_provoked_forget_sec: BL2_DEN_MIN_PROVOKED_TIME_BANDIT_SEC,
            },
            WorldEnemyKind::SkagPup => EnemyCombatArchetypeProfile {
                melee_windup_sec: 0.30,
                melee_lunge_speed_mult: 1.25,
                melee_recovery_sec: 1.0,
                can_leap: true,
                leap_min_range_uu: 420.0,
                leap_max_range_uu: 1200.0,
                leap_launch_windup_sec: 0.65,
                leap_speed_uu_s: BL2_BULLYMONG_LEAP_SPEED_REGULAR_UU_S,
                leap_angle_pct: BL2_BULLYMONG_LEAP_ANGLE_PCT_ADULT,
                leap_cooldown_sec: 5.0,
                ranged_burst_shots: 0,
                ranged_burst_shot_interval_sec: 0.0,
                ranged_burst_pause_sec: 0.0,
                preferred_range_min_frac: 0.0,
                preferred_range_max_frac: 0.0,
                stagger_damage_threshold_frac: 0.18,
                stagger_duration_sec: BL2_STAGGER_REST_TIME_MIN_SEC,
                stagger_immunity_sec: 2.0,
                injured_health_pct: 0.0,
                injured_speed_scale: 1.0,
                fire_damage_resistance_mult: 1.0,
                den_engagement_forget_sec: BL2_DEN_MIN_ENGAGEMENT_TIME_BULLYMONG_SEC,
                den_provoked_forget_sec: BL2_DEN_MIN_PROVOKED_TIME_BULLYMONG_SEC,
            },
            WorldEnemyKind::LoaderBot => EnemyCombatArchetypeProfile {
                melee_windup_sec: 0.45,
                melee_lunge_speed_mult: 1.0,
                melee_recovery_sec: 1.05,
                can_leap: false,
                leap_min_range_uu: 0.0,
                leap_max_range_uu: 0.0,
                leap_launch_windup_sec: 0.0,
                leap_speed_uu_s: 0.0,
                leap_angle_pct: 0.0,
                leap_cooldown_sec: 0.0,
                ranged_burst_shots: 3,
                ranged_burst_shot_interval_sec: 0.18,
                ranged_burst_pause_sec: 1.05,
                preferred_range_min_frac: 0.40,
                preferred_range_max_frac: 0.88,
                stagger_damage_threshold_frac: 0.25,
                stagger_duration_sec: 0.60,
                stagger_immunity_sec: 3.0,
                injured_health_pct: 0.0,
                injured_speed_scale: 1.0,
                fire_damage_resistance_mult: 1.0,
                den_engagement_forget_sec: BL2_DEN_MIN_ENGAGEMENT_TIME_BANDIT_SEC,
                den_provoked_forget_sec: BL2_DEN_MIN_PROVOKED_TIME_BANDIT_SEC,
            },
        }
    }
}

/// Lightweight data-driven trigger category decoded from a cooked `BehaviorProviderDefinition` /
/// `AIBehaviorProviderDefinition` (`EventData2` + `BehaviorData2` + `VariableData`).
/// Host runtime dispatch of these hooks remains `UNVERIFIED` against the live game.
#[derive(Debug, Clone, PartialEq)]
pub enum EnemyBehaviorTriggerKind {
    OnSpawn,
    OnDamaged,
    OnHealthThreshold { fraction: f32 },
    OnDeath,
    Custom(String),
}

/// One decoded behavior hook attached to an enemy instance from cooked `BehaviorProviderDefinition` data.
#[derive(Debug, Clone, PartialEq)]
pub struct EnemyBehaviorTrigger {
    pub sequence_name: String,
    pub event_name: String,
    pub kind: EnemyBehaviorTriggerKind,
    pub behavior_classes: Vec<String>,
    pub max_trigger_count: i32,
    pub re_trigger_delay_sec: f32,
    pub fired_count: u32,
    pub cooldown_remaining_sec: f32,
}

impl EnemyBehaviorTrigger {
    fn can_fire(&self) -> bool {
        if self.cooldown_remaining_sec > 0.0 {
            return false;
        }
        if self.max_trigger_count > 0 && self.fired_count >= self.max_trigger_count as u32 {
            return false;
        }
        true
    }

    fn record_fired(&mut self) -> String {
        self.fired_count = self.fired_count.saturating_add(1);
        if self.re_trigger_delay_sec.is_finite() && self.re_trigger_delay_sec > 0.0 {
            self.cooldown_remaining_sec = self.re_trigger_delay_sec;
        }
        format!("{}:{}", self.sequence_name, self.event_name)
    }
}

/// Collection of cooked data-driven behavior triggers attached to an [`EnemyBlueprint`] and cloned onto
/// each spawned [`WorldEnemyInstance`] (decoded via [`ow_behavior::provider::ProviderData`] or direct
/// package tag + [`ow_behavior::provider::VALUE_SIZES`] extraction; runtime hook dispatch `UNVERIFIED`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EnemyBehaviorHooks {
    pub provider_paths: Vec<String>,
    pub triggers: Vec<EnemyBehaviorTrigger>,
    pub values_decoded: bool,
}

impl EnemyBehaviorHooks {
    /// Builds [`EnemyBehaviorHooks`] directly from a decoded [`ow_behavior::provider::ProviderData`].
    pub fn from_provider_data(provider: &ow_behavior::provider::ProviderData) -> Self {
        let mut out = Self {
            provider_paths: if provider.path.is_empty() {
                Vec::new()
            } else {
                vec![provider.path.clone()]
            },
            triggers: Vec::new(),
            values_decoded: provider.values_decoded,
        };
        for seq in &provider.sequences {
            for ev in &seq.events {
                if !ev.enabled {
                    continue;
                }
                let end = ev.start.saturating_add(ev.length).min(seq.links.len());
                let mut behavior_classes: Vec<String> = Vec::new();
                let mut threshold_frac: Option<f32> = None;
                for link in seq.links.get(ev.start..end).unwrap_or(&[]) {
                    let Some(beh) = seq.behaviors.get(link.behavior) else {
                        continue;
                    };
                    if !beh.class.is_empty() && !behavior_classes.iter().any(|c| c == &beh.class) {
                        behavior_classes.push(beh.class.clone());
                    }
                    if provider.values_decoded
                        && threshold_frac.is_none()
                        && beh.class.to_ascii_lowercase().contains("comparefloat")
                    {
                        for vlink in &beh.variables {
                            for &vidx in &vlink.variables {
                                if let Some(var) = seq.variables.get(vidx)
                                    && var.var_type == "BVAR_Float"
                                {
                                    let f = f32::from_bits(var.word as u32);
                                    if f.is_finite() && f > 0.0 && f < 1.0 {
                                        threshold_frac = Some(f);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
                let kind = classify_behavior_event_kind(&ev.name, threshold_frac);
                out.triggers.push(EnemyBehaviorTrigger {
                    sequence_name: seq.name.clone(),
                    event_name: ev.name.clone(),
                    kind,
                    behavior_classes,
                    max_trigger_count: ev.max_trigger_count,
                    re_trigger_delay_sec: if ev.re_trigger_delay.is_finite() && ev.re_trigger_delay > 0.0 {
                        ev.re_trigger_delay as f32
                    } else {
                        0.0
                    },
                    fired_count: 0,
                    cooldown_remaining_sec: 0.0,
                });
            }
        }
        out
    }

    /// Merges another decoded provider's hooks into `self` without duplicating identical provider paths.
    pub fn merge(&mut self, other: EnemyBehaviorHooks) {
        for path in other.provider_paths {
            if !self.provider_paths.iter().any(|p| p.eq_ignore_ascii_case(&path)) {
                self.provider_paths.push(path);
            }
        }
        self.values_decoded |= other.values_decoded;
        self.triggers.extend(other.triggers);
    }

    pub fn is_empty(&self) -> bool {
        self.triggers.is_empty()
    }

    /// Ticks trigger re-trigger cooldowns by `dt_sec`.
    pub fn tick_cooldowns(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        for trig in &mut self.triggers {
            if trig.cooldown_remaining_sec > 0.0 {
                trig.cooldown_remaining_sec = (trig.cooldown_remaining_sec - dt_sec).max(0.0);
            }
        }
    }

    /// Fires all eligible `OnSpawn` triggers and returns fired `sequence:event` keys.
    pub fn fire_on_spawn(&mut self) -> Vec<String> {
        let mut fired = Vec::new();
        for trig in &mut self.triggers {
            if matches!(trig.kind, EnemyBehaviorTriggerKind::OnSpawn) && trig.can_fire() {
                fired.push(trig.record_fired());
            }
        }
        fired
    }

    /// Fires all eligible `OnDamaged` and `OnHealthThreshold` triggers at `health_frac`.
    pub fn fire_on_damaged(&mut self, health_frac: f32) -> Vec<String> {
        let mut fired = Vec::new();
        for trig in &mut self.triggers {
            if !trig.can_fire() {
                continue;
            }
            let matched = match trig.kind {
                EnemyBehaviorTriggerKind::OnDamaged => true,
                EnemyBehaviorTriggerKind::OnHealthThreshold { fraction } => {
                    health_frac.is_finite() && health_frac <= fraction && trig.fired_count == 0
                }
                _ => false,
            };
            if matched {
                fired.push(trig.record_fired());
            }
        }
        fired
    }

    /// Fires all eligible `OnDeath` triggers.
    pub fn fire_on_death(&mut self) -> Vec<String> {
        let mut fired = Vec::new();
        for trig in &mut self.triggers {
            if matches!(trig.kind, EnemyBehaviorTriggerKind::OnDeath) && trig.can_fire() {
                fired.push(trig.record_fired());
            }
        }
        fired
    }
}

fn classify_behavior_event_kind(event_name: &str, threshold_frac: Option<f32>) -> EnemyBehaviorTriggerKind {
    let lower = event_name.trim().to_ascii_lowercase();
    if lower == "onspawn" || lower == "onspawned" || lower == "onbehaviorsequenceenabled" {
        EnemyBehaviorTriggerKind::OnSpawn
    } else if lower == "ondeath" || lower == "ondied" || lower == "onkilled" {
        EnemyBehaviorTriggerKind::OnDeath
    } else if lower == "ontakedamage" || lower == "ondamaged" || lower == "onhealthchanged" {
        if let Some(frac) = threshold_frac {
            EnemyBehaviorTriggerKind::OnHealthThreshold { fraction: frac }
        } else {
            EnemyBehaviorTriggerKind::OnDamaged
        }
    } else {
        EnemyBehaviorTriggerKind::Custom(event_name.to_string())
    }
}

/// Cooked per-enemy stat & behavior blueprint extracted directly from `.upk`
/// `AIPawnBalanceDefinition` -> `WillowAIPawn` -> `AIClassDefinition` -> `AIDefinition` /
/// `WillowAIDenDefinition` -> `BehaviorProviderDefinition` chains.
///
/// Whenever attached onto [`WorldEnemySpawnPoint`] / [`WorldEnemyInstance`], cooked fields override
/// the legacy [`WorldEnemyKind`] fallback tables cleanly while leaving synthetic unit tests
/// (`blueprint: None`) unchanged. Host combat formulas consuming these values remain `UNVERIFIED`.
#[derive(Debug, Clone, PartialEq)]
pub struct EnemyBlueprint {
    /// Canonical cache key (balance definition path, else class definition path).
    pub balance_path: String,
    /// Optional resolved `AIClassDefinition` path.
    pub ai_class_path: Option<String>,
    /// Optional resolved `AIDefinition` / `WillowAIDefinition` path.
    pub ai_def_path: Option<String>,
    /// Optional resolved `WillowAIDenDefinition` path (from `PopulationDef.AIDef`).
    pub den_def_path: Option<String>,
    /// Cooked `PlayThroughs[0].DisplayName` (or `AIClassDefinition.DefaultDisplayName`).
    pub display_name: Option<String>,
    /// Cooked `Attribute_HealthMultiplier` (or explicit `HealthMultiplier`).
    pub health_multiplier: Option<f32>,
    /// Optional explicit `BaseHealth` override when declared directly on a balance definition.
    pub base_health: Option<f32>,
    /// Optional cooked shield capacity / shield balance hint.
    pub shield_capacity: Option<f32>,
    /// Cooked `Attribute_EnemyNonWeaponDamageMultiplier` when declared.
    pub non_weapon_damage_multiplier: Option<f32>,
    /// Cooked `AIClassDefinition.GroundSpeed` (uu/s).
    pub move_speed_uu: Option<f32>,
    /// Cooked `CylinderComponent.(CollisionRadius, CollisionHeight)` (half-height in uu).
    pub collision_cylinder_uu: Option<(f64, f64)>,
    /// Cooked `AIDefinition.TargetSearchRadius` (uu).
    pub aggro_radius_uu: Option<f64>,
    /// Cooked `WillowAIDenDefinition.MinEngagementTime` (seconds).
    pub min_engagement_time_sec: Option<f32>,
    /// Cooked `WillowAIDenDefinition.MinProvokedTime` (seconds).
    pub min_provoked_time_sec: Option<f32>,
    /// Cooked `ExperienceAwarded` or resolved `Attribute_ExperienceMultiplier` level-1 XP.
    pub xp_reward: Option<u32>,
    /// Cooked `AIPawnBalanceDefinition.Champion` flag.
    pub is_champion: bool,
    /// Decoded `BehaviorProviderDefinition` / `AIBehaviorProviderDefinition` triggers.
    pub behavior_hooks: EnemyBehaviorHooks,
}

impl EnemyBlueprint {
    /// Computes level-scaled max HP from cooked `base_health` / `health_multiplier` using BL2's
    /// Playthrough 1 enemy health curve (`50.5 * (1 + 0.02 * L) * 1.13^L * mult`, `UNVERIFIED` live),
    /// returning `None` when neither cooked field was present so callers fall back to [`WorldEnemyKind`].
    pub fn compute_max_hp(&self, level: u32) -> Option<f32> {
        let lvl = f64::from(level.max(1));
        if let Some(base) = self.base_health.filter(|v| v.is_finite() && *v > 0.0) {
            let mult = self
                .health_multiplier
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(1.0);
            let scale = 1.0 + 0.12 * (lvl - 1.0);
            let hp = f64::from(base) * f64::from(mult) * scale;
            return (hp.is_finite() && hp >= 1.0).then_some(hp as f32);
        }
        if let Some(mult) = self.health_multiplier.filter(|v| v.is_finite() && *v > 0.0) {
            let base = (50.5 * (1.0 + 0.02 * lvl) * pow_f64(1.13, lvl)).max(1.0);
            let hp = base * f64::from(mult);
            return (hp.is_finite() && hp >= 1.0).then_some(hp as f32);
        }
        None
    }

    /// Computes level-scaled applied melee damage from cooked `non_weapon_damage_multiplier` using
    /// BL2's Playthrough 1 melee curve (`8.0 * 1.13^L * mult * 0.65 * (1 + 0.02 * L)`), returning
    /// `None` when absent.
    pub fn compute_applied_melee_damage(&self, level: u32) -> Option<f32> {
        let mult = self
            .non_weapon_damage_multiplier
            .filter(|v| v.is_finite() && *v > 0.0)?;
        let lvl = f64::from(level.max(1));
        let arrival = (8.0 * pow_f64(1.13, lvl) * f64::from(mult)).max(1.0);
        let applied = arrival * 0.65 * (1.0 + 0.02 * lvl);
        (applied.is_finite() && applied > 0.0).then_some(applied as f32)
    }

    /// Infers an optional [`BadassModifier`] (with optional elemental aura) from `balance_path`,
    /// `ai_class_path`, and `display_name` when labeled as a Badass variant (`UNVERIFIED` host stand-in).
    pub fn infer_badass_modifier(&self) -> Option<BadassModifier> {
        let bp_lower = self.balance_path.to_ascii_lowercase();
        let dn_lower = self
            .display_name
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        let cls_lower = self
            .ai_class_path
            .as_deref()
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_badass = bp_lower.contains("badass")
            || dn_lower.contains("badass")
            || cls_lower.contains("badass");
        if !is_badass {
            return None;
        }
        let has_any = |needles: &[&str]| {
            needles.iter().any(|n| {
                bp_lower.contains(n) || dn_lower.contains(n) || cls_lower.contains(n)
            })
        };
        let element = if has_any(&["fire", "incendiary", "pyro", "burn"]) {
            Some(ElementalDotKind::Fire)
        } else if has_any(&["shock", "electric", "volt"]) {
            Some(ElementalDotKind::Shock)
        } else if has_any(&["corrosive", "acid", "caustic"]) {
            Some(ElementalDotKind::Corrosive)
        } else if has_any(&["slag"]) {
            Some(ElementalDotKind::Slag)
        } else {
            None
        };
        Some(match element {
            Some(el) => BadassModifier::elemental(el),
            None => BadassModifier::standard(),
        })
    }
}

/// Deterministic cache of decoded cooked [`EnemyBlueprint`]s keyed by lowercase balance/class path.
#[derive(Debug, Clone, Default)]
pub struct EnemyBlueprintCache {
    entries: DetMap<String, Arc<EnemyBlueprint>>,
}

impl EnemyBlueprintCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, key: &str) -> Option<Arc<EnemyBlueprint>> {
        self.entries.get(&key.to_ascii_lowercase()).cloned()
    }

    pub fn insert(&mut self, key: String, bp: Arc<EnemyBlueprint>) {
        self.entries.insert(key.to_ascii_lowercase(), bp);
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn values(&self) -> impl Iterator<Item = &Arc<EnemyBlueprint>> {
        self.entries.values()
    }
}

/// Array typer for cooked population, pawn balance, AI class, and behavior provider struct arrays.
struct EnemyBlueprintArrayTyper;

impl props::ArrayTyper for EnemyBlueprintArrayTyper {
    fn element(&self, _scope: &props::ArrayScope<'_>, property: &str) -> Option<props::ElementType> {
        if property.eq_ignore_ascii_case("ActorArchetypeList") {
            Some(props::ElementType::Struct("PopulationActorArchetype".to_string()))
        } else if property.eq_ignore_ascii_case("PlayThroughs") {
            Some(props::ElementType::Struct("PlayThroughData".to_string()))
        } else if property.eq_ignore_ascii_case("Grades")
            || property.eq_ignore_ascii_case("GradeModifiers")
        {
            Some(props::ElementType::Struct("BalanceGradeData".to_string()))
        } else if property.eq_ignore_ascii_case("AttributeStartingValues") {
            Some(props::ElementType::Struct("AttributeStartingValueData".to_string()))
        } else if property.eq_ignore_ascii_case("BehaviorSequences") {
            Some(props::ElementType::Struct("BehaviorSequenceData".to_string()))
        } else if property.eq_ignore_ascii_case("EventData2") {
            Some(props::ElementType::Struct("BehaviorEventData2".to_string()))
        } else if property.eq_ignore_ascii_case("BehaviorData2") {
            Some(props::ElementType::Struct("BehaviorData2".to_string()))
        } else if property.eq_ignore_ascii_case("ConsolidatedOutputLinkData") {
            Some(props::ElementType::Struct("BehaviorOutputLinkData".to_string()))
        } else if property.eq_ignore_ascii_case("VariableData") {
            Some(props::ElementType::Struct("BehaviorVariableData".to_string()))
        } else if property.eq_ignore_ascii_case("ConsolidatedVariableLinkData") {
            Some(props::ElementType::Struct("BehaviorVariableLinkData".to_string()))
        } else if property.eq_ignore_ascii_case("ConsolidatedLinkedVariables") {
            Some(props::ElementType::Int)
        } else {
            None
        }
    }
}

fn read_blueprint_export_props(pkg: &Package, export_idx: i32) -> Option<(Vec<PropEntry>, usize)> {
    for prefix in [
        PropertyPrefix::Ordinary,
        PropertyPrefix::Component,
        PropertyPrefix::PlacedActor,
    ] {
        if let Ok(stream) = props::read_tagged(pkg, export_idx, prefix.bytes(), &EnemyBlueprintArrayTyper) {
            return Some((stream.entries, stream.end));
        }
    }
    None
}

fn prop_str_clean(entries: &[PropEntry], names: &[&str]) -> Option<String> {
    for &name in names {
        if let Some(entry) = entries.iter().find(|e| e.name.eq_ignore_ascii_case(name)) {
            let raw = match &entry.value {
                PropValue::Str(s) | PropValue::Name(s) => s.as_str(),
                _ => continue,
            };
            let trimmed = raw.trim();
            if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("None") {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn prop_int_ci(entries: &[PropEntry], names: &[&str]) -> Option<i32> {
    for &name in names {
        if let Some(entry) = entries.iter().find(|e| e.name.eq_ignore_ascii_case(name)) {
            match entry.value {
                PropValue::Int(v) => return Some(v),
                PropValue::Byte(v) => return Some(i32::from(v)),
                PropValue::Float(v) if v.is_finite() => return Some(v as i32),
                _ => {}
            }
        }
    }
    None
}

fn prop_bool_ci(entries: &[PropEntry], name: &str) -> Option<bool> {
    match entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(name))
        .map(|e| &e.value)
    {
        Some(PropValue::Bool(v)) => Some(*v),
        _ => None,
    }
}

fn prop_f32_ci(entries: &[PropEntry], names: &[&str]) -> Option<f32> {
    for &name in names {
        let Some(entry) = entries.iter().find(|e| e.name.eq_ignore_ascii_case(name)) else {
            continue;
        };
        match &entry.value {
            PropValue::Float(v) if v.is_finite() => return Some(*v),
            PropValue::Int(v) => return Some(*v as f32),
            PropValue::Byte(v) => return Some(f32::from(*v)),
            PropValue::Struct { fields, .. } => {
                if let Some(base) = fields
                    .iter()
                    .find(|f| f.name.eq_ignore_ascii_case("BaseValueConstant"))
                {
                    match base.value {
                        PropValue::Float(v) if v.is_finite() => return Some(v),
                        PropValue::Int(v) => return Some(v as f32),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn prop_object_ci(entries: &[PropEntry], names: &[&str]) -> Option<i32> {
    for &name in names {
        if let Some(PropValue::Object(r)) = entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
            .map(|e| &e.value)
            && *r != 0
        {
            return Some(*r);
        }
    }
    None
}

fn unpack_behavior_subarray(entries: &[PropEntry], field_name: &str) -> (usize, usize) {
    let Some(PropValue::Struct { fields, .. }) = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(field_name))
        .map(|e| &e.value)
    else {
        return (0, 0);
    };
    let raw = prop_int_ci(fields, &["ArrayIndexAndLength"]).unwrap_or(0) as u32;
    ((raw >> 16) as usize, (raw & 0xFFFF) as usize)
}

/// Upper safety clamp (uu/s) on cooked `AIClassDefinition.GroundSpeed` (HOST STAND-IN, UNVERIFIED).
pub const MAX_BLUEPRINT_MOVE_SPEED_UU: f32 = 2_500.0;
/// Upper safety clamp (uu) on cooked `AIDefinition.TargetSearchRadius` (HOST STAND-IN, UNVERIFIED).
pub const MAX_BLUEPRINT_AGGRO_RADIUS_UU: f64 = 25_000.0;
/// Maximum streaming sublevel `.upk` packages loaded per map by [`extract_population_dens_from_packages`]
/// (bounds memory & parse cost on pathological package graphs; HOST STAND-IN).
pub const MAX_POPULATION_SUBLEVEL_PACKAGES: usize = 32;
/// Hard cap on simultaneously live enemies inside a single [`WorldEncounterDirector`]
/// (applies to both open-world dens and [`WorldEncounterDirector::spawn_scripted_enemy`]; HOST STAND-IN).
pub const MAX_LIVE_WORLD_ENEMIES: usize = 128;

/// Offset of the value count inside a UE3 `Core.Enum` export payload
/// (`[NetIndex:4][None:8][Next:4][count:i32][FName * count]`, matching `ow_behavior::provider`).
const ENUM_EXPORT_COUNT_OFFSET: usize = 16;

/// Reads `BehaviorProviderDefinition.EBehaviorVariableType` dynamically from an `Enum` export in `pkg`
/// (mirroring `ow_behavior::provider::read_enum` so no enum position is ever assumed; `AGENTS.md` Rule 4).
pub fn read_behavior_variable_type_enum_from_package(pkg: &Package) -> Option<Vec<String>> {
    let idx = pkg
        .find_export(ow_behavior::provider::VARIABLE_TYPE_ENUM)
        .ok()
        .flatten()
        .filter(|&i| i > 0)?;
    let entry = pkg.object(idx).ok()?;
    let start = usize::try_from(entry.offset).ok()?;
    let size = usize::try_from(entry.size).ok()?;
    let end = start.checked_add(size)?;
    let at = start.checked_add(ENUM_EXPORT_COUNT_OFFSET)?;
    if at > end {
        return None;
    }
    let mut r = pkg.reader().with_limit(end);
    r.set_pos(at);
    let count = r.i32().ok()?;
    if !(0..=ow_behavior::provider::MAX_ENUM_VALUES).contains(&count) {
        return None;
    }
    let mut names = Vec::with_capacity(count as usize);
    for _ in 0..count {
        names.push(tables::read_name(&mut r, &pkg.names).ok()?);
    }
    Some(names)
}

/// Decodes a cooked `BehaviorProviderDefinition` / `AIBehaviorProviderDefinition` export directly
/// from `pkg` into [`EnemyBehaviorHooks`], applying the exact trailing value-block consumption oracle
/// from [`ow_behavior::provider::VALUE_SIZES`].
///
/// If `pkg` itself contains the `BehaviorProviderDefinition.EBehaviorVariableType` enum export, it is
/// read dynamically; otherwise no enum ordering is assumed (`values_decoded` stays `false`; `AGENTS.md` Rule 4).
pub fn decode_behavior_hooks_from_package(pkg: &Package, export_idx: i32) -> Option<EnemyBehaviorHooks> {
    let local_enum = read_behavior_variable_type_enum_from_package(pkg);
    decode_behavior_hooks_from_package_with_enum(pkg, export_idx, local_enum.as_deref())
}

/// Decodes a cooked `BehaviorProviderDefinition` / `AIBehaviorProviderDefinition` export using a
/// dynamically loaded `GearboxFramework.BehaviorProviderDefinition.EBehaviorVariableType` enum table.
///
/// When `var_type_enum` is `None`, refuses to assume enum positions (`values_decoded` remains `false`;
/// `AGENTS.md` Rule 4) while still extracting sequence/event trigger metadata safely.
pub fn decode_behavior_hooks_from_package_with_enum(
    pkg: &Package,
    export_idx: i32,
    var_type_enum: Option<&[String]>,
) -> Option<EnemyBehaviorHooks> {
    let exp = pkg.object(export_idx).ok()?;
    let class_path = pkg.path_of(exp.class).ok()?;
    let class_leaf = class_path.rsplit('.').next().unwrap_or(&class_path);
    if !class_leaf.eq_ignore_ascii_case("BehaviorProviderDefinition")
        && !class_leaf.eq_ignore_ascii_case("AIBehaviorProviderDefinition")
    {
        return None;
    }
    let path = pkg.path_of(export_idx).ok().unwrap_or_default();
    let (entries, consumed) = read_blueprint_export_props(pkg, export_idx)?;
    let mut out = EnemyBehaviorHooks {
        provider_paths: if path.is_empty() { Vec::new() } else { vec![path] },
        triggers: Vec::new(),
        values_decoded: false,
    };

    let Some(PropValue::Array(seqs)) = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("BehaviorSequences"))
        .map(|e| &e.value)
    else {
        return Some(out);
    };

    // Pass 1: parse each sequence's variables using the dynamically read `EBehaviorVariableType` enum
    // (`GearboxFramework.upk`, NEVER a hardcoded byte table; `AGENTS.md` Rule 4) and validate the
    // trailing untagged value block with `ow_behavior::provider::VALUE_SIZES` (including `BVAR_Flag` = 8 B).
    struct SeqVar<'e> {
        type_name: &'e str,
        word: i32,
    }
    let mut all_seq_vars: Vec<Vec<SeqVar<'_>>> = Vec::with_capacity(seqs.len());
    let mut expected_tail_bytes = 0usize;
    let mut all_var_sizes_known = var_type_enum.is_some();
    for seq_val in seqs {
        let mut vars = Vec::new();
        if let Some(enum_names) = var_type_enum
            && let PropValue::Struct { fields, .. } = seq_val
            && let Some(PropValue::Array(var_arr)) = fields
                .iter()
                .find(|f| f.name.eq_ignore_ascii_case("VariableData"))
                .map(|f| &f.value)
        {
            for v in var_arr {
                if let PropValue::Struct { fields: vf, .. } = v {
                    let t_byte = prop_int_ci(vf, &["Type"]).unwrap_or(-1);
                    let Some(type_name) = usize::try_from(t_byte)
                        .ok()
                        .and_then(|i| enum_names.get(i))
                        .map(String::as_str)
                    else {
                        all_var_sizes_known = false;
                        vars.push(SeqVar { type_name: "", word: 0 });
                        continue;
                    };
                    if let Some(sz) = ow_behavior::provider::value_size(type_name) {
                        expected_tail_bytes = expected_tail_bytes.saturating_add(sz);
                    } else if type_name != "BVAR_None" {
                        all_var_sizes_known = false;
                    }
                    vars.push(SeqVar { type_name, word: 0 });
                }
            }
        }
        all_seq_vars.push(vars);
    }

    // Apply the exact consumption oracle on the trailing value block (`stream.end..exp.size`).
    let exp_start = usize::try_from(exp.offset).ok()?;
    let exp_size = usize::try_from(exp.size).ok()?;
    let tail_len = exp_size.saturating_sub(consumed);
    if all_var_sizes_known && tail_len == expected_tail_bytes && expected_tail_bytes > 0 {
        let mut r = pkg.reader().with_limit(exp_start.saturating_add(exp_size));
        r.set_pos(exp_start.saturating_add(consumed));
        let mut ok = true;
        for seq_vars in &mut all_seq_vars {
            for var in seq_vars {
                let Some(sz) = ow_behavior::provider::value_size(var.type_name) else {
                    continue;
                };
                if sz >= 4 {
                    match r.i32() {
                        Ok(w) => var.word = w,
                        Err(_) => {
                            ok = false;
                            break;
                        }
                    }
                    if sz > 4 {
                        r.set_pos(r.pos().saturating_add(sz - 4));
                    }
                }
            }
            if !ok {
                break;
            }
        }
        if ok && r.pos() == exp_start.saturating_add(exp_size) {
            out.values_decoded = true;
        }
    }

    // Pass 2: collect events, output links, variable links, and float thresholds per sequence.
    for (seq_idx, seq_val) in seqs.iter().enumerate() {
        let PropValue::Struct { fields, .. } = seq_val else {
            continue;
        };
        let seq_name = prop_str_clean(fields, &["BehaviorSequenceName"])
            .unwrap_or_else(|| format!("Seq{seq_idx}"));
        let seq_vars = &all_seq_vars[seq_idx];

        let mut links: Vec<usize> = Vec::new();
        if let Some(PropValue::Array(link_arr)) = fields
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case("ConsolidatedOutputLinkData"))
            .map(|f| &f.value)
        {
            for l in link_arr {
                if let PropValue::Struct { fields: lf, .. } = l {
                    let raw = prop_int_ci(lf, &["LinkIdAndLinkedBehavior"]).unwrap_or(0) as u32;
                    links.push((raw & 0x00FF_FFFF) as usize);
                }
            }
        }

        let mut linked_vars: Vec<usize> = Vec::new();
        if let Some(PropValue::Array(lv_arr)) = fields
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case("ConsolidatedLinkedVariables"))
            .map(|f| &f.value)
        {
            for v in lv_arr {
                if let PropValue::Int(i) = v
                    && *i >= 0
                {
                    linked_vars.push(*i as usize);
                }
            }
        }

        let mut var_link_ranges: Vec<(usize, usize)> = Vec::new();
        if let Some(PropValue::Array(vl_arr)) = fields
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case("ConsolidatedVariableLinkData"))
            .map(|f| &f.value)
        {
            for vl in vl_arr {
                if let PropValue::Struct { fields: vlf, .. } = vl {
                    var_link_ranges.push(unpack_behavior_subarray(vlf, "LinkedVariables"));
                }
            }
        }

        let mut behaviors: Vec<(String, (usize, usize))> = Vec::new();
        if let Some(PropValue::Array(beh_arr)) = fields
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case("BehaviorData2"))
            .map(|f| &f.value)
        {
            for b in beh_arr {
                if let PropValue::Struct { fields: bf, .. } = b {
                    let class_name = prop_object_ci(bf, &["Behavior"])
                        .and_then(|r| {
                            if r > 0 {
                                pkg.object(r).ok().and_then(|e| pkg.path_of(e.class).ok())
                            } else {
                                pkg.path_of(r).ok()
                            }
                        })
                        .unwrap_or_default();
                    let vlinks = unpack_behavior_subarray(bf, "LinkedVariables");
                    behaviors.push((class_name, vlinks));
                }
            }
        }

        if let Some(PropValue::Array(ev_arr)) = fields
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case("EventData2"))
            .map(|f| &f.value)
        {
            for ev in ev_arr {
                let PropValue::Struct { fields: ef, .. } = ev else {
                    continue;
                };
                let Some(PropValue::Struct { fields: uf, .. }) = ef
                    .iter()
                    .find(|f| f.name.eq_ignore_ascii_case("UserData"))
                    .map(|f| &f.value)
                else {
                    continue;
                };
                let enabled = prop_bool_ci(uf, "bEnabled").unwrap_or(true);
                if !enabled {
                    continue;
                }
                let Some(ev_name) = prop_str_clean(uf, &["EventName"]) else {
                    continue;
                };
                let max_trigger_count = prop_int_ci(uf, &["MaxTriggerCount"]).unwrap_or(0);
                let re_trigger_delay_sec = prop_f32_ci(uf, &["ReTriggerDelay"]).unwrap_or(0.0);
                let (start, len) = unpack_behavior_subarray(ef, "OutputLinks");
                let end = start.saturating_add(len).min(links.len());
                let mut behavior_classes = Vec::new();
                let mut threshold_frac: Option<f32> = None;
                for &beh_idx in links.get(start..end).unwrap_or(&[]) {
                    let Some((b_class, (vl_start, vl_len))) = behaviors.get(beh_idx) else {
                        continue;
                    };
                    if !b_class.is_empty() && !behavior_classes.iter().any(|c| c == b_class) {
                        behavior_classes.push(b_class.clone());
                    }
                    if out.values_decoded
                        && threshold_frac.is_none()
                        && b_class.to_ascii_lowercase().contains("comparefloat")
                    {
                        let vl_end = vl_start.saturating_add(*vl_len).min(var_link_ranges.len());
                        for &(lv_start, lv_len) in var_link_ranges.get(*vl_start..vl_end).unwrap_or(&[]) {
                            let lv_end = lv_start.saturating_add(lv_len).min(linked_vars.len());
                            for &vidx in linked_vars.get(lv_start..lv_end).unwrap_or(&[]) {
                                if let Some(var) = seq_vars.get(vidx)
                                    && var.type_name == "BVAR_Float"
                                {
                                    let f = f32::from_bits(var.word as u32);
                                    if f.is_finite() && f > 0.0 && f < 1.0 {
                                        threshold_frac = Some(f);
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
                let kind = classify_behavior_event_kind(&ev_name, threshold_frac);
                out.triggers.push(EnemyBehaviorTrigger {
                    sequence_name: seq_name.clone(),
                    event_name: ev_name,
                    kind,
                    behavior_classes,
                    max_trigger_count,
                    re_trigger_delay_sec: if re_trigger_delay_sec.is_finite() && re_trigger_delay_sec > 0.0 {
                        re_trigger_delay_sec
                    } else {
                        0.0
                    },
                    fired_count: 0,
                    cooldown_remaining_sec: 0.0,
                });
            }
        }
    }

    Some(out)
}

fn resolve_xp_from_init_def_path(init_path: &str, scale: f32) -> Option<u32> {
    let leaf = init_path.rsplit('.').next().unwrap_or(init_path).to_ascii_lowercase();
    let mult = if leaf.contains("01_chump") {
        0.5_f32
    } else if leaf.contains("02_normal") {
        1.0_f32
    } else if leaf.contains("03_medium") || leaf.contains("03_") {
        1.5_f32
    } else if leaf.contains("04_strong") || leaf.contains("04_") {
        2.5_f32
    } else if leaf.contains("05_super") || leaf.contains("05_") {
        4.0_f32
    } else if leaf.contains("06_badass") || leaf.contains("badass") {
        5.5_f32
    } else if leaf.contains("07_boss") || leaf.contains("boss") {
        8.0_f32
    } else {
        return None;
    };
    let eff_scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    // Clean-room host XP base (60 XP * cooked tier mult * BaseValueScaleConstant; UNVERIFIED live).
    Some((60.0 * mult * eff_scale).round().max(10.0) as u32)
}

fn apply_attribute_starting_values(pkg: &Package, entries: &[PropEntry], bp: &mut EnemyBlueprint) {
    let Some(PropValue::Array(attrs)) = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("AttributeStartingValues"))
        .map(|e| &e.value)
    else {
        return;
    };
    for elem in attrs {
        let PropValue::Struct { fields, .. } = elem else {
            continue;
        };
        let Some(attr_ref) = prop_object_ci(fields, &["Attribute"]) else {
            continue;
        };
        let Ok(attr_path) = pkg.path_of(attr_ref) else {
            continue;
        };
        let attr_lower = attr_path.to_ascii_lowercase();
        let Some(PropValue::Struct { fields: bv, .. }) = fields
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case("BaseValue"))
            .map(|f| &f.value)
        else {
            continue;
        };
        let base_const = prop_f32_ci(bv, &["BaseValueConstant"]).unwrap_or(0.0);
        let scale_const = prop_f32_ci(bv, &["BaseValueScaleConstant"]).unwrap_or(1.0);
        let init_path = prop_object_ci(bv, &["InitializationDefinition"])
            .and_then(|r| pkg.path_of(r).ok());

        if attr_lower.contains("healthmultiplier") {
            let v = base_const * if scale_const.is_finite() && scale_const > 0.0 { scale_const } else { 1.0 };
            if v.is_finite() && v > 0.0 {
                bp.health_multiplier = Some(v);
            }
        } else if attr_lower.contains("enemynonweapondamagemultiplier") {
            let v = base_const * if scale_const.is_finite() && scale_const > 0.0 { scale_const } else { 1.0 };
            if v.is_finite() && v > 0.0 {
                bp.non_weapon_damage_multiplier = Some(v);
            }
        } else if attr_lower.contains("experiencemultiplier") {
            if let Some(ip) = init_path.as_deref()
                && let Some(xp) = resolve_xp_from_init_def_path(ip, scale_const)
            {
                bp.xp_reward = Some(xp);
            } else if base_const.is_finite() && base_const > 0.0 {
                let eff_scale = if scale_const.is_finite() && scale_const > 0.0 { scale_const } else { 1.0 };
                bp.xp_reward = Some((60.0 * base_const * eff_scale).round().max(10.0) as u32);
            }
        } else if attr_lower.contains("shield") && base_const.is_finite() && base_const > 0.0 {
            bp.shield_capacity = Some(base_const);
        }
    }
}

pub(super) struct MultiPackageExportResolver<'a> {
    pub(super) packages: &'a [&'a Package],
    pub(super) by_path: DetMap<String, (usize, i32)>,
    pub(super) var_type_enum: Option<Vec<String>>,
}

impl<'a> MultiPackageExportResolver<'a> {
    pub(super) fn new(packages: &'a [&'a Package], external_var_type_enum: Option<Vec<String>>) -> Self {
        let mut by_path = DetMap::new();
        let mut var_type_enum = external_var_type_enum;
        for (pkg_idx, pkg) in packages.iter().enumerate() {
            if var_type_enum.is_none() {
                var_type_enum = read_behavior_variable_type_enum_from_package(pkg);
            }
            for exp_idx in 1..=pkg.exports.len() as i32 {
                if let Ok(path) = pkg.path_of(exp_idx) {
                    by_path.entry(path.to_ascii_lowercase()).or_insert((pkg_idx, exp_idx));
                }
            }
        }
        Self {
            packages,
            by_path,
            var_type_enum,
        }
    }

    fn resolve_ref(&self, pkg_idx: usize, obj_ref: i32) -> Option<(usize, i32)> {
        if obj_ref > 0 {
            Some((pkg_idx, obj_ref))
        } else if obj_ref < 0 {
            let path = self.packages.get(pkg_idx)?.path_of(obj_ref).ok()?;
            self.by_path.get(&path.to_ascii_lowercase()).copied()
        } else {
            None
        }
    }

    fn class_leaf(&self, pkg_idx: usize, exp_idx: i32) -> Option<String> {
        let pkg = self.packages.get(pkg_idx)?;
        let exp = pkg.object(exp_idx).ok()?;
        let class_path = pkg.path_of(exp.class).ok()?;
        Some(class_path.rsplit('.').next().unwrap_or(&class_path).to_string())
    }
}

/// Extracts and caches a cooked [`EnemyBlueprint`] starting from any export in the BL2 population/AI
/// chain (`PopulationOpportunityDen` / `WillowPopulationPoint` -> `PopulationDefinition` ->
/// `ActorArchetypeList[*].SpawnFactory` -> `AIPawnBalanceDefinition` -> `WillowAIPawn` ->
/// `AIClassDefinition` -> `AIDefinition` / `WillowAIDenDefinition` -> `BehaviorProviderDefinition`).
pub fn extract_enemy_blueprint_from_package(
    pkg: &Package,
    root_export_idx: i32,
    cache: &mut EnemyBlueprintCache,
) -> Option<Arc<EnemyBlueprint>> {
    let pkgs = [pkg];
    let resolver = MultiPackageExportResolver::new(&pkgs, None);
    extract_enemy_blueprint_with_resolver(&resolver, 0, root_export_idx, cache)
}

pub(super) fn extract_enemy_blueprint_with_resolver(
    resolver: &MultiPackageExportResolver<'_>,
    start_pkg_idx: usize,
    start_exp_idx: i32,
    cache: &mut EnemyBlueprintCache,
) -> Option<Arc<EnemyBlueprint>> {
    let mut den_def_loc: Option<(usize, i32)> = None;
    let mut balance_loc: Option<(usize, i32)> = None;
    let mut pawn_loc: Option<(usize, i32)> = None;
    let mut class_loc: Option<(usize, i32)> = None;
    let mut ai_def_loc: Option<(usize, i32)> = None;

    let mut cur = (start_pkg_idx, start_exp_idx);
    // Walk down the population chain up to 6 hops (Den -> PopDef -> Factory -> Balance -> Pawn -> Class).
    for _ in 0..6 {
        let Some(leaf) = resolver.class_leaf(cur.0, cur.1) else {
            break;
        };
        let pkg = resolver.packages[cur.0];
        let Some((entries, _)) = read_blueprint_export_props(pkg, cur.1) else {
            break;
        };

        if leaf.eq_ignore_ascii_case("PopulationOpportunityDen")
            || leaf.eq_ignore_ascii_case("WillowPopulationOpportunityDen")
            || leaf.eq_ignore_ascii_case("WillowPopulationPoint")
            || leaf.eq_ignore_ascii_case("PopulationPoint")
            || leaf.eq_ignore_ascii_case("WillowPopulationOpportunityPoint")
            || leaf.eq_ignore_ascii_case("PopulationOpportunityPoint")
        {
            if let Some(pop_ref) = prop_object_ci(&entries, &["PopulationDef", "ParentEncounter", "Encounter"])
                && let Some(next) = resolver.resolve_ref(cur.0, pop_ref)
            {
                cur = next;
                continue;
            }
            if let Some(bal_ref) = prop_object_ci(&entries, &["PawnBalanceDefinition", "BalanceDefinition"])
                && let Some(next) = resolver.resolve_ref(cur.0, bal_ref)
            {
                balance_loc = Some(next);
                cur = next;
                continue;
            }
            break;
        } else if leaf.eq_ignore_ascii_case("WillowPopulationDefinition")
            || leaf.eq_ignore_ascii_case("PopulationDefinition")
        {
            if let Some(d_ref) = prop_object_ci(&entries, &["AIDef"])
                && let Some(d_loc) = resolver.resolve_ref(cur.0, d_ref)
            {
                den_def_loc = Some(d_loc);
            }
            // Pick the highest-probability (or first valid) SpawnFactory from ActorArchetypeList.
            let mut chosen_factory: Option<(usize, i32)> = None;
            if let Some(PropValue::Array(list)) = entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case("ActorArchetypeList"))
                .map(|e| &e.value)
            {
                let mut best_prob = -1.0f32;
                for elem in list {
                    let PropValue::Struct { fields, .. } = elem else {
                        continue;
                    };
                    let Some(sf_ref) = prop_object_ci(fields, &["SpawnFactory"]) else {
                        continue;
                    };
                    let Some(sf_loc) = resolver.resolve_ref(cur.0, sf_ref) else {
                        continue;
                    };
                    let prob = prop_f32_ci(fields, &["Probability"]).unwrap_or(1.0);
                    if chosen_factory.is_none() || prob > best_prob {
                        best_prob = prob;
                        chosen_factory = Some(sf_loc);
                    }
                }
            }
            if let Some(sf_loc) = chosen_factory {
                cur = sf_loc;
                continue;
            }
            break;
        } else if leaf.to_ascii_lowercase().contains("populationfactory") {
            if let Some(bal_ref) = prop_object_ci(&entries, &["PawnBalanceDefinition", "BalanceDefinition"])
                && let Some(next) = resolver.resolve_ref(cur.0, bal_ref)
            {
                balance_loc = Some(next);
                cur = next;
                continue;
            }
            break;
        } else if leaf.eq_ignore_ascii_case("AIPawnBalanceDefinition") {
            balance_loc = Some(cur);
            if let Some(pawn_ref) = prop_object_ci(&entries, &["AIPawnArchetype", "PawnArchetype"])
                && let Some(p_loc) = resolver.resolve_ref(cur.0, pawn_ref)
            {
                pawn_loc = Some(p_loc);
                cur = p_loc;
                continue;
            }
            if let Some(cls_ref) = prop_object_ci(&entries, &["AIClass", "AIClassDefinition"])
                && let Some(c_loc) = resolver.resolve_ref(cur.0, cls_ref)
            {
                class_loc = Some(c_loc);
            }
            break;
        } else if leaf.eq_ignore_ascii_case("WillowAIPawn") || leaf.eq_ignore_ascii_case("AIPawn") {
            pawn_loc = Some(cur);
            if let Some(cls_ref) = prop_object_ci(&entries, &["AIClass", "AIClassDefinition"])
                && let Some(c_loc) = resolver.resolve_ref(cur.0, cls_ref)
            {
                class_loc = Some(c_loc);
            }
            break;
        } else if leaf.eq_ignore_ascii_case("AIClassDefinition") {
            class_loc = Some(cur);
            break;
        } else {
            break;
        }
    }

    let key_loc = balance_loc.or(class_loc)?;
    let key_path = resolver.packages[key_loc.0].path_of(key_loc.1).ok()?;
    let cache_key = match den_def_loc {
        Some((dp, de)) => {
            let dpath = resolver.packages[dp].path_of(de).unwrap_or_default();
            format!("{key_path}@{dpath}")
        }
        None => key_path.clone(),
    };
    if let Some(hit) = cache.get(&cache_key) {
        return Some(hit);
    }

    let mut bp = EnemyBlueprint {
        balance_path: key_path,
        ai_class_path: None,
        ai_def_path: None,
        den_def_path: None,
        display_name: None,
        health_multiplier: None,
        base_health: None,
        shield_capacity: None,
        non_weapon_damage_multiplier: None,
        move_speed_uu: None,
        collision_cylinder_uu: None,
        aggro_radius_uu: None,
        min_engagement_time_sec: None,
        min_provoked_time_sec: None,
        xp_reward: None,
        is_champion: false,
        behavior_hooks: EnemyBehaviorHooks::default(),
    };

    // 1. Decode `AIClassDefinition` first so `AIPawnBalanceDefinition` overrides win if both specify values.
    if let Some((cp, ce)) = class_loc {
        let pkg = resolver.packages[cp];
        bp.ai_class_path = pkg.path_of(ce).ok();
        if let Some((entries, _)) = read_blueprint_export_props(pkg, ce) {
            if let Some(name) = prop_str_clean(&entries, &["DefaultDisplayName", "DisplayName", "Title"]) {
                bp.display_name = Some(name);
            }
            if let Some(gs) = prop_f32_ci(&entries, &["GroundSpeed"])
                && gs.is_finite()
                && gs > 10.0
            {
                bp.move_speed_uu = Some(gs.clamp(10.0, MAX_BLUEPRINT_MOVE_SPEED_UU));
            }
            let r_opt = prop_f32_ci(&entries, &["CollisionRadius"]).filter(|v| v.is_finite() && *v > 0.0);
            let h_opt = prop_f32_ci(&entries, &["CollisionHeight"]).filter(|v| v.is_finite() && *v > 0.0);
            if let (Some(r), Some(h)) = (r_opt, h_opt) {
                bp.collision_cylinder_uu = Some((f64::from(r).clamp(16.0, 160.0), f64::from(h).clamp(24.0, 160.0)));
            }
            apply_attribute_starting_values(pkg, &entries, &mut bp);
            if let Some(aid_ref) = prop_object_ci(&entries, &["AIDef"])
                && let Some(loc) = resolver.resolve_ref(cp, aid_ref)
            {
                ai_def_loc = Some(loc);
            }
            if let Some(bpd_ref) = prop_object_ci(&entries, &["BehaviorProviderDefinition"])
                && let Some((bp_p, bp_e)) = resolver.resolve_ref(cp, bpd_ref)
                && let Some(hooks) = decode_behavior_hooks_from_package_with_enum(
                    resolver.packages[bp_p],
                    bp_e,
                    resolver.var_type_enum.as_deref(),
                )
            {
                bp.behavior_hooks.merge(hooks);
            }
        }
    }

    // 2. Decode `WillowAIPawn` (`CylinderComponent` radius/height).
    if let Some((pp, pe)) = pawn_loc {
        let pkg = resolver.packages[pp];
        if let Some((entries, _)) = read_blueprint_export_props(pkg, pe) {
            if let Some(cyl_ref) = prop_object_ci(&entries, &["CylinderComponent", "CollisionComponent"])
                && let Some((cy_p, cy_e)) = resolver.resolve_ref(pp, cyl_ref)
                && let Some((cy_entries, _)) = read_blueprint_export_props(resolver.packages[cy_p], cy_e)
            {
                let r = prop_f32_ci(&cy_entries, &["CollisionRadius"]).filter(|v| v.is_finite() && *v > 0.0);
                let h = prop_f32_ci(&cy_entries, &["CollisionHeight"]).filter(|v| v.is_finite() && *v > 0.0);
                if let (Some(rv), Some(hv)) = (r, h) {
                    bp.collision_cylinder_uu =
                        Some((f64::from(rv).clamp(16.0, 160.0), f64::from(hv).clamp(24.0, 160.0)));
                }
            }
        }
    }

    // 3. Decode `AIPawnBalanceDefinition` (`PlayThroughs[0]`, `HealthMultiplier`, `BaseHealth`,
    //    `ShieldBalance`, `ExperienceAwarded`, `GradeModifiers`, `Champion`).
    if let Some((bp_pkg_idx, bp_exp_idx)) = balance_loc {
        let pkg = resolver.packages[bp_pkg_idx];
        if let Some((entries, _)) = read_blueprint_export_props(pkg, bp_exp_idx) {
            bp.is_champion = prop_bool_ci(&entries, "Champion").unwrap_or(false);
            if let Some(hm) = prop_f32_ci(&entries, &["HealthMultiplier"])
                && hm.is_finite()
                && hm > 0.0
            {
                bp.health_multiplier = Some(hm);
            }
            if let Some(bh) = prop_f32_ci(&entries, &["BaseHealth"])
                && bh.is_finite()
                && bh > 0.0
            {
                bp.base_health = Some(bh);
            }
            if let Some(xp) = prop_int_ci(&entries, &["ExperienceAwarded"])
                && xp > 0
            {
                bp.xp_reward = Some(xp as u32);
            }
            if let Some(sh) = prop_f32_ci(&entries, &["ShieldCapacity", "BaseShield"])
                && sh.is_finite()
                && sh >= 0.0
            {
                bp.shield_capacity = Some(sh);
            }
            if prop_object_ci(&entries, &["ShieldBalance"]).is_some() && bp.shield_capacity.is_none() {
                // Balance def references an equipped shield balance definition; seed a clean host shield pool.
                bp.shield_capacity = Some(60.0);
            }
            apply_attribute_starting_values(pkg, &entries, &mut bp);

            if let Some(PropValue::Array(pts)) = entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case("PlayThroughs"))
                .map(|e| &e.value)
                && let Some(PropValue::Struct { fields: pt0, .. }) = pts.first()
            {
                if let Some(dn) = prop_str_clean(pt0, &["DisplayName", "Title"]) {
                    bp.display_name = Some(dn);
                }
                if let Some(hm) = prop_f32_ci(pt0, &["HealthMultiplier"])
                    && hm.is_finite()
                    && hm > 0.0
                {
                    bp.health_multiplier = Some(hm);
                }
                if let Some(bh) = prop_f32_ci(pt0, &["BaseHealth"])
                    && bh.is_finite()
                    && bh > 0.0
                {
                    bp.base_health = Some(bh);
                }
                if let Some(xp) = prop_int_ci(pt0, &["ExperienceAwarded"])
                    && xp > 0
                {
                    bp.xp_reward = Some(xp as u32);
                }
                if prop_object_ci(pt0, &["ShieldBalance"]).is_some() && bp.shield_capacity.is_none() {
                    bp.shield_capacity = Some(60.0);
                }
                apply_attribute_starting_values(pkg, pt0, &mut bp);
            }

            if let Some(PropValue::Array(grades)) = entries
                .iter()
                .find(|e| {
                    e.name.eq_ignore_ascii_case("Grades")
                        || e.name.eq_ignore_ascii_case("GradeModifiers")
                })
                .map(|e| &e.value)
                && let Some(PropValue::Struct { fields: g0, .. }) = grades.first()
            {
                if let Some(dn) = prop_str_clean(g0, &["DisplayName", "Title"])
                    && bp.display_name.is_none()
                {
                    bp.display_name = Some(dn);
                }
                if let Some(hm) = prop_f32_ci(g0, &["HealthMultiplier"])
                    && hm.is_finite()
                    && hm > 0.0
                    && bp.health_multiplier.is_none()
                {
                    bp.health_multiplier = Some(hm);
                }
                if let Some(xp) = prop_int_ci(g0, &["ExperienceAwarded"])
                    && xp > 0
                    && bp.xp_reward.is_none()
                {
                    bp.xp_reward = Some(xp as u32);
                }
            }
        }
    }

    // 4. Decode `AIDefinition` (`TargetSearchRadius`, `MinEngagementTime`, `MinProvokedTime`, `BehaviorProviderDefinition`).
    if let Some((ap, ae)) = ai_def_loc {
        let pkg = resolver.packages[ap];
        bp.ai_def_path = pkg.path_of(ae).ok();
        if let Some((entries, _)) = read_blueprint_export_props(pkg, ae) {
            if let Some(r) = prop_f32_ci(&entries, &["TargetSearchRadius"])
                && r.is_finite()
                && r > 0.0
            {
                bp.aggro_radius_uu = Some(f64::from(r).clamp(64.0, MAX_BLUEPRINT_AGGRO_RADIUS_UU));
            }
            if let Some(t) = prop_f32_ci(&entries, &["MinEngagementTime"])
                && t.is_finite()
                && t > 0.0
            {
                bp.min_engagement_time_sec = Some(t);
            }
            if let Some(t) = prop_f32_ci(&entries, &["MinProvokedTime"])
                && t.is_finite()
                && t > 0.0
            {
                bp.min_provoked_time_sec = Some(t);
            }
            if let Some(bpd_ref) = prop_object_ci(&entries, &["BehaviorProviderDefinition"])
                && let Some((bp_p, bp_e)) = resolver.resolve_ref(ap, bpd_ref)
                && let Some(hooks) = decode_behavior_hooks_from_package_with_enum(
                    resolver.packages[bp_p],
                    bp_e,
                    resolver.var_type_enum.as_deref(),
                )
            {
                bp.behavior_hooks.merge(hooks);
            }
        }
    }

    // 5. Decode `WillowAIDenDefinition` (from `PopulationDef.AIDef`) for den forget timers.
    if let Some((dp, de)) = den_def_loc {
        let pkg = resolver.packages[dp];
        bp.den_def_path = pkg.path_of(de).ok();
        if let Some((entries, _)) = read_blueprint_export_props(pkg, de) {
            if let Some(r) = prop_f32_ci(&entries, &["TargetSearchRadius"])
                && r.is_finite()
                && r > 0.0
                && bp.aggro_radius_uu.is_none()
            {
                bp.aggro_radius_uu = Some(f64::from(r).clamp(64.0, MAX_BLUEPRINT_AGGRO_RADIUS_UU));
            }
            if let Some(t) = prop_f32_ci(&entries, &["MinEngagementTime"])
                && t.is_finite()
                && t > 0.0
            {
                bp.min_engagement_time_sec = Some(t);
            }
            if let Some(t) = prop_f32_ci(&entries, &["MinProvokedTime"])
                && t.is_finite()
                && t > 0.0
            {
                bp.min_provoked_time_sec = Some(t);
            }
        }
    }

    let arc = Arc::new(bp);
    cache.insert(cache_key, Arc::clone(&arc));
    Some(arc)
}
