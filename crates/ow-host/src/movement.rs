//! Player movement and collision (lane H4-MOVEMENT, decision 2026-11-16-52). The renderer-free code moved to
//! `ow_assets::movement` (lane LINK-2-HEADLESS-MOVER, decision 2026-11-19-66), so that `ow-package --slice-gate`
//! walks Sanctuary headless through the same mover the host uses. It is re-exported whole here, so every
//! `crate::movement::...` path in the host is unchanged.
//!
//! Host-side movement-to-camera-feel telemetry helpers (Wave E lane WE-8; AI-assisted (Antigravity / Gemini 4 Neon);
//! **UNVERIFIED** host tuning) live below the re-export so `camera.rs` and `play.rs` can consume landing impact speed
//! and knee-clearance dip limits cleanly without modifying `ow-assets`.

pub use ow_assets::movement::*;

use ow_core::num::{atan2_f64, sqrt_f64};

/// Minimum pre-landing downward speed (uu/s) that triggers camera landing dip telemetry
/// (aligned with WA-9's `120.0 uu/s` landing impact threshold; **UNVERIFIED** host tuning).
pub const CAMERA_LANDING_MIN_IMPACT_SPEED_UU_S: f32 = 120.0;

/// Maximum downward camera landing Z dip in uu (**UNVERIFIED** host feel bound).
pub const CAMERA_LANDING_MAX_DIP_UU: f32 = 14.0;

/// Fraction of total pawn cylinder height (`2 * half_height`) above the feet reserved as the
/// knee clearance floor (`0.35 * 160 = 56 uu` standing, `0.35 * 100 = 35 uu` crouched) so
/// landing dips never push the first-person eye below knees (**UNVERIFIED** host safety bound).
pub const CAMERA_KNEE_HEIGHT_FRACTION: f32 = 0.35;

// ---------------------------------------------------------------------------------------------------------------
// Wave 5B Lane P5-15: Real-Game & Cooked/Script Player Movement Ground-Truth Parity
// AI-assisted (Antigravity / Gemini 4 Neon). Every value below cites whether it is live-confirmed (`bl-sdk`),
// cooked/script-read from installed `WillowGame.upk` / `Startup.upk` / `Engine.upk` (still UNVERIFIED in the
// running game unless marked live-confirmed), or an UNVERIFIED host tuning guardrail.
// ---------------------------------------------------------------------------------------------------------------

/// Standing run speed in uu/s.
/// Live-read via `bl-sdk` on Maya (`COLLISION_WALKING_VERIFICATION.md`, `WAVE_DE_REALGAME_PARITY.md`) and
/// matches cooked `Default__CharacterClassDefinition` / `Default__WillowPawn.GroundSpeed` (`WillowGame.upk`).
pub const BL2_GROUND_SPEED_UU_S: f64 = 440.0;

/// Walk-key speed fraction (`132.0 uu/s` at `GroundSpeed = 440.0`).
/// Cooked `GD_Siren.Character.CharClass_Siren.WalkingPct` (`Startup.upk`, `NATIVE_PLAYER_MOVEMENT.md` sec 1;
/// UNVERIFIED in the running game).
pub const BL2_WALKING_PCT: f64 = 0.3;

/// Crouched movement speed fraction (`220.0 uu/s` at `GroundSpeed = 440.0`).
/// Live-read via `bl-sdk` (`WAVE_DE_REALGAME_PARITY.md` sec 3) and cooked `CharacterClassDefinition.CrouchedPct`.
pub const BL2_CROUCHED_PCT: f64 = 0.5;

/// Additive positive `MT_Scale` modifier on `D_Attributes.GameplayAttributes.FootSpeed` while sprinting.
/// Cooked `GD_PlayerShared.Sprint.SprintDefinition_Default.AttributeEffects` (`Startup.upk`; UNVERIFIED live).
pub const BL2_SPRINT_FOOT_SPEED_SCALE: f64 = 0.35;

/// Effective sprint ground speed multiplier (`1.0 + 0.35 = 1.35`, giving `594.0 uu/s` at `440.0` base).
/// Derived from cooked `SprintDefinition_Default` (`Startup.upk`; UNVERIFIED live).
pub const BL2_SPRINT_SPEED_MULTIPLIER: f64 = 1.35;

/// Minimum dot product between normalized `(strafe, forward)` input and `(0, 1)` required to enter/keep sprint
/// (45-degree half-cone around straight forward).
/// Script-read `WillowPlayerInput.PlayerInput` (`WillowGame.upk`; UNVERIFIED live).
pub const BL2_SPRINT_CONE_MIN_DOT: f64 = 0.7071;

/// Maximum falling elapsed duration (seconds) that still permits initiating a sprint (`PlayerFallDuration < 0.3`).
/// Script-read `WillowPlayerPawn.IsOnGroundOrShortFall` (`WillowGame.upk`; UNVERIFIED live).
pub const BL2_SPRINT_SHORT_FALL_MAX_SEC: f64 = 0.3;

/// Initial `PlayerFallDuration` stamped on jump launch (`0.5 s >= 0.3 s`), preventing sprint start mid-jump
/// while allowing an already-active sprint to continue through the jump.
/// Script-read `WillowPlayerPawn.DoJump` (`WillowGame.upk`, `NATIVE_PLAYER_MOVEMENT.md` sec 10 & 13; UNVERIFIED live).
pub const BL2_JUMP_FALL_DURATION_INIT_SEC: f64 = 0.5;

/// Sprint eye-height modifier (`EyeHeight / (1 - (-0.02))` while sprinting).
/// Cooked `Default__SprintDefinition.EyeHeightModifier` (`WillowGame.upk`; UNVERIFIED live).
pub const BL2_SPRINT_EYE_HEIGHT_MODIFIER: f64 = -0.02;

/// Sprint flexible FOV modifier (`0.35`, yielding ~89.2 deg HFOV at 70 deg 16:9 default).
/// Cooked `Default__SprintDefinition.FOVModifier` (`WillowGame.upk`; UNVERIFIED live).
pub const BL2_SPRINT_FOV_MODIFIER: f64 = 0.35;

/// Sprint walk-bob scalar (`0.01`).
/// Cooked `Default__SprintDefinition.BobScalar` (`WillowGame.upk`; UNVERIFIED live).
pub const BL2_SPRINT_BOB_SCALAR: f64 = 0.01;

/// Camera skid lurch location magnitude (uu) applied negatively on `EndSprint`.
/// Cooked `BodyClassDefinition.SkidCameraLurchMagnitude` + script `WillowPlayerController.EndSprint`
/// (`WillowGame.upk`; UNVERIFIED live).
pub const BL2_SPRINT_SKID_LURCH_MAGNITUDE_UU: f64 = 6.0;

/// Camera skid lurch speed constant (`Duration = 1 / (speed * 0.5) = 0.25 s`, `Falloff = speed * 2 = 16.0`).
/// Cooked `BodyClassDefinition.SkidCameraLurchSpeed` + script `WillowPlayerController.EndSprint`
/// (`WillowGame.upk`; UNVERIFIED live).
pub const BL2_SPRINT_SKID_LURCH_SPEED: f64 = 8.0;

/// Skid camera lurch duration in seconds (`1.0 / (8.0 * 0.5) = 0.25 s`).
/// Derived from script `WillowPlayerController.EndSprint` (`WillowGame.upk`; UNVERIFIED live).
pub const BL2_SPRINT_SKID_LURCH_DURATION_SEC: f64 = 0.25;

/// Skid camera lurch falloff rate (`8.0 * 2.0 = 16.0`).
/// Derived from script `WillowPlayerController.EndSprint` (`WillowGame.upk`; UNVERIFIED live).
pub const BL2_SPRINT_SKID_LURCH_FALLOFF: f64 = 16.0;

/// Vertical jump launch velocity (uu/s).
/// Live-read via `bl-sdk` on Maya (`COLLISION_WALKING_VERIFICATION.md`, `WAVE_DE_REALGAME_PARITY.md`) and
/// cooked `GD_Siren.Character.CharClass_Siren.JumpZ` (`Startup.upk`).
pub const BL2_JUMP_Z_UU_S: f64 = 630.0;

/// World gravity Z acceleration (uu/s^2).
/// Live-read (`COLLISION_WALKING_VERIFICATION.md`) and cooked `Default__WorldInfo.DefaultGravityZ` (`Engine.upk`).
pub const BL2_GRAVITY_Z_UU_S2: f64 = -500.0;

/// Player air control factor (`2048 * 0.11 = 225.28 uu/s^2` lateral air acceleration).
/// Live-read (`COLLISION_WALKING_VERIFICATION.md`) and cooked `GD_Globals.General.Globals.PlayerAirControl` (`Startup.upk`).
pub const BL2_AIR_CONTROL: f64 = 0.11;

/// Ground/air acceleration rate (uu/s^2).
/// Live-read (`COLLISION_WALKING_VERIFICATION.md`) and cooked `Default__Pawn.AccelRate` (`Engine.upk`).
pub const BL2_ACCEL_RATE_UU_S2: f64 = 2048.0;

/// Class flying/air speed default (uu/s).
/// Cooked `GD_Siren.Character.CharClass_Siren.AirSpeed` (`Startup.upk`; UNVERIFIED live).
pub const BL2_AIR_SPEED_UU_S: f64 = 500.0;

/// Maximum stair/curb climb height (uu).
/// Live-read (`COLLISION_WALKING_VERIFICATION.md`) and cooked `Default__Pawn.MaxStepHeight` (`Engine.upk`).
pub const BL2_MAX_STEP_HEIGHT_UU: f64 = 35.0;

/// Minimum surface normal Z considered walkable (`acos(0.7) ~ 45.57 deg`).
/// Live-read (`COLLISION_WALKING_VERIFICATION.md`) and cooked `Default__Pawn.WalkableFloorZ` (`Engine.upk`).
pub const BL2_WALKABLE_FLOOR_Z: f64 = 0.7;

/// Ledge check probe threshold (uu).
/// Cooked `Default__Pawn.LedgeCheckThreshold` (`Engine.upk`; UNVERIFIED live).
pub const BL2_LEDGE_CHECK_THRESHOLD_UU: f64 = 4.0;

/// Ground steering/braking friction.
/// Cooked `Default__PhysicsVolume.GroundFriction` (`Engine.upk`; UNVERIFIED live).
pub const BL2_GROUND_FRICTION: f64 = 8.0;

/// Airborne/fluid velocity drag per second.
/// Cooked `Default__PhysicsVolume.FluidFriction` (`Engine.upk`; UNVERIFIED live).
pub const BL2_FLUID_FRICTION: f64 = 0.3;

/// Steep-slope boost friction damping.
/// Cooked `Default__WillowPawn.SlopeBoostFriction` (`WillowGame.upk`; UNVERIFIED live).
pub const BL2_SLOPE_BOOST_FRICTION: f64 = 0.2;

/// Ladder climbing speed (uu/s).
/// Cooked `Default__Pawn.LadderSpeed` (`Engine.upk`; `bCanClimbLadders = true` on `Default__WillowPlayerPawn`; UNVERIFIED live).
pub const BL2_LADDER_SPEED_UU_S: f64 = 200.0;

/// Swimming speed (uu/s).
/// Cooked `Default__WillowPawn.WaterSpeed` (`WillowGame.upk`; UNVERIFIED live).
pub const BL2_WATER_SPEED_UU_S: f64 = 220.0;

/// Terminal fall velocity cap (uu/s).
/// Cooked `Default__PhysicsVolume.TerminalVelocity` (`Engine.upk`; UNVERIFIED live).
pub const BL2_TERMINAL_VELOCITY_UU_S: f64 = 4000.0;

/// Standing eye height above collision cylinder centre (uu).
/// Live-read on Maya (`COLLISION_WALKING_VERIFICATION.md`, `WAVE_DE_REALGAME_PARITY.md`) and cooked `Pawn_Siren.BaseEyeHeight`.
pub const BL2_BASE_EYE_HEIGHT_UU: f64 = 70.0;

/// Player class `MaxFallSpeed` threshold (uu/s) used for landing noise/impact classification.
/// Cooked `GD_Siren.Character.CharClass_Siren.MaxFallSpeed` (`Startup.upk`). Note: BL2 players take zero fall damage.
pub const BL2_PLAYER_MAX_FALL_SPEED_UU_S: f64 = 1500.0;

/// Minimum landing speed (uu/s) triggering heavy landing footstep impact and `DET_JumpLand` dialog.
/// Cooked `BodyClassDefinition.LandedMinVel` (`NATIVE_PLAYER_MOVEMENT.md` sec 1 & 14; UNVERIFIED live).
pub const BL2_LANDED_MIN_VEL_UU_S: f64 = 300.0;

/// Borderlands 2 players take zero fall damage (verified BL2 gameplay rule).
pub const BL2_PLAYER_FALL_DAMAGE_ENABLED: bool = false;

/// Fight For Your Life (FFYL) crawl movement speed in uu/s once `SwitchToSidearm` completes.
/// Cooked `GD_PlayerShared.injured.PlayerInjuredDefinition.InjuredMovementSpeed` (`Startup.upk`) applied directly
/// to `Pawn.GroundSpeed` in script `WillowPawn.injured.SwitchToSidearm` (`WillowGame.upk`; UNVERIFIED live).
pub const BL2_FFYL_CRAWL_SPEED_UU_S: f64 = 150.0;

/// FFYL crawl speed expressed as a fraction of Maya's `440.0 uu/s` standing speed (`150 / 440 ~ 0.3409`).
/// Derived from cooked `PlayerInjuredDefinition.InjuredMovementSpeed` / `GroundSpeed` (UNVERIFIED live).
pub const BL2_FFYL_CRAWL_SPEED_MULTIPLIER: f64 = BL2_FFYL_CRAWL_SPEED_UU_S / BL2_GROUND_SPEED_UU_S;

/// Negative `MT_Scale` modifier on `FootSpeed` during Aim Down Sights (ADS) for 37 of 40 weapon sights
/// (`1 / (1 - (-2.0)) = 1/3` speed -> `146.67 uu/s` at `440` base).
/// Live-confirmed (`WAVE_DE_REALGAME_PARITY.md` sec 2) and cooked `WeaponPartDefinition.ZoomExternalAttributeEffects` (`Startup.upk`).
pub const BL2_ADS_STANDARD_FOOT_SPEED_SCALE: f64 = -2.0;

/// Negative `MT_Scale` modifier on `FootSpeed` during ADS for iron-sight snipers (`Buffalo`, `Longbow`:
/// `1 / (1 - (-1.0)) = 0.5` speed -> `220.0 uu/s` at `440` base).
/// Live-confirmed (`WAVE_DE_REALGAME_PARITY.md` sec 2) and cooked `Startup.upk`.
pub const BL2_ADS_IRON_SNIPER_FOOT_SPEED_SCALE: f64 = -1.0;

/// Negative `MT_Scale` modifier on `FootSpeed` during ADS for heavy-zoom sniper scopes (`FremingtonsEdge`:
/// `1 / (1 - (-3.0)) = 0.25` speed -> `110.0 uu/s` at `440` base).
/// Live-confirmed (`WAVE_DE_REALGAME_PARITY.md` sec 2) and cooked `Startup.upk`.
pub const BL2_ADS_HEAVY_SCOPE_FOOT_SPEED_SCALE: f64 = -3.0;

/// Horizontal knockback exponential-style decay rate (1/s) for player impulse integration (HOST STAND-IN, UNVERIFIED).
pub const PLAYER_KNOCKBACK_DECAY_RATE: f64 = 6.0;

/// Horizontal knockback stop speed threshold (uu/s) below which knockback snaps to zero (HOST STAND-IN, UNVERIFIED).
pub const PLAYER_KNOCKBACK_STOP_SPEED_UU_S: f64 = 8.0;

/// Maximum horizontal player knockback velocity clamp (uu/s) (HOST STAND-IN guardrail, UNVERIFIED).
pub const PLAYER_MAX_KNOCKBACK_HORIZ_UU_S: f64 = 2400.0;

/// Maximum upward player knockback launch clamp (uu/s) (HOST STAND-IN guardrail, UNVERIFIED).
pub const PLAYER_MAX_KNOCKBACK_UP_UU_S: f64 = 1200.0;

/// Brief ledge-drop jump forgiveness ("coyote-time") window in seconds so stepping off stairs or
/// ledges (Liar's Berg, Flynt's ship, Sanctuary) still grants a crisp jump without allowing
/// mid-air double-jumps (**UNVERIFIED** host movement feel stand-in;
/// AI-assisted (Antigravity / Gemini 4 Neon Medium)).
pub const COYOTE_TIME_WINDOW_SEC: f64 = 0.12;

/// Pre-landing jump input buffer window in seconds so pressing jump slightly before touching the
/// ground queues a crisp jump on touchdown (**UNVERIFIED** host movement feel stand-in;
/// AI-assisted (Antigravity / Gemini 4 Neon Medium)).
pub const JUMP_BUFFER_WINDOW_SEC: f64 = 0.12;

/// Maximum per-step delta time (seconds) accepted by [`PlayerMovementController::step`] so frame
/// hitches never cause tunneling or runaway knockback integration (**UNVERIFIED** host safety bound).
pub const MAX_MOVEMENT_DT_SEC: f64 = 0.25;

/// Evaluates Borderlands 2's exact `MT_Scale` attribute stack multiplier:
/// `(1.0 + sum_positive_scale) / (1.0 - sum_negative_scale)` (`NATIVE_PLAYER_MOVEMENT.md` sec 2,
/// `ow_attr::stack`; positive values multiply by `1 + pos`, negative values divide by `1 + |neg|`).
/// Non-finite inputs are treated as `0.0`.
pub fn bl2_scale_multiplier(pos_scale_sum: f64, neg_scale_sum: f64) -> f64 {
    let pos = if pos_scale_sum.is_finite() && pos_scale_sum > 0.0 {
        pos_scale_sum
    } else {
        0.0
    };
    let neg = if neg_scale_sum.is_finite() && neg_scale_sum < 0.0 {
        neg_scale_sum
    } else {
        0.0
    };
    (1.0 + pos) / (1.0 - neg)
}

/// Cooked ADS weapon sight foot-speed modifier tier (`WeaponPartDefinition.ZoomExternalAttributeEffects`,
/// `Startup.upk`; live-confirmed in `WAVE_DE_REALGAME_PARITY.md` sec 2).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AdsSightMoveTier {
    /// 37/40 standard sights (`FootSpeed MT_Scale = -2.0` -> `1/3` speed).
    Standard,
    /// Iron-sight sniper variants (`Buffalo`, `Longbow`; `FootSpeed MT_Scale = -1.0` -> `1/2` speed).
    IronSniper,
    /// Heavy-zoom scope (`FremingtonsEdge`; `FootSpeed MT_Scale = -3.0` -> `1/4` speed).
    HeavyScope,
    /// Custom cooked `MT_Scale` modifier value (typically negative).
    CustomScale(f64),
}

impl Default for AdsSightMoveTier {
    fn default() -> Self {
        Self::Standard
    }
}

impl AdsSightMoveTier {
    /// Raw cooked `MT_Scale` value applied to `D_Attributes.GameplayAttributes.FootSpeed`.
    pub fn foot_speed_scale(self) -> f64 {
        match self {
            Self::Standard => BL2_ADS_STANDARD_FOOT_SPEED_SCALE,
            Self::IronSniper => BL2_ADS_IRON_SNIPER_FOOT_SPEED_SCALE,
            Self::HeavyScope => BL2_ADS_HEAVY_SCOPE_FOOT_SPEED_SCALE,
            Self::CustomScale(s) => {
                if s.is_finite() {
                    s
                } else {
                    BL2_ADS_STANDARD_FOOT_SPEED_SCALE
                }
            }
        }
    }

    /// Resulting multiplicative factor on `GroundSpeed` via [`bl2_scale_multiplier`].
    pub fn speed_multiplier(self) -> f64 {
        let s = self.foot_speed_scale();
        if s >= 0.0 {
            bl2_scale_multiplier(s, 0.0)
        } else {
            bl2_scale_multiplier(0.0, s)
        }
    }
}

/// Returns true iff `(forward, strafe)` lies inside `WillowPlayerInput.PlayerInput`'s 45-degree sprint
/// forward cone: `dot((0, 1), normalize((strafe, forward))) >= 0.7071` (`WillowGame.upk`; UNVERIFIED live).
pub fn input_allows_sprint(forward: f64, strafe: f64) -> bool {
    if !forward.is_finite() || !strafe.is_finite() || forward <= 0.0 {
        return false;
    }
    let len_sq = forward * forward + strafe * strafe;
    if !len_sq.is_finite() || len_sq <= 1e-12 {
        return false;
    }
    let dot_fwd = forward / sqrt_f64(len_sq);
    dot_fwd >= BL2_SPRINT_CONE_MIN_DOT
}

/// Player fall damage in Borderlands 2: always returns `0.0` (verified BL2 gameplay rule: players take zero
/// fall damage at every impact speed including terminal velocity `-4000 uu/s`).
pub fn compute_player_fall_damage(_landing_vz_uu_s: f32, _max_health: f32) -> f32 {
    0.0
}

/// Landing noise level (`1.0`, `0.5`, `0.2`, or `0.0`) matching script `Engine.Pawn.TakeFallingDamage`
/// (`Engine.upk`, `NATIVE_PLAYER_MOVEMENT.md` sec 14; UNVERIFIED live) while applying zero health damage.
pub fn landing_audio_noise_tier(landing_vz_uu_s: f64, jump_z: f64, max_fall_speed: f64) -> f32 {
    if !landing_vz_uu_s.is_finite()
        || !jump_z.is_finite()
        || !max_fall_speed.is_finite()
        || landing_vz_uu_s >= 0.0
    {
        return 0.0;
    }
    if landing_vz_uu_s < -0.5 * max_fall_speed {
        1.0
    } else if landing_vz_uu_s < -1.4 * jump_z {
        0.5
    } else if landing_vz_uu_s < -0.8 * jump_z {
        0.2
    } else {
        0.0
    }
}

/// Analytical jump apex prediction comparing vacuum kinematics (`JumpZ^2 / (2 * |g|)`) against the
/// `FluidFriction = 0.3` damped arc (`NATIVE_PLAYER_MOVEMENT.md` sec 8 & host table; UNVERIFIED live).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JumpApexSummary {
    pub vacuum_apex_uu: f64,
    pub vacuum_time_to_apex_sec: f64,
    pub vacuum_air_time_sec: f64,
}

/// Computes analytical vacuum jump apex and hang time for `(jump_z, gravity_z)` (`NATIVE_PLAYER_MOVEMENT.md` sec 8:
/// at `JumpZ = 630`, `GravityZ = -500`, apex is `396.9 uu`, time to apex `1.26 s`, total airtime `2.52 s`).
pub fn predict_vacuum_jump_apex(jump_z: f64, gravity_z: f64) -> JumpApexSummary {
    if !jump_z.is_finite() || jump_z <= 0.0 || !gravity_z.is_finite() || gravity_z >= 0.0 {
        return JumpApexSummary {
            vacuum_apex_uu: 0.0,
            vacuum_time_to_apex_sec: 0.0,
            vacuum_air_time_sec: 0.0,
        };
    }
    let g = -gravity_z;
    let time_to_apex = jump_z / g;
    let apex = (jump_z * jump_z) / (2.0 * g);
    JumpApexSummary {
        vacuum_apex_uu: apex,
        vacuum_time_to_apex_sec: time_to_apex,
        vacuum_air_time_sec: 2.0 * time_to_apex,
    }
}

/// Returns calibrated BL2 Maya [`MovementParams`] matching live-read `bl-sdk` properties
/// (`COLLISION_WALKING_VERIFICATION.md`, `WAVE_DE_REALGAME_PARITY.md`) and cooked `Startup.upk`/`Engine.upk` defaults.
pub fn bl2_maya_movement_params() -> MovementParams {
    MovementParams::maya()
}

/// High-level player locomotion posture/mode resolved each tick by [`PlayerMovementController`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerMovementMode {
    Standing,
    Walking,
    Crouching,
    Sprinting,
    AimingDownSights,
    /// Initial injured down-drop transition where `WillowPawn.injured.BeginState` zeroes `GroundSpeed = 0.0`.
    FightForYourLifeDrop,
    /// Active FFYL crawl after `SwitchToSidearm` sets `GroundSpeed = InjuredMovementSpeed` (`150.0 uu/s`).
    FightForYourLifeCrawl,
    /// Climbing a ladder volume at `LadderSpeed` (`200.0 uu/s`; disabled while injured per `CanGrabLadder`).
    Ladder,
    Dead,
}

/// Resolves exact BL2 effective ground speed (uu/s) across movement mode, crouch, ADS sight tier, and
/// attribute `MT_Scale` skill stacks (`NATIVE_PLAYER_MOVEMENT.md` sec 1–3, 11; `Startup.upk` / `WillowGame.upk`).
pub fn resolve_effective_ground_speed(
    base_ground_speed_uu_s: f64,
    mode: PlayerMovementMode,
    crouched: bool,
    ads_tier: AdsSightMoveTier,
    skill_pos_scale: f64,
    skill_neg_scale: f64,
) -> f64 {
    if !base_ground_speed_uu_s.is_finite() || base_ground_speed_uu_s <= 0.0 {
        return 0.0;
    }
    match mode {
        PlayerMovementMode::Dead | PlayerMovementMode::FightForYourLifeDrop => 0.0,
        PlayerMovementMode::FightForYourLifeCrawl => {
            // `WillowPawn.injured.SwitchToSidearm` writes `InjuredMovementSpeed = 150.0` into `GroundSpeed`.
            BL2_FFYL_CRAWL_SPEED_UU_S * bl2_scale_multiplier(skill_pos_scale, skill_neg_scale)
        }
        PlayerMovementMode::Ladder => BL2_LADDER_SPEED_UU_S,
        PlayerMovementMode::Sprinting => {
            let pos = (if skill_pos_scale.is_finite() && skill_pos_scale > 0.0 {
                skill_pos_scale
            } else {
                0.0
            }) + BL2_SPRINT_FOOT_SPEED_SCALE;
            base_ground_speed_uu_s * bl2_scale_multiplier(pos, skill_neg_scale)
        }
        PlayerMovementMode::AimingDownSights => {
            let ads_s = ads_tier.foot_speed_scale();
            let pos = (if skill_pos_scale.is_finite() && skill_pos_scale > 0.0 {
                skill_pos_scale
            } else {
                0.0
            }) + if ads_s > 0.0 { ads_s } else { 0.0 };
            let neg = (if skill_neg_scale.is_finite() && skill_neg_scale < 0.0 {
                skill_neg_scale
            } else {
                0.0
            }) + if ads_s < 0.0 { ads_s } else { 0.0 };
            let crouch_frac = if crouched { BL2_CROUCHED_PCT } else { 1.0 };
            base_ground_speed_uu_s * crouch_frac * bl2_scale_multiplier(pos, neg)
        }
        PlayerMovementMode::Crouching => {
            base_ground_speed_uu_s * BL2_CROUCHED_PCT * bl2_scale_multiplier(skill_pos_scale, skill_neg_scale)
        }
        PlayerMovementMode::Walking => {
            let frac = if crouched { BL2_CROUCHED_PCT } else { BL2_WALKING_PCT };
            base_ground_speed_uu_s * frac * bl2_scale_multiplier(skill_pos_scale, skill_neg_scale)
        }
        PlayerMovementMode::Standing => {
            let frac = if crouched { BL2_CROUCHED_PCT } else { 1.0 };
            base_ground_speed_uu_s * frac * bl2_scale_multiplier(skill_pos_scale, skill_neg_scale)
        }
    }
}

/// Reason an active sprint ended on the current tick (script-read `WillowPlayerPawn.CanContinueSprinting` and
/// `WillowPlayerController.PlayerWalking.ProcessMove`, `WillowGame.upk`; UNVERIFIED live).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SprintCancelReason {
    LeftForwardCone,
    Crouched,
    FiredWeapon,
    AimedDownSights,
    MeleeOrSharedAction,
    Injured,
    DeadOrDeleting,
    LadderOrExternalBlock,
}

/// Per-tick inputs to [`PlayerSprintState::step`] mirroring `WillowPlayerInput`, `WillowPlayerController`,
/// and `WillowPlayerPawn` (`WillowGame.upk`, `NATIVE_PLAYER_MOVEMENT.md` sec 10–11; UNVERIFIED live).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SprintStepInput {
    pub forward: f64,
    pub strafe: f64,
    /// Edge-triggered sprint press this tick (`WillowPlayerInput.SprintPressed`).
    pub sprint_pressed: bool,
    /// Edge-triggered sprint release this tick (`WillowPlayerInput.SprintReleased`).
    pub sprint_released: bool,
    /// True while sprint key is physically held (optional hold-to-sprint convenience; UNVERIFIED).
    pub sprint_held: bool,
    pub on_ground: bool,
    /// Seconds elapsed since leaving ground (`PlayerFallDuration`; jump initializes to `0.5 s`).
    pub fall_duration_sec: f64,
    /// True when crouch key/toggle (`bDuck`) is currently active.
    pub crouch_held: bool,
    /// True while main or off-hand weapon is actively firing (`Weapon.IsFiring()`).
    pub is_firing: bool,
    /// True while weapon is zoomed / ADS (`WillowWeapon.bZoomed()`).
    pub is_zoomed: bool,
    /// True when player uses toggle-zoom (`WillowPlayerController.bZoomToggle`), allowing sprint press to unzoom.
    pub zoom_toggle_active: bool,
    /// True while melee attack is in progress (`bPerformingMeleeAttack`).
    pub is_meleeing: bool,
    /// True while a shared weapon action is in progress (`bPerformingSharedWeaponAction`).
    pub shared_weapon_action: bool,
    /// True while reloading (`WillowWeapon` in `WeaponReloading`). Note: in BL2, reloading does NOT cancel or
    /// block sprint (`WillowPlayerPawn.CanSprint` / `CanContinueSprinting`, `WillowGame.upk`).
    pub is_reloading: bool,
    /// True while injured / in Fight For Your Life (`bIsInjured`).
    pub is_injured: bool,
    /// True when injured definition allows sprinting (`bCanSprintWhileInjured`; false in `PlayerInjuredDefinition`).
    pub can_sprint_while_injured: bool,
    pub is_dead: bool,
    pub on_ladder: bool,
    pub ignore_move_input: bool,
}

/// Result of stepping [`PlayerSprintState`] for one tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SprintStepOutcome {
    pub is_sprinting: bool,
    pub began_sprint: bool,
    pub ended_sprint: bool,
    pub cancel_reason: Option<SprintCancelReason>,
    /// True when sprint input requests clearing `bDuck` / crouch toggle (`WillowPlayerInput.PlayerInput`).
    pub cancel_crouch: bool,
    /// True when sprint press requests releasing a toggled ADS zoom (`CheckJumpOrDuck` calls `StopFire(1)`).
    pub release_zoom_toggle: bool,
    /// Active camera skid lurch remaining time (seconds, `0.25 s` on `EndSprint`).
    pub skid_lurch_remaining_sec: f64,
}

/// Deterministic BL2 player sprint state machine implementing `WillowPlayerInput`, `WillowPlayerController`,
/// and `WillowPlayerPawn` sprint entry, pending queue, jump continuation, and cancellation semantics
/// (`WillowGame.upk`, `NATIVE_PLAYER_MOVEMENT.md` sec 10–11; UNVERIFIED live).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PlayerSprintState {
    pub is_sprinting: bool,
    pub try_to_sprint: bool,
    pub wants_to_sprint: bool,
    pub skid_lurch_remaining_sec: f64,
}

impl PlayerSprintState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel_immediately(&mut self) {
        self.is_sprinting = false;
        self.try_to_sprint = false;
        self.wants_to_sprint = false;
        self.skid_lurch_remaining_sec = 0.0;
    }

    /// Evaluates `WillowPlayerPawn.IsOnGroundOrShortFall`: grounded or `fall_duration_sec < 0.3`.
    pub fn is_on_ground_or_short_fall(on_ground: bool, fall_duration_sec: f64) -> bool {
        on_ground || (fall_duration_sec.is_finite() && fall_duration_sec >= 0.0 && fall_duration_sec < BL2_SPRINT_SHORT_FALL_MAX_SEC)
    }

    /// Evaluates `WillowPlayerPawn.CanSprint` (note: `is_reloading` intentionally does NOT block sprint).
    pub fn can_sprint(input: &SprintStepInput) -> bool {
        !input.is_dead
            && !input.on_ladder
            && !input.ignore_move_input
            && (!input.is_injured || input.can_sprint_while_injured)
            && !input.is_meleeing
            && !input.is_firing
            && !input.is_zoomed
    }

    /// Evaluates `WillowPlayerPawn.CanContinueSprinting` (note: `is_reloading` intentionally does NOT cancel sprint).
    pub fn continue_cancel_reason(input: &SprintStepInput) -> Option<SprintCancelReason> {
        if input.is_dead {
            return Some(SprintCancelReason::DeadOrDeleting);
        }
        if input.on_ladder || input.ignore_move_input {
            return Some(SprintCancelReason::LadderOrExternalBlock);
        }
        if input.crouch_held {
            return Some(SprintCancelReason::Crouched);
        }
        if input.is_injured && !input.can_sprint_while_injured {
            return Some(SprintCancelReason::Injured);
        }
        if input.is_firing {
            return Some(SprintCancelReason::FiredWeapon);
        }
        if input.is_zoomed {
            return Some(SprintCancelReason::AimedDownSights);
        }
        if input.is_meleeing || input.shared_weapon_action {
            return Some(SprintCancelReason::MeleeOrSharedAction);
        }
        None
    }

    /// Steps the BL2 sprint state machine by `dt` seconds.
    pub fn step(&mut self, input: &SprintStepInput, dt: f64) -> SprintStepOutcome {
        let dt_safe = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
        if self.skid_lurch_remaining_sec > 0.0 {
            self.skid_lurch_remaining_sec = (self.skid_lurch_remaining_sec - dt_safe).max(0.0);
        }

        let allows_cone = input_allows_sprint(input.forward, input.strafe);
        let mut cancel_crouch = false;
        let mut release_zoom_toggle = false;
        let mut pressed_sprint = false;

        // 1. WillowPlayerInput.SprintPressed / SprintReleased / PlayerInput
        if input.sprint_released {
            self.try_to_sprint = false;
        }
        if input.sprint_pressed {
            if allows_cone {
                cancel_crouch = true;
                pressed_sprint = true;
            } else {
                self.try_to_sprint = true;
            }
        }
        if (self.try_to_sprint || input.sprint_held) && allows_cone && !self.is_sprinting {
            cancel_crouch = true;
            pressed_sprint = true;
            self.try_to_sprint = false;
        }

        // 2. WillowPlayerController.CheckJumpOrDuck
        let mut effective_input = *input;
        if cancel_crouch {
            effective_input.crouch_held = false;
        }
        if pressed_sprint && !effective_input.ignore_move_input {
            if effective_input.zoom_toggle_active && effective_input.is_zoomed {
                release_zoom_toggle = true;
                effective_input.is_zoomed = false;
            }
            self.wants_to_sprint = true;
        }

        // 3. WillowPlayerController.PlayerWalking.ProcessMove + WillowPlayerPawn.DoSprint
        let was_sprinting = self.is_sprinting;
        let mut cancel_reason = None;
        if self.is_sprinting {
            if !allows_cone {
                cancel_reason = Some(SprintCancelReason::LeftForwardCone);
            } else if let Some(reason) = Self::continue_cancel_reason(&effective_input) {
                cancel_reason = Some(reason);
            }
            if cancel_reason.is_some() {
                self.is_sprinting = false;
                self.wants_to_sprint = false;
                self.skid_lurch_remaining_sec = BL2_SPRINT_SKID_LURCH_DURATION_SEC;
            }
        } else if self.wants_to_sprint {
            if !allows_cone {
                self.wants_to_sprint = false;
            } else if Self::is_on_ground_or_short_fall(effective_input.on_ground, effective_input.fall_duration_sec)
                && Self::can_sprint(&effective_input)
            {
                self.is_sprinting = true;
                self.wants_to_sprint = false;
            }
        }

        SprintStepOutcome {
            is_sprinting: self.is_sprinting,
            began_sprint: !was_sprinting && self.is_sprinting,
            ended_sprint: was_sprinting && !self.is_sprinting,
            cancel_reason,
            cancel_crouch,
            release_zoom_toggle,
            skid_lurch_remaining_sec: self.skid_lurch_remaining_sec,
        }
    }
}

/// Complete per-tick input bundle for [`PlayerMovementController::step`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PlayerMovementInput {
    pub move_input: MoveInput,
    pub sprint_pressed: bool,
    pub sprint_released: bool,
    pub sprint_held: bool,
    pub crouch_requested: bool,
    pub walk_key_held: bool,
    pub is_firing: bool,
    pub is_zoomed: bool,
    pub zoom_toggle_active: bool,
    pub ads_tier: AdsSightMoveTier,
    pub is_meleeing: bool,
    pub shared_weapon_action: bool,
    pub is_reloading: bool,
    pub is_injured: bool,
    /// True during the initial injured drop animation (`GroundSpeed = 0.0`) before `SwitchToSidearm`.
    pub injured_drop_locked: bool,
    pub is_dead: bool,
    /// True while intersecting a climbable ladder volume (`bCanClimbLadders = true`).
    pub touching_ladder: bool,
    pub ignore_move_input: bool,
}

/// Per-tick movement report emitted by [`PlayerMovementController::step`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerMovementStepReport {
    pub mode: PlayerMovementMode,
    pub effective_ground_speed_uu_s: f64,
    pub tick_events: mover::TickEvents,
    pub sprint: SprintStepOutcome,
    pub telemetry: MovementCameraTelemetry,
    /// Always `0.0` in Borderlands 2 (verified zero fall damage rule).
    pub fall_damage_applied: f32,
    /// Script-verified `Engine.Pawn.TakeFallingDamage` landing noise tier (`0.0`, `0.2`, `0.5`, `1.0`).
    pub landing_noise_level: f32,
    pub sliding_steep_slope: bool,
    pub on_ladder: bool,
}

/// Deterministic BL2 player movement controller composing [`Mover`] with script-verified sprint rules,
/// cooked walk/sprint/crouch/ADS/FFYL/ladder speeds, zero fall damage, and swept knockback impulses
/// (Wave 5B lane P5-15; host-side integration layer over `ow_assets::movement::Mover`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerMovementController {
    pub mover: Mover,
    pub base_params: MovementParams,
    pub sprint: PlayerSprintState,
    pub mode: PlayerMovementMode,
    pub fall_duration_sec: f64,
    /// Remaining ledge-drop coyote-time jump window in seconds (**UNVERIFIED** host feel).
    pub coyote_time_remaining_sec: f64,
    /// Remaining pre-landing jump buffer window in seconds (**UNVERIFIED** host feel).
    pub jump_buffer_remaining_sec: f64,
    pub on_ladder: bool,
    pub knockback_velocity_uu_s: [f64; 3],
    pub skill_pos_scale: f64,
    pub skill_neg_scale: f64,
}

impl PlayerMovementController {
    /// Spawns a Maya movement controller at `location` facing `view`.
    pub fn spawn_maya(location: geom::V3, view: ow_core::units::Rotator) -> Self {
        let base_params = bl2_maya_movement_params();
        Self {
            mover: Mover::spawn(base_params, location, view),
            base_params,
            sprint: PlayerSprintState::new(),
            mode: PlayerMovementMode::Standing,
            fall_duration_sec: 0.0,
            coyote_time_remaining_sec: 0.0,
            jump_buffer_remaining_sec: 0.0,
            on_ladder: false,
            knockback_velocity_uu_s: [0.0; 3],
            skill_pos_scale: 0.0,
            skill_neg_scale: 0.0,
        }
    }

    /// Remaining ledge-drop coyote-time jump forgiveness window in seconds (**UNVERIFIED**).
    pub fn coyote_time_remaining_sec(&self) -> f64 {
        self.coyote_time_remaining_sec
    }

    /// Remaining pre-landing jump buffer window in seconds (**UNVERIFIED**).
    pub fn jump_buffer_remaining_sec(&self) -> f64 {
        self.jump_buffer_remaining_sec
    }

    fn sanitize_state(&mut self) {
        if !self.fall_duration_sec.is_finite() || self.fall_duration_sec < 0.0 {
            self.fall_duration_sec = 0.0;
        }
        if !self.coyote_time_remaining_sec.is_finite() || self.coyote_time_remaining_sec < 0.0 {
            self.coyote_time_remaining_sec = 0.0;
        } else {
            self.coyote_time_remaining_sec = self.coyote_time_remaining_sec.min(COYOTE_TIME_WINDOW_SEC);
        }
        if !self.jump_buffer_remaining_sec.is_finite() || self.jump_buffer_remaining_sec < 0.0 {
            self.jump_buffer_remaining_sec = 0.0;
        } else {
            self.jump_buffer_remaining_sec = self.jump_buffer_remaining_sec.min(JUMP_BUFFER_WINDOW_SEC);
        }
        for c in &mut self.knockback_velocity_uu_s {
            if !c.is_finite() {
                *c = 0.0;
            }
        }
        for c in &mut self.mover.velocity {
            if !c.is_finite() {
                *c = 0.0;
            }
        }
    }

    /// Sets passive skill `FootSpeed` `MT_Scale` modifier sums (e.g. Maya's Fleet `+0.50` -> `skill_pos_scale = 0.5`).
    pub fn set_skill_speed_scales(&mut self, pos_scale: f64, neg_scale: f64) {
        self.skill_pos_scale = if pos_scale.is_finite() && pos_scale > 0.0 {
            pos_scale
        } else {
            0.0
        };
        self.skill_neg_scale = if neg_scale.is_finite() && neg_scale < 0.0 {
            neg_scale
        } else {
            0.0
        };
    }

    /// Imparts a deterministic knockback velocity impulse `(vx, vy, vz)` (uu/s) onto the player
    /// (HOST STAND-IN integration, UNVERIFIED live). Rejects non-finite or near-zero impulses.
    pub fn apply_knockback_impulse(&mut self, impulse_uu_s: [f64; 3]) -> bool {
        if !impulse_uu_s.iter().all(|c| c.is_finite()) {
            return false;
        }
        let mag_sq = impulse_uu_s[0] * impulse_uu_s[0]
            + impulse_uu_s[1] * impulse_uu_s[1]
            + impulse_uu_s[2] * impulse_uu_s[2];
        if !mag_sq.is_finite() || mag_sq <= 1e-6 {
            return false;
        }
        self.sanitize_state();
        let mut vx = self.knockback_velocity_uu_s[0] + impulse_uu_s[0];
        let mut vy = self.knockback_velocity_uu_s[1] + impulse_uu_s[1];
        if !vx.is_finite() || !vy.is_finite() {
            return false;
        }
        let h_speed = sqrt_f64(vx * vx + vy * vy);
        if !h_speed.is_finite() {
            return false;
        }
        if h_speed > PLAYER_MAX_KNOCKBACK_HORIZ_UU_S {
            let s = PLAYER_MAX_KNOCKBACK_HORIZ_UU_S / h_speed;
            vx *= s;
            vy *= s;
        }
        if !vx.is_finite() || !vy.is_finite() {
            return false;
        }
        self.knockback_velocity_uu_s[0] = vx;
        self.knockback_velocity_uu_s[1] = vy;
        if impulse_uu_s[2] > 0.0 {
            let vz = (self.mover.velocity[2] + impulse_uu_s[2]).min(PLAYER_MAX_KNOCKBACK_UP_UU_S);
            self.mover.velocity[2] = vz;
            self.mover.physics = Physics::Falling;
            self.on_ladder = false;
            self.knockback_velocity_uu_s[2] = vz;
        }
        true
    }

    /// Imparts a radial outward knockback velocity impulse from `origin` with linear falloff over `radius_uu`
    /// (HOST STAND-IN, UNVERIFIED live).
    pub fn apply_radial_knockback_impulse(
        &mut self,
        origin: [f64; 3],
        radius_uu: f64,
        max_speed_uu_s: f64,
    ) -> bool {
        if !origin.iter().all(|c| c.is_finite())
            || !radius_uu.is_finite()
            || radius_uu <= 0.0
            || !max_speed_uu_s.is_finite()
            || max_speed_uu_s <= 0.0
        {
            return false;
        }
        let dx = self.mover.location[0] - origin[0];
        let dy = self.mover.location[1] - origin[1];
        let dz = self.mover.location[2] - origin[2];
        let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
        if !dist.is_finite() || dist >= radius_uu {
            return false;
        }
        let falloff = (1.0 - dist / radius_uu).clamp(0.0, 1.0);
        if falloff <= 1e-4 {
            return false;
        }
        let dxy = sqrt_f64(dx * dx + dy * dy);
        let (ux, uy) = if dxy.is_finite() && dxy > 1e-6 { (dx / dxy, dy / dxy) } else { (1.0, 0.0) };
        let horiz = max_speed_uu_s * falloff;
        let up = (horiz * 0.25).min(300.0);
        self.apply_knockback_impulse([ux * horiz, uy * horiz, up])
    }

    /// Advances player movement by `dt` seconds against `world`.
    pub fn step(
        &mut self,
        world: &CollisionWorld,
        input: &PlayerMovementInput,
        dt: f64,
    ) -> PlayerMovementStepReport {
        self.sanitize_state();
        if !dt.is_finite() || dt <= 0.0 {
            let empty_ev = mover::TickEvents::default();
            let tel = movement_camera_telemetry(&self.mover, &empty_ev, self.sprint.is_sprinting);
            return PlayerMovementStepReport {
                mode: self.mode,
                effective_ground_speed_uu_s: self.mover.params.ground_speed,
                tick_events: empty_ev,
                sprint: SprintStepOutcome {
                    is_sprinting: self.sprint.is_sprinting,
                    began_sprint: false,
                    ended_sprint: false,
                    cancel_reason: None,
                    cancel_crouch: false,
                    release_zoom_toggle: false,
                    skid_lurch_remaining_sec: self.sprint.skid_lurch_remaining_sec,
                },
                telemetry: tel,
                fall_damage_applied: 0.0,
                landing_noise_level: 0.0,
                sliding_steep_slope: self.mover.is_sliding_steep_slope(),
                on_ladder: self.on_ladder,
            };
        }
        let dt = dt.min(MAX_MOVEMENT_DT_SEC);

        // 1. Ladder attach/detach rules (`WillowPlayerPawn.CanGrabLadder` / `injured.BeginState`).
        if input.is_dead || input.is_injured || !input.touching_ladder {
            self.on_ladder = false;
        } else if input.touching_ladder && input.move_input.forward.is_finite() && input.move_input.forward.abs() > 0.05 {
            self.on_ladder = true;
        }

        // 2. Sprint state machine (reloading does NOT cancel sprint; firing/ADS/crouch/melee/injured do).
        let stuck_crouched_under_ceiling = self.mover.is_crouched() && !self.mover.has_stand_clearance(world);
        let sprint_in = SprintStepInput {
            forward: input.move_input.forward,
            strafe: input.move_input.strafe,
            sprint_pressed: input.sprint_pressed,
            sprint_released: input.sprint_released,
            sprint_held: input.sprint_held,
            on_ground: self.mover.physics == Physics::Walking && !self.on_ladder,
            fall_duration_sec: self.fall_duration_sec,
            crouch_held: input.crouch_requested || stuck_crouched_under_ceiling,
            is_firing: input.is_firing,
            is_zoomed: input.is_zoomed,
            zoom_toggle_active: input.zoom_toggle_active,
            is_meleeing: input.is_meleeing,
            shared_weapon_action: input.shared_weapon_action,
            is_reloading: input.is_reloading,
            is_injured: input.is_injured,
            can_sprint_while_injured: false,
            is_dead: input.is_dead,
            on_ladder: self.on_ladder,
            ignore_move_input: input.ignore_move_input || stuck_crouched_under_ceiling,
        };
        let sprint_out = self.sprint.step(&sprint_in, dt);
        let effective_zoomed = input.is_zoomed && !sprint_out.release_zoom_toggle && !input.is_reloading;
        let effective_crouch_req =
            !input.is_dead && !input.is_injured && !self.on_ladder && !sprint_out.cancel_crouch && input.crouch_requested;
        let will_be_crouched = if self.on_ladder {
            self.mover.is_crouched()
        } else if self.mover.is_crouched() {
            let wants_stand = !effective_crouch_req
                || sprint_out.is_sprinting
                || (input.move_input.jump && self.mover.physics == Physics::Walking);
            !(wants_stand && self.mover.has_stand_clearance(world))
        } else {
            effective_crouch_req && self.mover.physics == Physics::Walking
        };

        // 3. Determine active movement mode and cooked/script-calibrated speed.
        let mode = if input.is_dead {
            PlayerMovementMode::Dead
        } else if input.is_injured {
            if input.injured_drop_locked {
                PlayerMovementMode::FightForYourLifeDrop
            } else {
                PlayerMovementMode::FightForYourLifeCrawl
            }
        } else if self.on_ladder {
            PlayerMovementMode::Ladder
        } else if sprint_out.is_sprinting {
            PlayerMovementMode::Sprinting
        } else if effective_zoomed {
            PlayerMovementMode::AimingDownSights
        } else if will_be_crouched {
            PlayerMovementMode::Crouching
        } else if input.walk_key_held {
            PlayerMovementMode::Walking
        } else {
            PlayerMovementMode::Standing
        };
        self.mode = mode;

        // 4. Configure Mover ground_speed and speed_fraction without double-applying CROUCHED_PCT
        //    (Mover multiplies by CROUCHED_PCT internally when `mover.is_crouched()` is true).
        let effective_speed = resolve_effective_ground_speed(
            self.base_params.ground_speed,
            mode,
            will_be_crouched,
            input.ads_tier,
            self.skill_pos_scale,
            self.skill_neg_scale,
        );
        self.mover.params = self.base_params;
        if mode == PlayerMovementMode::Dead || mode == PlayerMovementMode::FightForYourLifeDrop {
            self.mover.params.ground_speed = 0.0;
            self.mover.params.speed_fraction = 0.0;
        } else if will_be_crouched {
            // Undo Mover's internal CROUCHED_PCT division so the final speed equals `effective_speed` exactly.
            self.mover.params.ground_speed = effective_speed / BL2_CROUCHED_PCT;
            self.mover.params.speed_fraction = 1.0;
        } else {
            self.mover.params.ground_speed = effective_speed;
            self.mover.params.speed_fraction = 1.0;
        }

        // 5. Step either ladder climb or standard Mover ground/air/crouch/slope physics.
        let mut tick_events = mover::TickEvents::default();
        if self.on_ladder {
            self.coyote_time_remaining_sec = 0.0;
            self.jump_buffer_remaining_sec = 0.0;
            if input.move_input.jump {
                // `Pawn.DoJump` on ladder: detach with Z velocity 0 and fall.
                self.on_ladder = false;
                self.mover.physics = Physics::Falling;
                self.mover.velocity = [0.0, 0.0, 0.0];
                tick_events.left_ground = true;
            } else {
                let climb_dir = if input.move_input.forward.is_finite() {
                    input.move_input.forward.clamp(-1.0, 1.0)
                } else {
                    0.0
                };
                let dz = climb_dir * BL2_LADDER_SPEED_UU_S * dt;
                let shape = self.mover.active_shape();
                let target = [self.mover.location[0], self.mover.location[1], self.mover.location[2] + dz];
                let hit = world.trace(&shape, self.mover.location, target);
                tick_events.start_solid |= hit.start_solid;
                if !hit.start_solid {
                    self.mover.location = hit.end;
                }
                self.mover.velocity = [0.0, 0.0, climb_dir * BL2_LADDER_SPEED_UU_S];
                self.fall_duration_sec = 0.0;
            }
        } else {
            let mut step_in = if input.ignore_move_input || input.is_dead || mode == PlayerMovementMode::FightForYourLifeDrop {
                MoveInput::default()
            } else {
                let mut m = input.move_input;
                m.forward = if m.forward.is_finite() { m.forward.clamp(-1.0, 1.0) } else { 0.0 };
                m.strafe = if m.strafe.is_finite() { m.strafe.clamp(-1.0, 1.0) } else { 0.0 };
                m
            };
            // Injured or dead players cannot jump (`WillowPlayerPawn` injured state).
            if input.is_injured || input.is_dead {
                step_in.jump = false;
                self.coyote_time_remaining_sec = 0.0;
                self.jump_buffer_remaining_sec = 0.0;
            }
            let was_walking = self.mover.physics == Physics::Walking;
            // Consume a buffered pre-landing jump on the first grounded tick (`UNVERIFIED` host feel).
            if was_walking && !self.mover.is_crouched() && self.jump_buffer_remaining_sec > 0.0 {
                step_in.jump = true;
                self.jump_buffer_remaining_sec = 0.0;
            }
            let jumped_now = was_walking && step_in.jump && !self.mover.is_crouched();
            // Coyote-time ledge-drop forgiveness (**UNVERIFIED** host movement feel):
            // grants a single crisp jump if the player stepped off a ledge within COYOTE_TIME_WINDOW_SEC.
            let coyote_jumped = !was_walking
                && self.mover.physics == Physics::Falling
                && self.coyote_time_remaining_sec > 0.0
                && step_in.jump
                && !self.mover.is_crouched();
            if coyote_jumped {
                self.mover.velocity[2] = self.base_params.jump_z;
                self.coyote_time_remaining_sec = 0.0;
                self.jump_buffer_remaining_sec = 0.0;
                self.fall_duration_sec = BL2_JUMP_FALL_DURATION_INIT_SEC;
                step_in.jump = false;
            } else if !was_walking
                && self.mover.physics == Physics::Falling
                && step_in.jump
                && !self.mover.is_crouched()
            {
                // Buffer a jump pressed slightly before landing (`UNVERIFIED` host feel).
                self.jump_buffer_remaining_sec = JUMP_BUFFER_WINDOW_SEC;
            }
            tick_events = self
                .mover
                .step_with_crouch(world, &step_in, effective_crouch_req, sprint_out.is_sprinting, dt);
            if coyote_jumped {
                tick_events.left_ground = true;
            }

            // Track `PlayerFallDuration` (`DoJump` stamps 0.5 s; ledge drop counts up from 0.0 s),
            // coyote-time window (refreshed on ground, cleared on jump, decayed while falling),
            // and jump-buffer decay.
            if self.mover.physics == Physics::Walking {
                self.fall_duration_sec = 0.0;
                self.coyote_time_remaining_sec = if input.is_injured || input.is_dead {
                    0.0
                } else {
                    COYOTE_TIME_WINDOW_SEC
                };
                if tick_events.landed.is_some() {
                    if self.mover.is_crouched() || input.is_injured || input.is_dead {
                        self.jump_buffer_remaining_sec = 0.0;
                    } else {
                        self.jump_buffer_remaining_sec = (self.jump_buffer_remaining_sec - dt).max(0.0);
                    }
                } else {
                    self.jump_buffer_remaining_sec = 0.0;
                }
            } else if jumped_now && tick_events.left_ground {
                self.fall_duration_sec = BL2_JUMP_FALL_DURATION_INIT_SEC;
                self.coyote_time_remaining_sec = 0.0;
                self.jump_buffer_remaining_sec = 0.0;
            } else if coyote_jumped {
                self.coyote_time_remaining_sec = 0.0;
                self.jump_buffer_remaining_sec = 0.0;
            } else {
                self.fall_duration_sec += dt;
                self.coyote_time_remaining_sec = (self.coyote_time_remaining_sec - dt).max(0.0);
                if !step_in.jump {
                    self.jump_buffer_remaining_sec = (self.jump_buffer_remaining_sec - dt).max(0.0);
                }
            }

            // Apply deterministic decaying horizontal knockback impulse with swept CollisionWorld wall sliding.
            self.integrate_horizontal_knockback(world, dt, &mut tick_events);
        }

        // 6. Steep-slope friction damping (`SlopeBoostFriction = 0.2`) keeps downhill slide smooth.
        let sliding_steep_slope = self.mover.is_sliding_steep_slope();
        if sliding_steep_slope {
            let damp = (1.0 - BL2_SLOPE_BOOST_FRICTION * dt).clamp(0.0, 1.0);
            self.mover.velocity[0] *= damp;
            self.mover.velocity[1] *= damp;
        }
        self.sanitize_state();

        // 7. Zero fall damage + landing noise & camera telemetry.
        let fall_damage_applied = tick_events
            .landed
            .map_or(0.0, |vz| compute_player_fall_damage(vz as f32, 100.0));
        let landing_noise_level = tick_events.landed.map_or(0.0, |vz| {
            landing_audio_noise_tier(vz, self.base_params.jump_z, BL2_PLAYER_MAX_FALL_SPEED_UU_S)
        });
        let telemetry = movement_camera_telemetry(&self.mover, &tick_events, self.sprint.is_sprinting);

        PlayerMovementStepReport {
            mode,
            effective_ground_speed_uu_s: effective_speed,
            tick_events,
            sprint: sprint_out,
            telemetry,
            fall_damage_applied,
            landing_noise_level,
            sliding_steep_slope,
            on_ladder: self.on_ladder,
        }
    }

    fn integrate_horizontal_knockback(
        &mut self,
        world: &CollisionWorld,
        dt: f64,
        events: &mut mover::TickEvents,
    ) {
        let kb_speed = sqrt_f64(
            self.knockback_velocity_uu_s[0] * self.knockback_velocity_uu_s[0]
                + self.knockback_velocity_uu_s[1] * self.knockback_velocity_uu_s[1],
        );
        if !kb_speed.is_finite() || kb_speed <= 1e-6 {
            self.knockback_velocity_uu_s = [0.0; 3];
            return;
        }
        let mut vx = self.knockback_velocity_uu_s[0];
        let mut vy = self.knockback_velocity_uu_s[1];
        let mut rem = dt;
        let mut disp = [0.0f64; 2];
        while rem > 1e-9 {
            let sub = rem.min(0.05);
            rem -= sub;
            disp[0] += vx * sub;
            disp[1] += vy * sub;
            let damp = (1.0 - PLAYER_KNOCKBACK_DECAY_RATE * sub).max(0.0);
            vx *= damp;
            vy *= damp;
        }
        let post = sqrt_f64(vx * vx + vy * vy);
        if !post.is_finite() || post < PLAYER_KNOCKBACK_STOP_SPEED_UU_S {
            vx = 0.0;
            vy = 0.0;
        }

        let shape = self.mover.active_shape();
        let mut pos = self.mover.location;
        let mut rem_xy = disp;
        let mut hit_wall = false;
        for _ in 0..2 {
            let len = sqrt_f64(rem_xy[0] * rem_xy[0] + rem_xy[1] * rem_xy[1]);
            if !len.is_finite() || len <= 1e-6 {
                break;
            }
            let target = [pos[0] + rem_xy[0], pos[1] + rem_xy[1], pos[2]];
            let hit = world.trace(&shape, pos, target);
            events.start_solid |= hit.start_solid;
            if hit.start_solid {
                hit_wall = true;
                break;
            }
            pos = hit.end;
            if !hit.blocked() {
                break;
            }
            hit_wall = true;
            let n_len = sqrt_f64(hit.normal[0] * hit.normal[0] + hit.normal[1] * hit.normal[1]);
            if !n_len.is_finite() || n_len <= 1e-6 || !hit.fraction.is_finite() {
                break;
            }
            let nx = hit.normal[0] / n_len;
            let ny = hit.normal[1] / n_len;
            let left_x = rem_xy[0] * (1.0 - hit.fraction).max(0.0);
            let left_y = rem_xy[1] * (1.0 - hit.fraction).max(0.0);
            let into = left_x * nx + left_y * ny;
            rem_xy = if into < 0.0 {
                [left_x - nx * into, left_y - ny * into]
            } else {
                [left_x, left_y]
            };
        }
        if pos.iter().all(|c| c.is_finite()) {
            self.mover.location = pos;
        }
        if hit_wall {
            vx *= 0.25;
            vy *= 0.25;
        }
        self.knockback_velocity_uu_s[0] = vx;
        self.knockback_velocity_uu_s[1] = vy;
        self.knockback_velocity_uu_s[2] = self.mover.velocity[2];
    }

    /// Heading yaw in degrees matching the active horizontal velocity direction, or `0.0` when stationary.
    pub fn velocity_heading_deg(&self) -> f64 {
        let vx = self.mover.velocity[0];
        let vy = self.mover.velocity[1];
        if !vx.is_finite() || !vy.is_finite() || (vx.abs() < 1e-6 && vy.abs() < 1e-6) {
            return 0.0;
        }
        atan2_f64(vy, vx) * (180.0 / std::f64::consts::PI)
    }
}

/// Per-tick movement telemetry consumed by first-person camera feel ([`crate::camera::CameraFeelState`])
/// (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovementCameraTelemetry {
    /// Positive downward pre-landing speed in uu/s on a landing tick (`>= 120.0`), else `0.0`.
    pub landing_impact_speed_uu_s: f32,
    /// Maximum safe downward camera Z dip in uu keeping the eye strictly above the pawn's knees.
    pub safe_max_landing_dip_uu: f32,
    /// Current smoothed eye height above the active collision cylinder centre in uu.
    pub eye_height_uu: f32,
    /// Active collision cylinder half-height in uu (`80.0` standing, `50.0` crouched for Maya).
    pub half_height_uu: f32,
    /// Planar horizontal ground/air speed in uu/s.
    pub horizontal_speed_uu_s: f32,
    /// True while [`Physics::Walking`].
    pub is_grounded: bool,
    /// True while crouched.
    pub is_crouched: bool,
    /// True while actively sprinting.
    pub is_sprinting: bool,
}

impl Default for MovementCameraTelemetry {
    fn default() -> Self {
        Self {
            landing_impact_speed_uu_s: 0.0,
            safe_max_landing_dip_uu: CAMERA_LANDING_MAX_DIP_UU,
            eye_height_uu: 70.0,
            half_height_uu: 80.0,
            horizontal_speed_uu_s: 0.0,
            is_grounded: true,
            is_crouched: false,
            is_sprinting: false,
        }
    }
}

/// Extracts positive pre-landing downward impact speed in uu/s from [`mover::TickEvents::landed`],
/// returning `0.0` for non-landing ticks, non-finite values, or gentle impacts below
/// [`CAMERA_LANDING_MIN_IMPACT_SPEED_UU_S`] (**UNVERIFIED** host stand-in).
pub fn landing_impact_speed_from_events(events: &mover::TickEvents) -> f32 {
    let Some(vz) = events.landed else {
        return 0.0;
    };
    if !vz.is_finite() || vz >= 0.0 {
        return 0.0;
    }
    let speed = (-vz) as f32;
    if speed.is_finite() && speed >= CAMERA_LANDING_MIN_IMPACT_SPEED_UU_S {
        speed
    } else {
        0.0
    }
}

/// Computes the maximum safe downward camera Z dip magnitude (uu, in `0.0..=CAMERA_LANDING_MAX_DIP_UU`)
/// so the player's eye (`half_height + eye_height - dip`) never clips below the pawn's knee height
/// (`2 * half_height * CAMERA_KNEE_HEIGHT_FRACTION` above feet; **UNVERIFIED** host safety clamp).
pub fn safe_landing_dip_limit_uu(eye_height_uu: f32, half_height_uu: f32) -> f32 {
    if !eye_height_uu.is_finite() || !half_height_uu.is_finite() || half_height_uu <= 0.0 {
        return 0.0;
    }
    let eye_above_feet = half_height_uu + eye_height_uu;
    let knee_above_feet = 2.0 * half_height_uu * CAMERA_KNEE_HEIGHT_FRACTION;
    let clearance = (eye_above_feet - knee_above_feet).max(0.0);
    clearance.min(CAMERA_LANDING_MAX_DIP_UU)
}

/// Computes [`safe_landing_dip_limit_uu`] for a live [`Mover`] using its active collision cylinder
/// and smoothed eye height (**UNVERIFIED** host safety clamp).
pub fn safe_landing_dip_limit_for_mover(mover: &Mover) -> f32 {
    safe_landing_dip_limit_uu(mover.eye_height(), mover.active_shape().half_height() as f32)
}

/// Builds a finite [`MovementCameraTelemetry`] snapshot from a [`Mover`], its latest
/// [`mover::TickEvents`], and the caller's sprint state (**UNVERIFIED** host stand-in).
pub fn movement_camera_telemetry(
    mover: &Mover,
    events: &mover::TickEvents,
    is_sprinting: bool,
) -> MovementCameraTelemetry {
    let eye_height_uu = if mover.eye_height().is_finite() {
        mover.eye_height()
    } else {
        0.0
    };
    let half_height_raw = mover.active_shape().half_height() as f32;
    let half_height_uu = if half_height_raw.is_finite() && half_height_raw > 0.0 {
        half_height_raw
    } else {
        0.0
    };
    let vx = mover.velocity[0];
    let vy = mover.velocity[1];
    let speed_sq = vx * vx + vy * vy;
    let horizontal_speed_uu_s = if speed_sq.is_finite() && speed_sq > 0.0 {
        sqrt_f64(speed_sq) as f32
    } else {
        0.0
    };
    MovementCameraTelemetry {
        landing_impact_speed_uu_s: landing_impact_speed_from_events(events),
        safe_max_landing_dip_uu: safe_landing_dip_limit_uu(eye_height_uu, half_height_uu),
        eye_height_uu,
        half_height_uu,
        horizontal_speed_uu_s,
        is_grounded: mover.physics == Physics::Walking,
        is_crouched: mover.is_crouched(),
        is_sprinting,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ow_core::units::Rotator;

    fn box_brush(lo: geom::V3, hi: geom::V3) -> Brush {
        let mut pts = Vec::with_capacity(8);
        for i in 0..8 {
            pts.push([
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ]);
        }
        Brush::from_hull(&pts, &[], 0).expect("synthetic brush")
    }

    #[test]
    fn landing_impact_speed_filters_threshold_and_non_finite_values() {
        assert_eq!(landing_impact_speed_from_events(&mover::TickEvents::default()), 0.0);

        let mut ev = mover::TickEvents::default();
        ev.landed = Some(-119.5);
        assert_eq!(landing_impact_speed_from_events(&ev), 0.0);

        ev.landed = Some(-120.0);
        assert_eq!(landing_impact_speed_from_events(&ev), 120.0);

        ev.landed = Some(-630.0);
        assert!((landing_impact_speed_from_events(&ev) - 630.0).abs() < 1e-4);

        for bad in [0.0, 250.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            ev.landed = Some(bad);
            assert_eq!(landing_impact_speed_from_events(&ev), 0.0, "bad={bad:?}");
        }
    }

    #[test]
    fn safe_landing_dip_limit_clamps_above_knees_and_handles_invalid_inputs() {
        // Standing Maya (eye 70 above centre, half-height 80 -> 150 above feet, knees at 56): full 14 uu allowed.
        assert_eq!(safe_landing_dip_limit_uu(70.0, 80.0), CAMERA_LANDING_MAX_DIP_UU);
        // Crouched Maya (eye 40 above centre, half-height 50 -> 90 above feet, knees at 35): full 14 uu allowed.
        assert_eq!(safe_landing_dip_limit_uu(40.0, 50.0), CAMERA_LANDING_MAX_DIP_UU);

        // Eye temporarily dipped near knees (eye -18, half-height 80 -> 62 above feet, knees at 56 -> 6 uu room).
        let tight = safe_landing_dip_limit_uu(-18.0, 80.0);
        assert!((tight - 6.0).abs() < 1e-4, "tight={tight:?}");
        assert!(80.0 + (-18.0) - tight >= 2.0 * 80.0 * CAMERA_KNEE_HEIGHT_FRACTION - 1e-4);

        // Already at or below knee floor -> zero dip allowed.
        assert_eq!(safe_landing_dip_limit_uu(-24.0, 80.0), 0.0);
        assert_eq!(safe_landing_dip_limit_uu(-40.0, 80.0), 0.0);

        // Non-finite or non-positive half-height safely yields 0.0.
        assert_eq!(safe_landing_dip_limit_uu(f32::NAN, 80.0), 0.0);
        assert_eq!(safe_landing_dip_limit_uu(70.0, f32::NAN), 0.0);
        assert_eq!(safe_landing_dip_limit_uu(70.0, 0.0), 0.0);
        assert_eq!(safe_landing_dip_limit_uu(70.0, -10.0), 0.0);
    }

    #[test]
    fn movement_camera_telemetry_reports_mover_jump_landing_impact() {
        let floor = box_brush([-2000.0, -2000.0, -100.0], [2000.0, 2000.0, 0.0]);
        let world = CollisionWorld::new(vec![floor]);
        let dt = 1.0 / 60.0;
        let mut m = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 90.0], Rotator::default());
        for _ in 0..60 {
            m.tick(&world, &MoveInput::default(), dt);
        }
        assert_eq!(m.physics, Physics::Walking);

        // Jump straight up, then step until landing.
        let jump_ev = m.tick(&world, &MoveInput::new(0.0, 0.0, true, 0, 0), dt);
        assert!(jump_ev.left_ground);
        assert_eq!(landing_impact_speed_from_events(&jump_ev), 0.0);

        let mut peak_landing = 0.0_f32;
        let mut landing_ticks = 0usize;
        for _ in 0..240 {
            let ev = m.tick(&world, &MoveInput::default(), dt);
            let tel = movement_camera_telemetry(&m, &ev, false);
            assert!(tel.safe_max_landing_dip_uu > 0.0 && tel.safe_max_landing_dip_uu <= CAMERA_LANDING_MAX_DIP_UU);
            if tel.landing_impact_speed_uu_s > 0.0 {
                peak_landing = peak_landing.max(tel.landing_impact_speed_uu_s);
                landing_ticks += 1;
            }
        }
        assert_eq!(landing_ticks, 1, "jump should emit landing impact exactly once");
        assert!(
            peak_landing > 400.0 && peak_landing < 800.0,
            "Maya JumpZ=630 landing speed expected ~500..650 uu/s, got {peak_landing:?}"
        );
    }

    fn steep_wedge(x0: f64, run: f64, rise: f64) -> Brush {
        let points = [
            [x0, -800.0, 0.0],
            [x0, 800.0, 0.0],
            [x0 + run, -800.0, 0.0],
            [x0 + run, 800.0, 0.0],
            [x0 + run, -800.0, rise],
            [x0 + run, 800.0, rise],
        ];
        Brush::from_hull(&points, &[], 1).expect("synthetic wedge")
    }

    fn settled_controller(world: &CollisionWorld, x: f64, y: f64) -> PlayerMovementController {
        let mut ctrl = PlayerMovementController::spawn_maya([x, y, 90.0], Rotator::default());
        let dt = 1.0 / 60.0;
        for _ in 0..60 {
            ctrl.step(world, &PlayerMovementInput::default(), dt);
        }
        assert_eq!(ctrl.mover.physics, Physics::Walking);
        ctrl
    }

    #[test]
    fn bl2_ground_truth_speeds_stand_walk_crouch_sprint_ads_ffyl_and_skills() {
        // Exact cooked / live-read constants.
        assert_eq!(BL2_GROUND_SPEED_UU_S, 440.0);
        assert_eq!(BL2_WALKING_PCT, 0.3);
        assert_eq!(BL2_CROUCHED_PCT, 0.5);
        assert_eq!(BL2_SPRINT_SPEED_MULTIPLIER, 1.35);
        assert_eq!(BL2_FFYL_CRAWL_SPEED_UU_S, 150.0);
        assert_eq!(BL2_LADDER_SPEED_UU_S, 200.0);
        assert!(!BL2_PLAYER_FALL_DAMAGE_ENABLED);

        // Stand: 440, Walk: 132, Crouch: 220, Sprint: 594.
        assert!((resolve_effective_ground_speed(440.0, PlayerMovementMode::Standing, false, AdsSightMoveTier::Standard, 0.0, 0.0) - 440.0).abs() < 1e-6);
        assert!((resolve_effective_ground_speed(440.0, PlayerMovementMode::Walking, false, AdsSightMoveTier::Standard, 0.0, 0.0) - 132.0).abs() < 1e-6);
        assert!((resolve_effective_ground_speed(440.0, PlayerMovementMode::Crouching, true, AdsSightMoveTier::Standard, 0.0, 0.0) - 220.0).abs() < 1e-6);
        assert!((resolve_effective_ground_speed(440.0, PlayerMovementMode::Sprinting, false, AdsSightMoveTier::Standard, 0.0, 0.0) - 594.0).abs() < 1e-6);

        // Cooked ADS tiers (Startup.upk WeaponPartDefinition.ZoomExternalAttributeEffects, MT_Scale):
        // Standard (-2.0 -> 1/3), IronSniper (-1.0 -> 1/2), HeavyScope (-3.0 -> 1/4).
        let ads_std = resolve_effective_ground_speed(440.0, PlayerMovementMode::AimingDownSights, false, AdsSightMoveTier::Standard, 0.0, 0.0);
        assert!((ads_std - (440.0 / 3.0)).abs() < 1e-6, "ads_std={ads_std:?}");
        let ads_iron = resolve_effective_ground_speed(440.0, PlayerMovementMode::AimingDownSights, false, AdsSightMoveTier::IronSniper, 0.0, 0.0);
        assert!((ads_iron - 220.0).abs() < 1e-6, "ads_iron={ads_iron:?}");
        let ads_heavy = resolve_effective_ground_speed(440.0, PlayerMovementMode::AimingDownSights, false, AdsSightMoveTier::HeavyScope, 0.0, 0.0);
        assert!((ads_heavy - 110.0).abs() < 1e-6, "ads_heavy={ads_heavy:?}");

        // FFYL drop = 0.0, FFYL crawl = 150.0 (PlayerInjuredDefinition.InjuredMovementSpeed).
        assert_eq!(resolve_effective_ground_speed(440.0, PlayerMovementMode::FightForYourLifeDrop, false, AdsSightMoveTier::Standard, 0.0, 0.0), 0.0);
        assert!((resolve_effective_ground_speed(440.0, PlayerMovementMode::FightForYourLifeCrawl, false, AdsSightMoveTier::Standard, 0.0, 0.0) - 150.0).abs() < 1e-6);
        assert_eq!(resolve_effective_ground_speed(440.0, PlayerMovementMode::Dead, false, AdsSightMoveTier::Standard, 0.0, 0.0), 0.0);

        // Exact MT_Scale stacking: Fleet (+0.50) + Sprint (+0.35) = 1.85x -> 814.0 uu/s.
        let fleet_sprint = resolve_effective_ground_speed(440.0, PlayerMovementMode::Sprinting, false, AdsSightMoveTier::Standard, 0.50, 0.0);
        assert!((fleet_sprint - 814.0).abs() < 1e-6, "fleet_sprint={fleet_sprint:?}");
        // Fleet (+0.50) + Standard ADS (-2.0) = (1 + 0.5) / (1 - (-2)) = 1.5 / 3.0 = 0.5 -> 220.0 uu/s.
        let fleet_ads = resolve_effective_ground_speed(440.0, PlayerMovementMode::AimingDownSights, false, AdsSightMoveTier::Standard, 0.50, 0.0);
        assert!((fleet_ads - 220.0).abs() < 1e-6, "fleet_ads={fleet_ads:?}");

        // Live controller velocity matches all modes on flat ground.
        let floor = box_brush([-5000.0, -5000.0, -100.0], [5000.0, 5000.0, 0.0]);
        let world = CollisionWorld::new(vec![floor]);
        let dt = 1.0 / 60.0;
        let mut ctrl = settled_controller(&world, 0.0, 0.0);

        // 1. Standing run -> 440 uu/s.
        let mut inp = PlayerMovementInput { move_input: MoveInput::new(1.0, 0.0, false, 0, 0), ..Default::default() };
        for _ in 0..60 {
            ctrl.step(&world, &inp, dt);
        }
        assert!((ctrl.mover.velocity[0] - 440.0).abs() < 1e-3, "run vx={:?}", ctrl.mover.velocity[0]);

        // 2. Sprint -> 594 uu/s.
        inp.sprint_pressed = true;
        ctrl.step(&world, &inp, dt);
        inp.sprint_pressed = false;
        for _ in 0..60 {
            ctrl.step(&world, &inp, dt);
        }
        assert_eq!(ctrl.mode, PlayerMovementMode::Sprinting);
        assert!((ctrl.mover.velocity[0] - 594.0).abs() < 1e-3, "sprint vx={:?}", ctrl.mover.velocity[0]);

        // 3. ADS cancels sprint and slows to 440 / 3 = 146.67 uu/s.
        inp.is_zoomed = true;
        for _ in 0..60 {
            ctrl.step(&world, &inp, dt);
        }
        assert_eq!(ctrl.mode, PlayerMovementMode::AimingDownSights);
        assert!(!ctrl.sprint.is_sprinting);
        assert!((ctrl.mover.velocity[0] - (440.0 / 3.0)).abs() < 1e-2, "ads vx={:?}", ctrl.mover.velocity[0]);

        // 4. FFYL drop locks movement (0 uu/s), then FFYL crawl runs at 150 uu/s.
        inp.is_zoomed = false;
        inp.is_injured = true;
        inp.injured_drop_locked = true;
        for _ in 0..30 {
            ctrl.step(&world, &inp, dt);
        }
        assert_eq!(ctrl.mode, PlayerMovementMode::FightForYourLifeDrop);
        assert!(ctrl.mover.velocity[0].abs() < 1e-3, "ffyl drop vx={:?}", ctrl.mover.velocity[0]);

        inp.injured_drop_locked = false;
        for _ in 0..60 {
            ctrl.step(&world, &inp, dt);
        }
        assert_eq!(ctrl.mode, PlayerMovementMode::FightForYourLifeCrawl);
        assert!((ctrl.mover.velocity[0] - 150.0).abs() < 1e-3, "ffyl crawl vx={:?}", ctrl.mover.velocity[0]);
    }

    #[test]
    fn sprint_state_machine_cone_cancels_reload_preservation_and_jump_rules() {
        // 1. 45-degree cone check (`dot >= 0.7071`).
        assert!(input_allows_sprint(1.0, 0.0));
        assert!(input_allows_sprint(1.0, 1.0));   // 45 deg -> 0.70710678 >= 0.7071
        assert!(input_allows_sprint(1.0, -1.0));  // -45 deg
        assert!(!input_allows_sprint(0.0, 0.0));  // stationary
        assert!(!input_allows_sprint(0.0, 1.0));  // pure strafe
        assert!(!input_allows_sprint(-1.0, 0.0)); // backward
        assert!(!input_allows_sprint(0.5, 1.0));  // ~63.4 deg off forward
        assert!(!input_allows_sprint(f64::NAN, 0.0));

        // 2. Queued press while stationary begins sprint when forward input arrives.
        let mut s = PlayerSprintState::new();
        let out0 = s.step(&SprintStepInput { sprint_pressed: true, on_ground: true, ..Default::default() }, 0.016);
        assert!(!out0.is_sprinting);
        assert!(s.try_to_sprint);
        let out1 = s.step(&SprintStepInput { forward: 1.0, on_ground: true, ..Default::default() }, 0.016);
        assert!(out1.is_sprinting && out1.began_sprint);

        // 3. Reloading does NOT cancel sprint (WillowPlayerPawn.CanContinueSprinting).
        let out_reload = s.step(&SprintStepInput { forward: 1.0, on_ground: true, is_reloading: true, ..Default::default() }, 0.016);
        assert!(out_reload.is_sprinting && !out_reload.ended_sprint);

        // 4. Active sprint continues across a jump (fall_duration = 0.5 >= 0.3), while new sprint cannot start mid-jump.
        let out_air = s.step(&SprintStepInput { forward: 1.0, on_ground: false, fall_duration_sec: 0.5, ..Default::default() }, 0.016);
        assert!(out_air.is_sprinting);

        // 5. Firing cancels sprint and triggers skid camera lurch (0.25 s).
        let out_fire = s.step(&SprintStepInput { forward: 1.0, on_ground: true, is_firing: true, ..Default::default() }, 0.016);
        assert!(!out_fire.is_sprinting && out_fire.ended_sprint);
        assert_eq!(out_fire.cancel_reason, Some(SprintCancelReason::FiredWeapon));
        assert!((out_fire.skid_lurch_remaining_sec - BL2_SPRINT_SKID_LURCH_DURATION_SEC).abs() < 1e-6);

        // 6. Mid-jump sprint press stays pending (`wants_to_sprint`) until landing, whereas short fall (< 0.3 s) starts immediately.
        let out_midjump = s.step(&SprintStepInput { forward: 1.0, sprint_pressed: true, on_ground: false, fall_duration_sec: 0.5, ..Default::default() }, 0.016);
        assert!(!out_midjump.is_sprinting);
        assert!(s.wants_to_sprint);
        let out_land = s.step(&SprintStepInput { forward: 1.0, on_ground: true, fall_duration_sec: 0.0, ..Default::default() }, 0.016);
        assert!(out_land.is_sprinting && out_land.began_sprint);

        // 7. ADS, crouch, melee, injured all cancel sprint cleanly; toggle-zoom can be released by sprint press.
        let out_ads = s.step(&SprintStepInput { forward: 1.0, on_ground: true, is_zoomed: true, ..Default::default() }, 0.016);
        assert_eq!(out_ads.cancel_reason, Some(SprintCancelReason::AimedDownSights));

        let out_unzoom = s.step(&SprintStepInput { forward: 1.0, sprint_pressed: true, on_ground: true, is_zoomed: true, zoom_toggle_active: true, ..Default::default() }, 0.016);
        assert!(out_unzoom.release_zoom_toggle && out_unzoom.is_sprinting);

        let out_crouch = s.step(&SprintStepInput { forward: 1.0, on_ground: true, crouch_held: true, ..Default::default() }, 0.016);
        assert_eq!(out_crouch.cancel_reason, Some(SprintCancelReason::Crouched));

        let _ = s.step(&SprintStepInput { forward: 1.0, sprint_pressed: true, on_ground: true, ..Default::default() }, 0.016);
        assert!(s.is_sprinting);
        let out_inj = s.step(&SprintStepInput { forward: 1.0, on_ground: true, is_injured: true, ..Default::default() }, 0.016);
        assert_eq!(out_inj.cancel_reason, Some(SprintCancelReason::Injured));

        // Short fall (< 0.3 s) allows starting sprint.
        let out_short = s.step(&SprintStepInput { forward: 1.0, sprint_pressed: true, on_ground: false, fall_duration_sec: 0.15, ..Default::default() }, 0.016);
        assert!(out_short.is_sprinting && out_short.began_sprint);
    }

    #[test]
    fn zero_fall_damage_from_extreme_height_with_jump_apex_and_noise_telemetry() {
        // Analytical Maya vacuum apex = 630^2 / 1000 = 396.9 uu, time = 1.26 s.
        let apex = predict_vacuum_jump_apex(BL2_JUMP_Z_UU_S, BL2_GRAVITY_Z_UU_S2);
        assert!((apex.vacuum_apex_uu - 396.9).abs() < 1e-6);
        assert!((apex.vacuum_time_to_apex_sec - 1.26).abs() < 1e-6);
        assert!((apex.vacuum_air_time_sec - 2.52).abs() < 1e-6);

        // Even at terminal velocity (-4000 uu/s), BL2 player fall damage is strictly 0.0.
        assert_eq!(compute_player_fall_damage(-1500.0, 200.0), 0.0);
        assert_eq!(compute_player_fall_damage(-3000.0, 200.0), 0.0);
        assert_eq!(compute_player_fall_damage(-4000.0, 200.0), 0.0);
        assert_eq!(landing_audio_noise_tier(-800.0, 630.0, 1500.0), 1.0);
        assert_eq!(landing_audio_noise_tier(-600.0, 630.0, 1500.0), 0.2);
        assert_eq!(landing_audio_noise_tier(-200.0, 630.0, 1500.0), 0.0);

        // Live drop from 4000 uu altitude: lands at high impact speed with zero health damage.
        let floor = box_brush([-3000.0, -3000.0, -100.0], [3000.0, 3000.0, 0.0]);
        let world = CollisionWorld::new(vec![floor]);
        let dt = 1.0 / 60.0;
        let mut ctrl = PlayerMovementController::spawn_maya([0.0, 0.0, 4100.0], Rotator::default());
        let mut landed_report = None;
        for _ in 0..420 {
            let rep = ctrl.step(&world, &PlayerMovementInput::default(), dt);
            assert_eq!(rep.fall_damage_applied, 0.0, "BL2 must never deal player fall damage");
            if rep.tick_events.landed.is_some() {
                landed_report = Some(rep);
                break;
            }
        }
        let landed = landed_report.expect("player must land from 4100 uu fall");
        assert!(landed.telemetry.landing_impact_speed_uu_s > 1000.0, "impact={:?}", landed.telemetry.landing_impact_speed_uu_s);
        assert_eq!(landed.landing_noise_level, 1.0);
        assert_eq!(landed.fall_damage_applied, 0.0);

        // Verify jump apex & air control on flat floor.
        let start_z = ctrl.mover.location[2];
        let mut max_z = start_z;
        let jump_in = PlayerMovementInput { move_input: MoveInput::new(0.0, 0.0, true, 0, 0), ..Default::default() };
        ctrl.step(&world, &jump_in, dt);
        let air_strafe = PlayerMovementInput { move_input: MoveInput::new(0.0, 1.0, false, 0, 0), ..Default::default() };
        for _ in 0..180 {
            let rep = ctrl.step(&world, &air_strafe, dt);
            if ctrl.mover.location[2] > max_z {
                max_z = ctrl.mover.location[2];
            }
            if rep.tick_events.landed.is_some() {
                break;
            }
        }
        let rise = max_z - start_z;
        assert!(rise > 290.0 && rise < 360.0, "damped JumpZ=630 rise expected ~318 uu, got {rise:?}");
        assert!(ctrl.mover.location[1] > 100.0, "AirControl=0.11 must steer laterally mid-air, y={:?}", ctrl.mover.location[1]);
    }

    #[test]
    fn step_up_steep_slope_slide_ladder_and_deterministic_knockback_integration() {
        let floor = box_brush([-3000.0, -3000.0, -100.0], [3000.0, 3000.0, 0.0]);
        let step_32 = box_brush([160.0, -500.0, 0.0], [420.0, 500.0, 32.0]);
        let steep = steep_wedge(620.0, 100.0, 260.0); // ~69 deg, non-walkable (normal.z < 0.7)
        let wall = box_brush([-300.0, -500.0, 0.0], [-240.0, 500.0, 320.0]);
        let world = CollisionWorld::new(vec![floor, step_32, steep, wall]);
        let dt = 1.0 / 60.0;

        // 1. Smooth step-up over 32 uu riser (<= MaxStepHeight = 35 uu).
        let mut ctrl = settled_controller(&world, 0.0, 0.0);
        let fwd = PlayerMovementInput { move_input: MoveInput::new(1.0, 0.0, false, 0, 0), ..Default::default() };
        let mut total_stepped = 0.0;
        for _ in 0..70 {
            let rep = ctrl.step(&world, &fwd, dt);
            total_stepped += rep.tick_events.stepped_up;
        }
        assert!(total_stepped > 28.0 && ctrl.mover.location[0] > 200.0, "must climb 32 uu step: stepped={total_stepped:?} x={:?}", ctrl.mover.location[0]);

        // 2. Ladder climb at 200 uu/s; injured state immediately dismounts ladder (`CanGrabLadder`).
        let mut ladder_ctrl = settled_controller(&world, 0.0, 0.0);
        let z0 = ladder_ctrl.mover.location[2];
        let climb = PlayerMovementInput { move_input: MoveInput::new(1.0, 0.0, false, 0, 0), touching_ladder: true, ..Default::default() };
        for _ in 0..30 {
            let rep = ladder_ctrl.step(&world, &climb, dt);
            assert!(rep.on_ladder);
            assert_eq!(rep.mode, PlayerMovementMode::Ladder);
        }
        assert!((ladder_ctrl.mover.location[2] - (z0 + 100.0)).abs() < 1.0, "0.5 s at 200 uu/s should climb 100 uu, got {:?}", ladder_ctrl.mover.location[2] - z0);
        let inj_ladder = PlayerMovementInput { is_injured: true, touching_ladder: true, ..Default::default() };
        let rep_dismount = ladder_ctrl.step(&world, &inj_ladder, dt);
        assert!(!rep_dismount.on_ladder, "injured player must detach from ladder");

        // 3. Deterministic knockback impulse respects wall clamping and reproduces bit-for-bit across runs.
        let mut kb_a = settled_controller(&world, -100.0, 0.0);
        let mut kb_b = settled_controller(&world, -100.0, 0.0);
        assert!(!kb_a.apply_knockback_impulse([f64::NAN, 0.0, 0.0]));
        assert!(kb_a.apply_knockback_impulse([-1200.0, 0.0, 180.0]));
        assert!(kb_b.apply_knockback_impulse([-1200.0, 0.0, 180.0]));
        for _ in 0..40 {
            kb_a.step(&world, &PlayerMovementInput::default(), dt);
            kb_b.step(&world, &PlayerMovementInput::default(), dt);
        }
        assert_eq!(kb_a.mover.location, kb_b.mover.location, "knockback integration must be bit-exact deterministic");
        assert!(kb_a.mover.location[0] >= -240.0 + 42.0 - 0.5, "knockback must not clip player into wall at x=-240, got {:?}", kb_a.mover.location[0]);
        assert!(kb_a.mover.location[0] < -110.0, "knockback must push player along -X toward wall, got {:?}", kb_a.mover.location[0]);
        assert_eq!(kb_a.knockback_velocity_uu_s[0], 0.0, "knockback horizontal velocity must decay cleanly to 0");

        // 4. Steep slope (~69 deg) prevents walking up and slides downhill cleanly.
        let mut slope_ctrl = settled_controller(&world, 520.0, 0.0);
        for _ in 0..80 {
            slope_ctrl.step(&world, &fwd, dt);
        }
        assert!(slope_ctrl.mover.location[2] < 130.0, "must not climb non-walkable 69 deg slope, z={:?}", slope_ctrl.mover.location[2]);
    }
}

// =================================================================================================
// Wave 15B #3: JumpAssistWindow (Coyote-Time + Jump Buffer) & FootstepCadenceTracker
// AI-assisted (Antigravity / Gemini Helium).
//
// Status: UNVERIFIED in the running game (AGENTS.md rules 4 & 7).
// All coyote-time/buffer windows and footstep stride lengths are host movement feel stand-ins.
// =================================================================================================

/// Bounded coyote-time grace period after leaving a ledge (seconds; **UNVERIFIED** host feel).
pub const JUMP_ASSIST_COYOTE_SEC: f64 = 0.085;
/// Bounded pre-landing jump input buffer window (seconds; **UNVERIFIED** host feel).
pub const JUMP_ASSIST_BUFFER_SEC: f64 = 0.095;

/// Bounded, anti-double-jump coyote-time (`0.085 s`) and jump-input buffer (`0.095 s`) helper
/// for crisp ledge/pipe/roof platforming (**UNVERIFIED** host feel;
/// AI-assisted (Antigravity / Gemini Helium)).
///
/// Guarantees a single jump per ground contact: once a jump fires (grounded, coyote, or buffered),
/// coyote-time is cleared and `has_jumped_since_ground` blocks any further mid-air jump until
/// `on_ground` becomes `true` again.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JumpAssistWindow {
    coyote_remaining_sec: f64,
    buffer_remaining_sec: f64,
    is_grounded: bool,
    has_jumped_since_ground: bool,
}

impl Default for JumpAssistWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl JumpAssistWindow {
    /// Creates a grounded jump-assist window ready for immediate jumping.
    pub fn new() -> Self {
        Self {
            coyote_remaining_sec: JUMP_ASSIST_COYOTE_SEC,
            buffer_remaining_sec: 0.0,
            is_grounded: true,
            has_jumped_since_ground: false,
        }
    }

    /// Remaining coyote-time window in seconds (`0.0..=0.085`).
    pub fn coyote_remaining_sec(&self) -> f64 {
        self.coyote_remaining_sec
    }

    /// Remaining pre-landing jump buffer window in seconds (`0.0..=0.095`).
    pub fn buffer_remaining_sec(&self) -> f64 {
        self.buffer_remaining_sec
    }

    /// Last observed grounded state.
    pub fn is_grounded(&self) -> bool {
        self.is_grounded
    }

    /// True when a jump has already been consumed since the last grounded tick (blocks double-jumps).
    pub fn has_jumped_since_ground(&self) -> bool {
        self.has_jumped_since_ground
    }

    /// Resets the assist window to a grounded idle state.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Advances coyote-time and jump-buffer timers by `dt_sec` and returns `true` on the tick a
    /// jump should fire (**UNVERIFIED** host feel).
    ///
    /// Non-finite or non-positive `dt_sec` is treated as `0.0` without poisoning timers.
    pub fn update(&mut self, on_ground: bool, jump_pressed: bool, dt_sec: f64) -> bool {
        let dt = if dt_sec.is_finite() && dt_sec > 0.0 {
            dt_sec.min(MAX_MOVEMENT_DT_SEC)
        } else {
            0.0
        };
        if !self.coyote_remaining_sec.is_finite() || self.coyote_remaining_sec < 0.0 {
            self.coyote_remaining_sec = 0.0;
        }
        if !self.buffer_remaining_sec.is_finite() || self.buffer_remaining_sec < 0.0 {
            self.buffer_remaining_sec = 0.0;
        }

        self.is_grounded = on_ground;
        if on_ground {
            self.has_jumped_since_ground = false;
            self.coyote_remaining_sec = JUMP_ASSIST_COYOTE_SEC;
            if jump_pressed || self.buffer_remaining_sec > 0.0 {
                self.coyote_remaining_sec = 0.0;
                self.buffer_remaining_sec = 0.0;
                self.has_jumped_since_ground = true;
                return true;
            }
            return false;
        }

        // Airborne: consume coyote-time once if eligible, otherwise buffer the press for landing.
        if jump_pressed {
            if !self.has_jumped_since_ground && self.coyote_remaining_sec > 0.0 {
                self.coyote_remaining_sec = 0.0;
                self.buffer_remaining_sec = 0.0;
                self.has_jumped_since_ground = true;
                return true;
            }
            self.buffer_remaining_sec = JUMP_ASSIST_BUFFER_SEC;
            self.coyote_remaining_sec = (self.coyote_remaining_sec - dt).max(0.0);
            return false;
        }

        self.coyote_remaining_sec = (self.coyote_remaining_sec - dt).max(0.0);
        self.buffer_remaining_sec = (self.buffer_remaining_sec - dt).max(0.0);
        false
    }
}

/// Movement stance driving [`FootstepCadenceTracker`] stride cadence (**UNVERIFIED** host feel).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FootStance {
    Crouch,
    #[default]
    Walk,
    Sprint,
}

/// Alternating foot side emitted by [`FootstepCadenceTracker`], aligned with Wave 9B snow
/// footprints (`#1340`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FootSide {
    #[default]
    Left,
    Right,
}

impl FootSide {
    /// Returns the opposite foot side.
    pub fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

/// Stride distance (uu) between crouch footsteps (**UNVERIFIED** host feel).
pub const FOOTSTEP_STRIDE_CROUCH_UU: f64 = 95.0;
/// Stride distance (uu) between walk footsteps (**UNVERIFIED** host feel).
pub const FOOTSTEP_STRIDE_WALK_UU: f64 = 130.0;
/// Stride distance (uu) between sprint footsteps (**UNVERIFIED** host feel).
pub const FOOTSTEP_STRIDE_SPRINT_UU: f64 = 155.0;
/// Minimum planar speed (uu/s) required to accumulate footsteps (**UNVERIFIED** host feel).
pub const FOOTSTEP_MIN_SPEED_UU_S: f64 = 15.0;

/// Alternating footstep impulse event emitted by [`FootstepCadenceTracker`] (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FootstepImpulse {
    pub side: FootSide,
    pub stance: FootStance,
    pub stride_uu: f64,
    pub speed_uu_s: f64,
    pub step_index: u64,
}

/// Speed- and stance-aware footstep accumulator emitting alternating [`FootSide::Left`] and
/// [`FootSide::Right`] impulses aligned with Wave 9B's snow footprint cadence (**UNVERIFIED**
/// host feel; AI-assisted (Antigravity / Gemini Helium)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FootstepCadenceTracker {
    distance_accum_uu: f64,
    next_side: FootSide,
    step_count: u64,
}

impl Default for FootstepCadenceTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl FootstepCadenceTracker {
    /// Creates a cadence tracker starting on [`FootSide::Left`].
    pub fn new() -> Self {
        Self {
            distance_accum_uu: 0.0,
            next_side: FootSide::Left,
            step_count: 0,
        }
    }

    /// Returns the stride distance in uu for `stance` (**UNVERIFIED** host tuning).
    pub fn stride_for_stance(stance: FootStance) -> f64 {
        match stance {
            FootStance::Crouch => FOOTSTEP_STRIDE_CROUCH_UU,
            FootStance::Walk => FOOTSTEP_STRIDE_WALK_UU,
            FootStance::Sprint => FOOTSTEP_STRIDE_SPRINT_UU,
        }
    }

    /// Next foot side that will emit an impulse.
    pub fn next_side(&self) -> FootSide {
        self.next_side
    }

    /// Total footsteps emitted since creation or [`Self::reset`].
    pub fn step_count(&self) -> u64 {
        self.step_count
    }

    /// Current accumulated distance in uu toward the next footstep.
    pub fn distance_accum_uu(&self) -> f64 {
        self.distance_accum_uu
    }

    /// Resets distance accumulator, side alternation, and step count.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Advances the footstep accumulator by `dt_sec` at `horizontal_speed_uu_s`.
    /// Returns `Some(FootstepImpulse)` with alternating `Left`/`Right` side each time a stride
    /// completes while grounded. NaN/Inf/zero-dt safe (**UNVERIFIED** host feel).
    pub fn tick(
        &mut self,
        horizontal_speed_uu_s: f64,
        on_ground: bool,
        stance: FootStance,
        dt_sec: f64,
    ) -> Option<FootstepImpulse> {
        if !self.distance_accum_uu.is_finite() || self.distance_accum_uu < 0.0 {
            self.distance_accum_uu = 0.0;
        }
        if !on_ground || !horizontal_speed_uu_s.is_finite() || horizontal_speed_uu_s < FOOTSTEP_MIN_SPEED_UU_S {
            if !on_ground || !horizontal_speed_uu_s.is_finite() {
                self.distance_accum_uu = 0.0;
            }
            return None;
        }
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return None;
        }
        let dt = dt_sec.min(MAX_MOVEMENT_DT_SEC);
        let speed = horizontal_speed_uu_s.min(4000.0);
        let stride = Self::stride_for_stance(stance);
        let next_accum = self.distance_accum_uu + speed * dt;
        if !next_accum.is_finite() {
            self.distance_accum_uu = 0.0;
            return None;
        }
        self.distance_accum_uu = next_accum;
        if self.distance_accum_uu >= stride {
            // Keep fractional remainder strictly below one stride to prevent burst queuing.
            let rem = self.distance_accum_uu - stride;
            self.distance_accum_uu = rem.clamp(0.0, stride * 0.999);
            let side = self.next_side;
            self.next_side = side.opposite();
            let step_index = self.step_count;
            self.step_count = self.step_count.saturating_add(1);
            return Some(FootstepImpulse {
                side,
                stance,
                stride_uu: stride,
                speed_uu_s: speed,
                step_index,
            });
        }
        None
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Wave 23 #1: Knockback impulse accumulator, snow/ice surface traction, and sprint-to-fire transition
// AI-assisted (Antigravity / Gemini Helium). All curves and multipliers below are **UNVERIFIED** host feel stand-ins.
// ---------------------------------------------------------------------------------------------------------------

/// Default exponential decay rate (1/s) for grounded external knockback impulses (**UNVERIFIED** host feel).
pub const KNOCKBACK_STATE_DECAY_RATE: f64 = 6.5;
/// Default exponential decay rate (1/s) for airborne external knockback impulses (**UNVERIFIED** host feel).
pub const KNOCKBACK_STATE_AIR_DECAY_RATE: f64 = 1.8;
/// Default maximum horizontal knockback speed cap in uu/s (**UNVERIFIED** host safety cap).
pub const KNOCKBACK_STATE_MAX_SPEED_UU_S: f64 = PLAYER_MAX_KNOCKBACK_HORIZ_UU_S;
/// Default maximum vertical knockback speed cap in uu/s (**UNVERIFIED** host safety cap).
pub const KNOCKBACK_STATE_MAX_UP_UU_S: f64 = PLAYER_MAX_KNOCKBACK_UP_UU_S;
/// Speed threshold in uu/s below which residual knockback snaps cleanly to zero (**UNVERIFIED** host feel).
pub const KNOCKBACK_STATE_STOP_SPEED_UU_S: f64 = PLAYER_KNOCKBACK_STOP_SPEED_UU_S;

/// Subtle deceleration traction multiplier on dry ground (**UNVERIFIED** host feel).
pub const TRACTION_DRY_DECEL_MULT: f64 = 1.0;
/// Subtle deceleration traction multiplier on snow (e.g. Southern Shelf drifts; **UNVERIFIED** host feel).
pub const TRACTION_SNOW_DECEL_MULT: f64 = 0.72;
/// Deceleration traction multiplier on slick ice sheets (**UNVERIFIED** host feel).
pub const TRACTION_ICE_DECEL_MULT: f64 = 0.38;

/// Default smooth sprint-to-fire weapon-ready transition duration in seconds (**UNVERIFIED** host feel).
pub const SPRINT_TO_FIRE_DURATION_SEC: f64 = 0.18;
/// Starting speed fraction during sprint-to-fire raise transition (**UNVERIFIED** host feel).
pub const SPRINT_TO_FIRE_MIN_SPEED_MULT: f64 = 0.65;

/// Surface traction classification controlling subtle deceleration and friction scaling across
/// Southern Shelf terrain (**UNVERIFIED** host feel; AI-assisted (Antigravity / Gemini Helium)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SurfaceTractionKind {
    #[default]
    Dry,
    Snow,
    Ice,
}

impl SurfaceTractionKind {
    /// Deceleration multiplier applied to ground braking and knockback decay (**UNVERIFIED**).
    pub const fn decel_multiplier(self) -> f64 {
        match self {
            Self::Dry => TRACTION_DRY_DECEL_MULT,
            Self::Snow => TRACTION_SNOW_DECEL_MULT,
            Self::Ice => TRACTION_ICE_DECEL_MULT,
        }
    }

    /// Acceleration multiplier applied to steering changes on this surface (**UNVERIFIED**).
    pub const fn accel_multiplier(self) -> f64 {
        match self {
            Self::Dry => 1.0,
            Self::Snow => 0.88,
            Self::Ice => 0.62,
        }
    }

    /// Short lowercase identifier for telemetry/debug output.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Dry => "dry",
            Self::Snow => "snow",
            Self::Ice => "ice",
        }
    }

    /// Scales a base ground friction constant by this surface's deceleration multiplier.
    /// Non-finite or non-positive `base_friction` returns `0.0` (**UNVERIFIED**).
    pub fn effective_friction(self, base_friction: f64) -> f64 {
        if !base_friction.is_finite() || base_friction <= 0.0 {
            return 0.0;
        }
        base_friction * self.decel_multiplier()
    }

    /// Applies one deceleration step toward zero velocity scaled by [`Self::decel_multiplier`],
    /// guaranteeing zero overshoot and NaN/Inf/zero-dt safety (**UNVERIFIED**).
    pub fn apply_deceleration(self, velocity_uu_s: f64, base_decel_uu_s2: f64, dt_sec: f64) -> f64 {
        if !velocity_uu_s.is_finite() {
            return 0.0;
        }
        if !base_decel_uu_s2.is_finite() || base_decel_uu_s2 <= 0.0 || !dt_sec.is_finite() || dt_sec <= 0.0 {
            return velocity_uu_s;
        }
        let dt = dt_sec.min(MAX_MOVEMENT_DT_SEC);
        let drop = base_decel_uu_s2 * self.decel_multiplier() * dt;
        if !drop.is_finite() || drop <= 0.0 {
            return velocity_uu_s;
        }
        let mag = velocity_uu_s.abs();
        if drop >= mag {
            0.0
        } else if velocity_uu_s > 0.0 {
            mag - drop
        } else {
            -(mag - drop)
        }
    }
}

/// External knockback impulse velocity accumulator and decay state for Knuckle Dragger leaps,
/// Bullymong slaps, and Boom cannon blasts (**UNVERIFIED** host feel;
/// AI-assisted (Antigravity / Gemini Helium)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KnockbackImpulseState {
    velocity_uu_s: [f64; 3],
    max_horiz_speed_uu_s: f64,
    max_up_speed_uu_s: f64,
    ground_decay_rate: f64,
    air_decay_rate: f64,
}

impl Default for KnockbackImpulseState {
    fn default() -> Self {
        Self::new()
    }
}

impl KnockbackImpulseState {
    /// Creates an idle knockback state with default speed caps and decay rates.
    pub fn new() -> Self {
        Self {
            velocity_uu_s: [0.0; 3],
            max_horiz_speed_uu_s: KNOCKBACK_STATE_MAX_SPEED_UU_S,
            max_up_speed_uu_s: KNOCKBACK_STATE_MAX_UP_UU_S,
            ground_decay_rate: KNOCKBACK_STATE_DECAY_RATE,
            air_decay_rate: KNOCKBACK_STATE_AIR_DECAY_RATE,
        }
    }

    /// Creates a knockback state with custom positive finite horizontal and vertical caps.
    /// Non-finite or non-positive values fall back to the defaults (**UNVERIFIED**).
    pub fn with_caps(max_horiz_speed_uu_s: f64, max_up_speed_uu_s: f64) -> Self {
        let mut s = Self::new();
        if max_horiz_speed_uu_s.is_finite() && max_horiz_speed_uu_s > 0.0 {
            s.max_horiz_speed_uu_s = max_horiz_speed_uu_s;
        }
        if max_up_speed_uu_s.is_finite() && max_up_speed_uu_s > 0.0 {
            s.max_up_speed_uu_s = max_up_speed_uu_s;
        }
        s
    }

    /// Current accumulated knockback velocity vector `(vx, vy, vz)` in uu/s.
    pub fn velocity_uu_s(&self) -> [f64; 3] {
        self.velocity_uu_s
    }

    /// Current horizontal knockback speed magnitude in uu/s.
    pub fn horiz_speed_uu_s(&self) -> f64 {
        let vx = if self.velocity_uu_s[0].is_finite() { self.velocity_uu_s[0] } else { 0.0 };
        let vy = if self.velocity_uu_s[1].is_finite() { self.velocity_uu_s[1] } else { 0.0 };
        sqrt_f64(vx * vx + vy * vy)
    }

    /// Current 3D knockback speed magnitude in uu/s.
    pub fn speed_uu_s(&self) -> f64 {
        let vx = if self.velocity_uu_s[0].is_finite() { self.velocity_uu_s[0] } else { 0.0 };
        let vy = if self.velocity_uu_s[1].is_finite() { self.velocity_uu_s[1] } else { 0.0 };
        let vz = if self.velocity_uu_s[2].is_finite() { self.velocity_uu_s[2] } else { 0.0 };
        sqrt_f64(vx * vx + vy * vy + vz * vz)
    }

    /// True while non-zero knockback velocity remains.
    pub fn is_active(&self) -> bool {
        self.speed_uu_s() > 0.0
    }

    /// Clears all accumulated knockback velocity immediately.
    pub fn reset(&mut self) {
        self.velocity_uu_s = [0.0; 3];
    }

    fn sanitize(&mut self) {
        for c in &mut self.velocity_uu_s {
            if !c.is_finite() {
                *c = 0.0;
            }
        }
        if !self.max_horiz_speed_uu_s.is_finite() || self.max_horiz_speed_uu_s <= 0.0 {
            self.max_horiz_speed_uu_s = KNOCKBACK_STATE_MAX_SPEED_UU_S;
        }
        if !self.max_up_speed_uu_s.is_finite() || self.max_up_speed_uu_s <= 0.0 {
            self.max_up_speed_uu_s = KNOCKBACK_STATE_MAX_UP_UU_S;
        }
        let h_sq = self.velocity_uu_s[0] * self.velocity_uu_s[0]
            + self.velocity_uu_s[1] * self.velocity_uu_s[1];
        if h_sq.is_finite() {
            let h = sqrt_f64(h_sq);
            if h > self.max_horiz_speed_uu_s {
                let s = self.max_horiz_speed_uu_s / h;
                self.velocity_uu_s[0] *= s;
                self.velocity_uu_s[1] *= s;
            }
        } else {
            self.velocity_uu_s[0] = 0.0;
            self.velocity_uu_s[1] = 0.0;
        }
        self.velocity_uu_s[2] = self.velocity_uu_s[2].clamp(-self.max_up_speed_uu_s, self.max_up_speed_uu_s);
    }

    /// Accumulates an external knockback velocity impulse `(vx, vy, vz)` in uu/s, clamping
    /// horizontal magnitude to `max_horiz_speed_uu_s` and Z to `[-max_up_speed_uu_s, max_up_speed_uu_s]`.
    /// Rejects non-finite or negligible impulses and returns `false` (**UNVERIFIED**).
    pub fn add_impulse(&mut self, impulse_uu_s: [f64; 3]) -> bool {
        self.sanitize();
        if !impulse_uu_s.iter().all(|c| c.is_finite()) {
            return false;
        }
        let mag_sq = impulse_uu_s[0] * impulse_uu_s[0]
            + impulse_uu_s[1] * impulse_uu_s[1]
            + impulse_uu_s[2] * impulse_uu_s[2];
        if !mag_sq.is_finite() || mag_sq <= 1e-6 {
            return false;
        }
        self.velocity_uu_s[0] += impulse_uu_s[0];
        self.velocity_uu_s[1] += impulse_uu_s[1];
        self.velocity_uu_s[2] += impulse_uu_s[2];
        self.sanitize();
        true
    }

    /// Adds a radial blast knockback impulse with quadratic distance falloff
    /// `(1 - dist / radius)^2` (e.g. Boom's cannonball or grenade blast). Rejects non-finite
    /// inputs, non-positive radius/peak speed, or targets outside `radius_uu` (**UNVERIFIED**).
    pub fn add_radial_blast(
        &mut self,
        target_pos: [f64; 3],
        blast_origin: [f64; 3],
        radius_uu: f64,
        peak_speed_uu_s: f64,
        upward_boost_uu_s: f64,
    ) -> bool {
        if !target_pos.iter().all(|c| c.is_finite())
            || !blast_origin.iter().all(|c| c.is_finite())
            || !radius_uu.is_finite()
            || radius_uu <= 0.0
            || !peak_speed_uu_s.is_finite()
            || peak_speed_uu_s <= 0.0
            || !upward_boost_uu_s.is_finite()
        {
            return false;
        }
        let dx = target_pos[0] - blast_origin[0];
        let dy = target_pos[1] - blast_origin[1];
        let dz = target_pos[2] - blast_origin[2];
        let dist_sq = dx * dx + dy * dy + dz * dz;
        if !dist_sq.is_finite() {
            return false;
        }
        let dist = sqrt_f64(dist_sq);
        if !dist.is_finite() || dist >= radius_uu {
            return false;
        }
        let lin = (1.0 - dist / radius_uu).clamp(0.0, 1.0);
        let falloff = lin * lin;
        let horiz_sq = dx * dx + dy * dy;
        let (dir_x, dir_y) = if horiz_sq > 1e-6 && horiz_sq.is_finite() {
            let h = sqrt_f64(horiz_sq);
            (dx / h, dy / h)
        } else {
            (0.0, 0.0)
        };
        let impulse = [
            dir_x * peak_speed_uu_s * falloff,
            dir_y * peak_speed_uu_s * falloff,
            upward_boost_uu_s.max(0.0) * falloff,
        ];
        self.add_impulse(impulse)
    }

    /// Decays accumulated knockback velocity on dry ground or in the air by `dt_sec` and returns
    /// the resulting finite velocity vector (**UNVERIFIED**).
    pub fn tick(&mut self, on_ground: bool, dt_sec: f64) -> [f64; 3] {
        self.tick_with_traction(on_ground, SurfaceTractionKind::Dry, dt_sec)
    }

    /// Decays accumulated knockback velocity, scaling ground decay by `traction.decel_multiplier()`
    /// so blasts slide subtly further on snow and ice (**UNVERIFIED**).
    pub fn tick_with_traction(
        &mut self,
        on_ground: bool,
        traction: SurfaceTractionKind,
        dt_sec: f64,
    ) -> [f64; 3] {
        self.sanitize();
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return self.velocity_uu_s;
        }
        let dt = dt_sec.min(MAX_MOVEMENT_DT_SEC);
        let rate = if on_ground {
            self.ground_decay_rate * traction.decel_multiplier()
        } else {
            self.air_decay_rate
        };
        let prod = (rate * dt).clamp(0.0, 40.0);
        let keep = ow_core::num::exp_f64(-prod);
        if !keep.is_finite() {
            self.velocity_uu_s = [0.0; 3];
            return self.velocity_uu_s;
        }
        for c in &mut self.velocity_uu_s {
            *c *= keep;
        }
        if self.speed_uu_s() < KNOCKBACK_STATE_STOP_SPEED_UU_S {
            self.velocity_uu_s = [0.0; 3];
        }
        self.sanitize();
        self.velocity_uu_s
    }
}

/// Smooth sprint-to-fire transition timer so exiting sprint to shoot blends smoothly from sprint
/// posture to combat-ready stance (**UNVERIFIED** host feel;
/// AI-assisted (Antigravity / Gemini Helium)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SprintFireTransition {
    duration_sec: f64,
    remaining_sec: f64,
    active: bool,
    last_sprinting: bool,
}

impl Default for SprintFireTransition {
    fn default() -> Self {
        Self::new()
    }
}

impl SprintFireTransition {
    /// Creates an idle sprint-to-fire transition with [`SPRINT_TO_FIRE_DURATION_SEC`].
    pub fn new() -> Self {
        Self::with_duration(SPRINT_TO_FIRE_DURATION_SEC)
    }

    /// Creates a sprint-to-fire transition with a custom duration clamped to `0.02..=1.0` seconds.
    /// Non-finite values fall back to [`SPRINT_TO_FIRE_DURATION_SEC`] (**UNVERIFIED**).
    pub fn with_duration(duration_sec: f64) -> Self {
        let dur = if duration_sec.is_finite() {
            duration_sec.clamp(0.02, 1.0)
        } else {
            SPRINT_TO_FIRE_DURATION_SEC
        };
        Self {
            duration_sec: dur,
            remaining_sec: 0.0,
            active: false,
            last_sprinting: false,
        }
    }

    /// Configured transition duration in seconds.
    pub fn duration_sec(&self) -> f64 {
        self.duration_sec
    }

    /// Remaining transition time in seconds (`0.0` when ready to fire).
    pub fn remaining_sec(&self) -> f64 {
        self.remaining_sec
    }

    /// True while exiting sprint toward firing posture.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// True when the weapon is fully raised and ready to fire.
    pub fn is_ready_to_fire(&self) -> bool {
        !self.active || self.remaining_sec <= 0.0
    }

    /// Linear progress in `0.0..=1.0` (`0.0` at sprint break, `1.0` when settled ready to fire).
    pub fn progress(&self) -> f64 {
        if !self.active || !self.duration_sec.is_finite() || self.duration_sec <= 0.0 {
            return 1.0;
        }
        let rem = if self.remaining_sec.is_finite() {
            self.remaining_sec.clamp(0.0, self.duration_sec)
        } else {
            0.0
        };
        (1.0 - rem / self.duration_sec).clamp(0.0, 1.0)
    }

    /// Smoothstep-eased weapon-ready blend in `0.0..=1.0` (`1.0` when idle or completed).
    pub fn weapon_ready_blend(&self) -> f64 {
        let t = self.progress();
        (t * t * (3.0 - 2.0 * t)).clamp(0.0, 1.0)
    }

    /// Smooth fire-rate/readiness speed multiplier interpolating from
    /// [`SPRINT_TO_FIRE_MIN_SPEED_MULT`] at sprint break to `1.0` when settled (**UNVERIFIED**).
    pub fn fire_speed_multiplier(&self) -> f64 {
        let b = self.weapon_ready_blend();
        SPRINT_TO_FIRE_MIN_SPEED_MULT + (1.0 - SPRINT_TO_FIRE_MIN_SPEED_MULT) * b
    }

    /// Manually starts a fresh sprint-to-fire transition.
    pub fn trigger(&mut self) {
        self.remaining_sec = self.duration_sec;
        self.active = true;
    }

    /// Clears transition state immediately back to ready-to-fire.
    pub fn reset(&mut self) {
        self.remaining_sec = 0.0;
        self.active = false;
        self.last_sprinting = false;
    }

    /// Advances the transition timer by `dt_sec`. Automatically triggers when `fire_requested` is
    /// asserted while sprinting (or on the frame immediately exiting sprint). Returns
    /// [`Self::weapon_ready_blend`] in `0.0..=1.0`. NaN/Inf/zero-dt safe (**UNVERIFIED**).
    pub fn tick(&mut self, is_sprinting: bool, fire_requested: bool, dt_sec: f64) -> f64 {
        if !self.duration_sec.is_finite() || self.duration_sec <= 0.0 {
            self.duration_sec = SPRINT_TO_FIRE_DURATION_SEC;
        }
        if !self.remaining_sec.is_finite() || self.remaining_sec < 0.0 {
            self.remaining_sec = 0.0;
            self.active = false;
        }

        if fire_requested && (is_sprinting || (self.last_sprinting && !self.active)) {
            self.trigger();
        }
        self.last_sprinting = is_sprinting;

        if self.active && dt_sec.is_finite() && dt_sec > 0.0 {
            let dt = dt_sec.min(MAX_MOVEMENT_DT_SEC);
            self.remaining_sec = (self.remaining_sec - dt).max(0.0);
            if self.remaining_sec <= 1e-6 {
                self.remaining_sec = 0.0;
                self.active = false;
            }
        }
        self.weapon_ready_blend()
    }
}
