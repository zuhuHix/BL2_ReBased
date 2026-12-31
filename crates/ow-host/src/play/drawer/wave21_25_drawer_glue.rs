//! Wave 21C–25C Mega Live Integration Glue for [`PlayDrawer`] (`--play`):
//! cohesive per-drawer runtime state & adapters wiring:
//! - Wave 21B Anim & Viewmodel (`#1425`): [`LocomotionBlendState`], [`UpperBodyRecoilAdditive`],
//!   [`DeathImpulseSolver`] (6 death-launch impulses coordinated with `#1406` GPU dissolve /
//!   hit-flash), and [`ViewmodelTactileState`] / [`ViewmodelWeaponInertia`].
//! - Wave 21 Living Atmosphere & NPC Liveliness (`#1427`): `evaluate_all_sanctuary_signs`,
//!   `evaluate_coastal_plume`, `evaluate_wind_drift_snow`, and per-frame
//!   [`NpcIdleScheduleController`] driving all 10 named story NPCs.
//! - Wave 24 Surface/Elemental/Boss VFX (`#1449`): `spawn_surface_bullet_impact`,
//!   `spawn_elemental_muzzle_flash`, `spawn_boss_mortar_telegraph_ring`,
//!   `spawn_flynt_fire_nova_ring`, and `spawn_boulder_midair_shatter`.
//! - Wave 24 Spatial Air Absorption & Vehicle Engine Audio (`#1447`):
//!   `compute_distance_air_absorption_lpf_hz` and
//!   `VehicleEngineAudioParams::{from_outrunner, from_bandit_technical}`.
//! - Wave 23B Ink Distance Profile & Smooth PostProcess Crossfade (`#1446`):
//!   [`InkDistanceProfile`] wired into drawer ink uniforms/evaluation and
//!   [`PostProcessVolumeBlender`] with `max_delta > 1e-4` zero-upload gate (Live Ordering Trap #4).
//!
//! AI-assisted (Antigravity / swarm worker w21c-glue-draw).
//!
//! **UNVERIFIED status (`AGENTS.md` rule 7):** All host-tuned glue defaults, thresholds, recoil
//! kick scales, vehicle speed normalizations, mortar telegraph cadence, and crossfade upload gates
//! in this module are clean-room host heuristics and remain **UNVERIFIED** in the running game.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::{Rc, Weak};

use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole};
use ow_core::num::sqrt_f64;
use ow_core::units::{ROTATOR_UNITS_PER_DEGREE, Rotator};

use crate::ambient_vfx::{
    AmbientVfxState, CoastalEmberSmokeProfile, CoastalEmberSmokeSample,
    SanctuarySignFlickerProfile, SanctuarySignFlickerSample, WindDriftSnowProfile,
    WindDriftSnowSample,
};
use crate::anim::death_impulse::{DeathImpulseSolver, DeathImpulseState, DeathLaunchKind};
use crate::anim::locomotion::{
    LocomotionBlendState, LocomotionSample, RecoilAdditiveSample, UpperBodyRecoilAdditive,
};
use crate::audio::{
    AIR_ABSORPTION_MAX_LPF_HZ, VehicleEngineAudioParams, compute_distance_air_absorption_lpf_hz,
};
use crate::frame::rotator_axes;
use crate::ink::InkDistanceProfile;
use crate::lighting::PostProcessSettings;
use crate::loadout::WeaponFamily;
use crate::play::{PlayDrawReport, ViewPose};
use crate::postprocess::{PostProcessVolumeBlender, PostProcessVolumeTarget};
use crate::projectiles::{CannonShellVisualSample, ThrownRockVisualSample};
use crate::sim::{DrivingVehicleHudSnapshot, Snapshot};
use crate::story_actors::{
    NpcIdleBehaviorState, NpcIdleGazeAngles, NpcIdleScheduleController, StoryActorDrawInstance,
};
use crate::vfx::{ImpactSurfaceKind, VfxElement, VfxState};
use crate::viewmodel::tactile::{
    ViewmodelTactileInput, ViewmodelTactileOffset, ViewmodelTactileState, ViewmodelWeaponInertia,
    viewmodel_family_inertia,
};
use crate::viewmodel::{WeaponViewmodelClass, clamp_viewmodel_offset_near_plane_safe};

/// Minimum `PostProcessVolumeTarget::max_delta` required before uploading blended post-process
/// parameters to `SceneRenderer`, guaranteeing ZERO hot-path GPU uploads once settled
/// (Live Ordering Trap #4; **UNVERIFIED** host tuning).
pub const PP_VOLUME_UPLOAD_DELTA_THRESHOLD: f32 = 1e-4;

/// Maximum concurrent active actor death-launch impulse states retained per drawer (**UNVERIFIED**).
pub const MAX_ACTIVE_DEATH_IMPULSES: usize = 64;

/// Maximum remembered dying actor IDs for edge-triggered death-launch detection (**UNVERIFIED**).
const MAX_SEEN_DYING_ACTOR_IDS: usize = 128;

/// Maximum concurrent tracked story NPC idle liveliness controllers per drawer (**UNVERIFIED**).
pub const MAX_TRACKED_NPC_IDLE_CONTROLLERS: usize = 64;

/// Maximum tracked mortar telegraph cooldown entries per drawer (**UNVERIFIED**).
const MAX_MORTAR_TELEGRAPH_COOLDOWNS: usize = 32;

/// Minimum interval (seconds) between repeated mortar telegraph ring spawns for the same shell ID
/// (**UNVERIFIED** host pacing).
const MORTAR_TELEGRAPH_INTERVAL_SEC: f32 = 0.18;

/// Camera translation jump (uu) treated as a teleport/respawn for locomotion & look-delta velocity
/// derivation (**UNVERIFIED** host guard).
const DRAWER_VELOCITY_TELEPORT_GUARD_UU: f32 = 512.0;

/// Nominal walking speed (uu/s) used for `LocomotionBlendState` normalization (**UNVERIFIED**).
const NOMINAL_WALK_SPEED_UU_S: f32 = 400.0;

/// Nominal sprinting speed (uu/s) used for `LocomotionBlendState` normalization (**UNVERIFIED**).
const NOMINAL_SPRINT_SPEED_UU_S: f32 = 600.0;

/// Reference maximum speed (uu/s) for `Outrunner` engine audio normalization (**UNVERIFIED**).
const OUTRUNNER_REF_MAX_SPEED_UU_S: f32 = 1_400.0;

/// Reference maximum speed (uu/s) for `BanditTechnical` engine audio normalization (**UNVERIFIED**).
const BANDIT_TECHNICAL_REF_MAX_SPEED_UU_S: f32 = 1_150.0;

/// Default cryo shatter GPU dissolve rim colour `[r, g, b]` when coordinating
/// `DeathLaunchKind::CryoShatter` with `#1406` `SkinnedMesh::set_death_dissolve` (**UNVERIFIED**).
pub const CRYO_SHATTER_DISSOLVE_RGB: [f32; 3] = [0.45, 0.88, 1.0];

/// Duration (seconds) over which a `CryoShatter` death impulse ramps dissolve progress `0 -> 1`
/// when no Wave 14 elemental dissolve override is already active (**UNVERIFIED**).
const CRYO_SHATTER_DISSOLVE_DURATION_SEC: f32 = 1.1;

/// Returns `true` when `archetype` is one of the 10 named friendly story NPCs driven by
/// [`NpcIdleScheduleController`] (`#1427`; **UNVERIFIED**).
pub const fn is_story_npc_idle_archetype(archetype: StoryActorArchetype) -> bool {
    matches!(
        archetype,
        StoryActorArchetype::Claptrap
            | StoryActorArchetype::SirHammerlock
            | StoryActorArchetype::Marcus
            | StoryActorArchetype::DrZed
            | StoryActorArchetype::Moxxi
            | StoryActorArchetype::Scooter
            | StoryActorArchetype::Roland
            | StoryActorArchetype::Lilith
            | StoryActorArchetype::Tannis
            | StoryActorArchetype::CrazyEarl
    )
}

/// Returns `true` when `map_name` names Sanctuary (`Sanctuary_P` or a `Sanctuary_*` sublevel).
pub fn is_sanctuary_map_name(map_name: &str) -> bool {
    let stem = normalized_map_stem(map_name);
    stem == "sanctuary_p" || stem.starts_with("sanctuary_") || stem == "sanctuary"
}

/// Returns `true` when `map_name` names Southern Shelf (`SouthernShelf_P` / `SouthernShelf_*`).
pub fn is_southern_shelf_map_name(map_name: &str) -> bool {
    let stem = normalized_map_stem(map_name);
    stem == "southernshelf_p" || stem.starts_with("southernshelf_") || stem == "southernshelf"
}

fn normalized_map_stem(map_name: &str) -> String {
    let trimmed = map_name.trim();
    let leaf = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let stem = leaf
        .strip_suffix(".upk")
        .or_else(|| leaf.strip_suffix(".UPK"))
        .unwrap_or(leaf);
    stem.to_ascii_lowercase()
}

/// Maps a UE3 wrapped `i32` rotator delta to shortest-arc radians in `[-pi, pi]`.
fn rotator_delta_rad(prev: i32, curr: i32) -> f32 {
    let diff = curr.wrapping_sub(prev) as i16 as f64;
    let rad = (diff / ROTATOR_UNITS_PER_DEGREE).to_radians();
    if rad.is_finite() {
        (rad as f32).clamp(-std::f32::consts::PI, std::f32::consts::PI)
    } else {
        0.0
    }
}

/// Computes `(kickback_uu, pitch_rad, yaw_rad, roll_rad)` upper-body recoil impulse scales for
/// `family` (**UNVERIFIED** host feel tuning).
fn recoil_impulse_for_weapon_family(family: WeaponFamily) -> (f32, f32, f32, f32) {
    match family {
        WeaponFamily::Pistol => (1.8, 0.045, 0.010, 0.014),
        WeaponFamily::Smg => (1.4, 0.032, 0.016, 0.012),
        WeaponFamily::AssaultRifle => (2.4, 0.055, 0.018, 0.018),
        WeaponFamily::Shotgun => (5.5, 0.140, 0.025, 0.045),
        WeaponFamily::SniperRifle => (4.8, 0.125, 0.012, 0.030),
        WeaponFamily::Launcher => (8.5, 0.210, 0.020, 0.055),
    }
}

/// Infers a [`DeathLaunchKind`] from live weapon family, elemental hint, and melee pose
/// (**UNVERIFIED** host mapping).
pub fn classify_death_launch_kind(
    weapon_family: WeaponFamily,
    vfx_element: Option<VfxElement>,
    melee_active: bool,
) -> DeathLaunchKind {
    if melee_active {
        return DeathLaunchKind::MeleeKnockback;
    }
    if matches!(vfx_element, Some(VfxElement::Explosive))
        || weapon_family == WeaponFamily::Launcher
    {
        return DeathLaunchKind::ExplosiveLaunch;
    }
    match weapon_family {
        WeaponFamily::Shotgun => DeathLaunchKind::ShotgunBlastback,
        WeaponFamily::SniperRifle => DeathLaunchKind::SniperHeadSnap,
        _ => DeathLaunchKind::StandardCollapse,
    }
}

/// Composes base `WeaponFeel` offset with live Wave 21 [`ViewmodelTactileOffset`] and subtle
/// [`RecoilAdditiveSample`] kickback/pitch, clamped strictly through
/// [`clamp_viewmodel_offset_near_plane_safe`] (**UNVERIFIED** host feel composition).
pub fn compose_viewmodel_feel_with_tactile(
    base_feel: ([f32; 3], [f32; 3]),
    tactile: ViewmodelTactileOffset,
    recoil: RecoilAdditiveSample,
) -> ([f32; 3], [f32; 3]) {
    let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
    // Subtle first-person recoil contribution keeps existing weapon_feel kick balanced.
    let recoil_pos_x = -clean(recoil.kickback_uu) * 0.22;
    let recoil_pitch = clean(recoil.pitch_rad) * 0.25;
    let recoil_roll = clean(recoil.roll_rad) * 0.20;
    let raw_pos = [
        clean(base_feel.0[0]) + clean(tactile.pos_uu[0]) + recoil_pos_x,
        clean(base_feel.0[1]) + clean(tactile.pos_uu[1]),
        clean(base_feel.0[2]) + clean(tactile.pos_uu[2]),
    ];
    let raw_rot = [
        clean(base_feel.1[0]) + clean(tactile.rot_rad[0]) + recoil_pitch,
        clean(base_feel.1[1]) + clean(tactile.rot_rad[1]),
        clean(base_feel.1[2]) + clean(tactile.rot_rad[2]) + recoil_roll,
    ];
    clamp_viewmodel_offset_near_plane_safe(raw_pos, raw_rot)
}

/// Arms-mode-aware viewmodel feel composition around [`compose_viewmodel_feel_with_tactile`]:
/// - When `native_arms` is `true` (Maya's cooked `.upk` `Hands_Siren` clips are active), returns
///   `base_feel` sanitized and clamped via [`clamp_viewmodel_offset_near_plane_safe`], suppressing
///   Wave 21C's procedural [`ViewmodelTactileState`] sprint tuck (`-0.22 rad`), equip tilt
///   (`-0.34 rad`), roll (`+0.21 rad`), duplicate look-lag sway, and duplicate recoil additive so
///   they never double-stack on top of native `Sprint`/`Draw`/`ADD_Fire_Recoil` clips +
///   `PlayWorld`'s `ViewModelSway` + `native_arms_sprint_feel_delta` and lever
///   `L_Upperarm`/`R_Upperarm` into the camera frustum.
/// - When `native_arms` is `false` (procedural arms fallback), delegates directly to
///   [`compose_viewmodel_feel_with_tactile`].
///
/// **UNVERIFIED** host feel composition (`AGENTS.md` rule 7).
#[allow(dead_code)] // Wired at `impl_drawer.rs` by sibling lane.
pub(super) fn compose_viewmodel_feel_for_arms_mode(
    base_feel: ([f32; 3], [f32; 3]),
    tactile: ViewmodelTactileOffset,
    recoil: RecoilAdditiveSample,
    native_arms: bool,
) -> ([f32; 3], [f32; 3]) {
    if native_arms {
        let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
        clamp_viewmodel_offset_near_plane_safe(
            [
                clean(base_feel.0[0]),
                clean(base_feel.0[1]),
                clean(base_feel.0[2]),
            ],
            [
                clean(base_feel.1[0]),
                clean(base_feel.1[1]),
                clean(base_feel.1[2]),
            ],
        )
    } else {
        compose_viewmodel_feel_with_tactile(base_feel, tactile, recoil)
    }
}

/// Cohesive per-[`PlayDrawer`] Wave 21C–25C live runtime state (`Send + Sync`, zero `unsafe`,
/// strictly bounded collections; **UNVERIFIED** host tunings).
#[derive(Debug, Clone)]
pub struct Wave21To25DrawerState {
    // --- Wave 21B Anim & Viewmodel (#1425) ---
    pub locomotion: LocomotionBlendState,
    pub last_locomotion_sample: LocomotionSample,
    pub recoil_additive: UpperBodyRecoilAdditive,
    pub last_recoil_sample: RecoilAdditiveSample,
    pub death_impulse_solver: DeathImpulseSolver,
    pub active_death_impulses: BTreeMap<String, DeathImpulseState>,
    seen_dying_actor_ids: BTreeSet<String>,
    pub viewmodel_tactile: ViewmodelTactileState,
    pub last_tactile_offset: ViewmodelTactileOffset,
    last_weapon_slot: Option<usize>,
    last_weapon_family: WeaponFamily,
    last_view_eye: Option<[f32; 3]>,
    last_view_rot: Option<Rotator>,
    was_airborne: bool,
    last_vertical_vel_uu_s: f32,

    // --- Wave 21 Living Atmosphere & NPC Liveliness (#1427) ---
    atmosphere_elapsed_sec: f32,
    pub sanctuary_signs: Option<[SanctuarySignFlickerSample; 5]>,
    pub coastal_plumes: Option<(CoastalEmberSmokeSample, CoastalEmberSmokeSample)>,
    pub wind_drift_snow: Option<WindDriftSnowSample>,
    pub npc_idle_controllers: BTreeMap<String, NpcIdleScheduleController>,

    // --- Wave 24 Surface / Elemental / Boss VFX (#1449) ---
    mortar_telegraph_cooldowns: BTreeMap<u64, f32>,
    prev_thrown_rocks: Vec<([f32; 3], [f32; 3], f32)>,
    pub surface_bullet_impacts_spawned: usize,
    pub elemental_muzzle_flashes_spawned: usize,
    pub boss_mortar_telegraphs_spawned: usize,
    pub flynt_fire_novas_spawned: usize,
    pub boulder_shatters_spawned: usize,

    // --- Wave 24 Spatial Air Absorption & Vehicle Engine Audio (#1447) ---
    pub last_air_absorption_lpf_hz: f32,
    pub air_absorption_eval_count: usize,
    pub active_vehicle_engine_audio: Option<VehicleEngineAudioParams>,
    last_vehicle_speed_uu: f32,
    last_vehicle_yaw_rad: Option<f32>,

    // --- Wave 23B Ink Distance Profile & PostProcessVolumeBlender (#1446) ---
    pub ink_distance_profile: InkDistanceProfile,
    pub ink_profile_dirty: bool,
    pub pp_volume_blender: PostProcessVolumeBlender,
    pub pp_blender_initialized: bool,
    pub pp_aux_current: Option<PostProcessSettings>,
    pub last_uploaded_pp_target: Option<PostProcessVolumeTarget>,
    pub pp_blender_uploads: u64,
}

impl Default for Wave21To25DrawerState {
    fn default() -> Self {
        Self::new()
    }
}

impl Wave21To25DrawerState {
    /// Constructs a clean, settled default Wave 21–25 drawer integration state.
    pub fn new() -> Self {
        let locomotion = LocomotionBlendState::new();
        let recoil_additive = UpperBodyRecoilAdditive::new();
        let viewmodel_tactile = ViewmodelTactileState::new(WeaponViewmodelClass::Pistol);
        Self {
            last_locomotion_sample: locomotion.sample(),
            locomotion,
            last_recoil_sample: recoil_additive.sample(),
            recoil_additive,
            death_impulse_solver: DeathImpulseSolver::new(),
            active_death_impulses: BTreeMap::new(),
            seen_dying_actor_ids: BTreeSet::new(),
            last_tactile_offset: viewmodel_tactile.sample(0.0),
            viewmodel_tactile,
            last_weapon_slot: None,
            last_weapon_family: WeaponFamily::Pistol,
            last_view_eye: None,
            last_view_rot: None,
            was_airborne: false,
            last_vertical_vel_uu_s: 0.0,
            atmosphere_elapsed_sec: 0.0,
            sanctuary_signs: None,
            coastal_plumes: None,
            wind_drift_snow: None,
            npc_idle_controllers: BTreeMap::new(),
            mortar_telegraph_cooldowns: BTreeMap::new(),
            prev_thrown_rocks: Vec::new(),
            surface_bullet_impacts_spawned: 0,
            elemental_muzzle_flashes_spawned: 0,
            boss_mortar_telegraphs_spawned: 0,
            flynt_fire_novas_spawned: 0,
            boulder_shatters_spawned: 0,
            last_air_absorption_lpf_hz: AIR_ABSORPTION_MAX_LPF_HZ,
            air_absorption_eval_count: 0,
            active_vehicle_engine_audio: None,
            last_vehicle_speed_uu: 0.0,
            last_vehicle_yaw_rad: None,
            ink_distance_profile: InkDistanceProfile::default(),
            ink_profile_dirty: true,
            pp_volume_blender: PostProcessVolumeBlender::default(),
            pp_blender_initialized: false,
            pp_aux_current: None,
            last_uploaded_pp_target: None,
            pp_blender_uploads: 0,
        }
    }

    /// Resets per-map `PostProcessVolumeBlender` transition state (called on map load, reload,
    /// or Fast Travel).
    pub fn reset_post_process_transition(&mut self) {
        self.pp_blender_initialized = false;
        self.pp_aux_current = None;
        self.last_uploaded_pp_target = None;
    }

    /// Updates [`Self::ink_distance_profile`] (sanitized) and flags it for GPU uniform sync.
    pub fn set_ink_distance_profile(&mut self, profile: InkDistanceProfile) {
        let clean = profile.sanitized();
        if clean != self.ink_distance_profile {
            self.ink_distance_profile = clean;
            self.ink_profile_dirty = true;
        }
    }

    /// Returns the active weapon's [`ViewmodelWeaponInertia`] tuning.
    pub const fn active_viewmodel_inertia(&self) -> ViewmodelWeaponInertia {
        viewmodel_family_inertia(self.last_weapon_family)
    }

    /// Steps Wave 21B locomotion blend, upper-body recoil additive, and viewmodel tactile motion
    /// from one live `Snapshot` (`#1425`; **UNVERIFIED**).
    pub fn step_anim_and_viewmodel(
        &mut self,
        snapshot: &Snapshot,
        view: Option<ViewPose>,
        active_family: WeaponFamily,
        dt_sec: f32,
    ) {
        let dt = if dt_sec.is_finite() && dt_sec > 0.0 {
            dt_sec.min(0.1)
        } else {
            0.0
        };
        let paused = snapshot.pause_menu.is_some() || snapshot.front_end_menu.is_some();

        // 1. Weapon class switch & equip tilt trigger.
        let slot_changed = snapshot.active_weapon_slot != self.last_weapon_slot;
        let family_changed = active_family != self.last_weapon_family;
        if family_changed {
            self.last_weapon_family = active_family;
            self.viewmodel_tactile
                .set_class(WeaponViewmodelClass::from_family(active_family));
        }
        if (slot_changed && snapshot.active_weapon_slot.is_some())
            || snapshot.arms_action == Some(crate::anim::arms::ArmsAction::Equip)
        {
            self.viewmodel_tactile.trigger_equip();
        }
        self.last_weapon_slot = snapshot.active_weapon_slot;

        // 2. Camera velocity & look-delta derivation (teleport-guarded).
        let mut forward_vel = 0.0f32;
        let mut strafe_vel = 0.0f32;
        let mut vertical_vel = 0.0f32;
        let mut look_delta_yaw_rad = 0.0f32;
        let mut look_delta_pitch_rad = 0.0f32;
        let mut landing_impact_uu_s = 0.0f32;
        let mut grounded = true;

        if let Some(v) = view
            && v.eye.iter().all(|c| c.is_finite())
        {
            if let Some(prev_eye) = self.last_view_eye
                && dt > 1e-5
                && !paused
            {
                let dx = f64::from(v.eye[0]) - f64::from(prev_eye[0]);
                let dy = f64::from(v.eye[1]) - f64::from(prev_eye[1]);
                let dz = f64::from(v.eye[2]) - f64::from(prev_eye[2]);
                let dist_sq = dx * dx + dy * dy + dz * dz;
                let guard = f64::from(DRAWER_VELOCITY_TELEPORT_GUARD_UU);
                if dist_sq.is_finite() && dist_sq <= guard * guard {
                    let inv_dt = 1.0 / f64::from(dt);
                    let vx = dx * inv_dt;
                    let vy = dy * inv_dt;
                    let vz = dz * inv_dt;
                    let [fwd, right, _] = rotator_axes(v.rotation);
                    forward_vel = (vx * fwd[0] + vy * fwd[1]) as f32;
                    strafe_vel = (vx * right[0] + vy * right[1]) as f32;
                    vertical_vel = vz as f32;
                    grounded = vertical_vel.abs() < 45.0;
                    if self.was_airborne && grounded && self.last_vertical_vel_uu_s < -60.0 {
                        landing_impact_uu_s = -self.last_vertical_vel_uu_s;
                    }
                    self.was_airborne = !grounded;
                    self.last_vertical_vel_uu_s = vertical_vel;
                } else {
                    self.was_airborne = false;
                    self.last_vertical_vel_uu_s = 0.0;
                }
            }
            if let Some(prev_rot) = self.last_view_rot
                && !paused
                && snapshot.matinee_director_camera.is_none()
            {
                look_delta_yaw_rad = rotator_delta_rad(prev_rot.yaw, v.rotation.yaw);
                look_delta_pitch_rad = rotator_delta_rad(prev_rot.pitch, v.rotation.pitch);
            }
            self.last_view_eye = Some(v.eye);
            self.last_view_rot = Some(v.rotation);
        }

        let crouching = snapshot.down_phase == crate::down::DownPhase::Alive
            && snapshot.down_camera.eye_height_uu.is_finite()
            && snapshot.down_camera.eye_height_uu < crate::down::STANDING_EYE_HEIGHT - 8.0;
        let max_speed = if snapshot.player_sprinting {
            NOMINAL_SPRINT_SPEED_UU_S
        } else {
            NOMINAL_WALK_SPEED_UU_S
        };

        // 3. Step 8-way locomotion blend state.
        if !paused && dt > 0.0 {
            self.last_locomotion_sample = self.locomotion.step(
                dt,
                forward_vel,
                strafe_vel,
                max_speed,
                snapshot.player_sprinting,
                crouching,
                grounded,
                vertical_vel,
            );
        } else {
            self.last_locomotion_sample = self.locomotion.sample();
        }

        // 4. Trigger & step upper-body recoil additive layer on live shots.
        let fired = snapshot.shot.is_some_and(|s| s.this_frame) || !snapshot.shot_vfx.is_empty();
        if fired && !paused {
            let (kb, pt, yw, rl) = recoil_impulse_for_weapon_family(active_family);
            self.recoil_additive.add_shot(kb, pt, yw, rl);
        }
        if !paused && dt > 0.0 {
            self.last_recoil_sample = self.recoil_additive.step(dt);
        } else {
            self.last_recoil_sample = self.recoil_additive.sample();
        }

        // 5. Step viewmodel tactile sway / inertia / landing dip / sprint tuck / equip tilt.
        let ads_blend = if snapshot.active_ads_blend.is_finite() {
            snapshot.active_ads_blend.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if !paused && dt > 0.0 {
            self.last_tactile_offset = self.viewmodel_tactile.step(ViewmodelTactileInput {
                dt,
                look_delta_yaw_rad,
                look_delta_pitch_rad,
                ads_blend,
                sprinting: snapshot.player_sprinting,
                is_firing: fired,
                landing_impact_uu_s,
            });
        } else {
            self.last_tactile_offset = self.viewmodel_tactile.sample(ads_blend);
        }
    }

    /// Triggers an explicit directional death-launch impulse for `actor_id` (bounded at
    /// [`MAX_ACTIVE_DEATH_IMPULSES`]; `#1425`; **UNVERIFIED**).
    pub fn trigger_death_impulse(
        &mut self,
        actor_id: &str,
        kind: DeathLaunchKind,
        hit_dir_world: [f32; 3],
        mass_kg: f32,
        damage_scale: f32,
    ) -> DeathImpulseState {
        let state = self
            .death_impulse_solver
            .solve(kind, hit_dir_world, mass_kg, damage_scale);
        if !self.active_death_impulses.contains_key(actor_id)
            && self.active_death_impulses.len() >= MAX_ACTIVE_DEATH_IMPULSES
            && let Some(oldest) = self.active_death_impulses.keys().next().cloned()
        {
            self.active_death_impulses.remove(&oldest);
        }
        self.active_death_impulses
            .insert(actor_id.to_string(), state);
        if self.seen_dying_actor_ids.len() >= MAX_SEEN_DYING_ACTOR_IDS
            && let Some(oldest) = self.seen_dying_actor_ids.iter().next().cloned()
        {
            self.seen_dying_actor_ids.remove(&oldest);
        }
        self.seen_dying_actor_ids.insert(actor_id.to_string());
        state
    }

    /// Detects newly dying actors in `actors` (entering [`StoryAnimRole::Death`]) and integrates
    /// all active [`DeathImpulseState`] physics trajectories by `dt_sec` (`#1425`; **UNVERIFIED**).
    pub fn step_death_impulses(
        &mut self,
        actors: &[StoryActorDrawInstance],
        view: Option<ViewPose>,
        weapon_family: WeaponFamily,
        vfx_element: Option<VfxElement>,
        melee_active: bool,
        dt_sec: f32,
    ) {
        let mut live_dying_ids = BTreeSet::new();
        for actor in actors {
            if !actor.visible || actor.matinee_driven {
                continue;
            }
            if actor.anim_role == StoryAnimRole::Death {
                live_dying_ids.insert(actor.id.as_str());
                if !self.seen_dying_actor_ids.contains(&actor.id) {
                    let hit_dir = if let Some(v) = view
                        && actor.feet_pos_uu.iter().all(|c| c.is_finite())
                        && v.eye.iter().all(|c| c.is_finite())
                    {
                        [
                            actor.feet_pos_uu[0] - v.eye[0],
                            actor.feet_pos_uu[1] - v.eye[1],
                            0.15,
                        ]
                    } else {
                        [1.0, 0.0, 0.0]
                    };
                    let kind = classify_death_launch_kind(weapon_family, vfx_element, melee_active);
                    let mass_kg = if actor.archetype.is_boss() {
                        180.0
                    } else {
                        crate::anim::death_impulse::DEFAULT_DEATH_MASS_KG
                    };
                    let _ = self.trigger_death_impulse(&actor.id, kind, hit_dir, mass_kg, 1.0);
                }
            } else {
                // Respawned/reset actor clears its old death impulse entry cleanly.
                self.seen_dying_actor_ids.remove(&actor.id);
                self.active_death_impulses.remove(&actor.id);
            }
        }
        if dt_sec.is_finite() && dt_sec > 0.0 {
            for state in self.active_death_impulses.values_mut() {
                self.death_impulse_solver.step(state, dt_sec);
            }
        }
        // Keep explicitly triggered impulses alive until settled or explicitly cleared;
        // prune only seen_dying_actor_ids for actors that vanished long ago if over cap.
        if self.seen_dying_actor_ids.len() > MAX_SEEN_DYING_ACTOR_IDS {
            self.seen_dying_actor_ids
                .retain(|id| live_dying_ids.contains(id.as_str()));
        }
    }

    /// Applies finite active death-launch offsets onto dying actors in `out` before GPU draw
    /// (`#1425`; **UNVERIFIED**).
    pub fn apply_death_impulses_to_draw_instances(&self, out: &mut [StoryActorDrawInstance]) {
        if self.active_death_impulses.is_empty() {
            return;
        }
        for inst in out {
            if !inst.visible || inst.matinee_driven || inst.anim_role != StoryAnimRole::Death {
                continue;
            }
            if let Some(state) = self.active_death_impulses.get(&inst.id)
                && state.is_finite()
            {
                inst.feet_pos_uu[0] += state.position_offset_uu[0];
                inst.feet_pos_uu[1] += state.position_offset_uu[1];
                inst.feet_pos_uu[2] += state.position_offset_uu[2].max(0.0);
                inst.yaw_rad += state.rotation_offset_rad[1];
            }
        }
    }

    /// Coordinates an active [`DeathImpulseState`] (such as `CryoShatter` shatter-dissolve ramp)
    /// with `#1406` [`crate::anim::gpu::SkinnedMesh`] dissolve & hit-flash parameters
    /// `(dissolve_vec4, hit_flash_vec4)` (**UNVERIFIED**).
    pub fn coordinate_death_impulse_with_skinned_fx(
        &self,
        actor_id: &str,
        base_dissolve: [f32; 4],
        base_hit_flash: [f32; 4],
    ) -> ([f32; 4], [f32; 4]) {
        let Some(state) = self.active_death_impulses.get(actor_id) else {
            return (base_dissolve, base_hit_flash);
        };
        let mut dissolve = base_dissolve;
        if state.shatter_requested && dissolve[3] <= 0.0 && state.elapsed_s.is_finite() {
            let progress = (state.elapsed_s / CRYO_SHATTER_DISSOLVE_DURATION_SEC).clamp(0.0, 1.0);
            if progress > 0.0 {
                dissolve = crate::anim::gpu::sanitize_dissolve_params(
                    progress,
                    CRYO_SHATTER_DISSOLVE_RGB,
                );
            }
        }
        (dissolve, base_hit_flash)
    }

    /// Evaluates Wave 21 living atmospheric profiles (`Sanctuary` 5 neon signs, `SouthernShelf`
    /// burning ship embers & Liar's Berg chimney smoke, and arctic `Ice_P` / `Glacial_P` /
    /// `SouthernShelf_P` ground-level wind-drift snow sheets) from `ambient_vfx` (or fallback
    /// elapsed + `weather_exposure` in headless runs; `#1427`; **UNVERIFIED**).
    pub fn step_atmosphere(
        &mut self,
        map_name: &str,
        ambient_vfx: Option<&AmbientVfxState>,
        weather_exposure: f32,
        dt_sec: f32,
    ) {
        if dt_sec.is_finite() && dt_sec > 0.0 {
            self.atmosphere_elapsed_sec =
                (self.atmosphere_elapsed_sec + dt_sec.min(0.25)).rem_euclid(86_400.0);
        }
        let fallback_shelter = if weather_exposure.is_finite() {
            (1.0 - weather_exposure.clamp(0.0, 1.0)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let elapsed = ambient_vfx
            .map(AmbientVfxState::elapsed)
            .filter(|t| t.is_finite() && *t >= 0.0)
            .unwrap_or(self.atmosphere_elapsed_sec);
        let shelter = ambient_vfx
            .map(AmbientVfxState::shelter_01)
            .filter(|s| s.is_finite())
            .unwrap_or(fallback_shelter);

        if is_sanctuary_map_name(map_name) {
            let signs = if let Some(amb) = ambient_vfx {
                amb.evaluate_all_sanctuary_signs()
            } else {
                let profiles = SanctuarySignFlickerProfile::all_sanctuary_signs();
                [
                    profiles[0].evaluate(elapsed),
                    profiles[1].evaluate(elapsed),
                    profiles[2].evaluate(elapsed),
                    profiles[3].evaluate(elapsed),
                    profiles[4].evaluate(elapsed),
                ]
            };
            self.sanctuary_signs = Some(signs);
        } else {
            self.sanctuary_signs = None;
        }

        if is_southern_shelf_map_name(map_name) {
            let ship_prof = CoastalEmberSmokeProfile::flynts_burning_ship();
            let chimney_prof = CoastalEmberSmokeProfile::liars_berg_chimney();
            let plumes = if let Some(amb) = ambient_vfx {
                (
                    amb.evaluate_coastal_plume(&ship_prof),
                    amb.evaluate_coastal_plume(&chimney_prof),
                )
            } else {
                (
                    ship_prof.evaluate(elapsed, shelter),
                    chimney_prof.evaluate(elapsed, shelter),
                )
            };
            self.coastal_plumes = Some(plumes);
        } else {
            self.coastal_plumes = None;
        }

        if let Some(drift_prof) = WindDriftSnowProfile::for_map(map_name) {
            let sample = if let Some(amb) = ambient_vfx {
                amb.evaluate_wind_drift_snow(&drift_prof)
            } else {
                drift_prof.evaluate(elapsed, shelter)
            };
            self.wind_drift_snow = Some(sample);
        } else {
            self.wind_drift_snow = None;
        }
    }

    /// Drives per-frame [`NpcIdleScheduleController`] state machines for all visible non-Matinee
    /// named story NPCs (10 canonical Sanctuary/Southern Shelf/Glacial NPCs) and applies their
    /// recommended stationary animation roles onto `story_actors` (`#1427`; **UNVERIFIED**).
    pub fn step_npc_idle_liveliness(
        &mut self,
        story_actors: &mut [StoryActorDrawInstance],
        player_eye_uu: Option<[f32; 3]>,
        dt_sec: f32,
    ) {
        let mut active_ids = BTreeSet::new();
        for inst in story_actors.iter_mut() {
            if !inst.visible || inst.matinee_driven || !is_story_npc_idle_archetype(inst.archetype)
            {
                continue;
            }
            active_ids.insert(inst.id.clone());
            if !self.npc_idle_controllers.contains_key(&inst.id) {
                if self.npc_idle_controllers.len() >= MAX_TRACKED_NPC_IDLE_CONTROLLERS
                    && let Some(oldest) = self.npc_idle_controllers.keys().next().cloned()
                {
                    self.npc_idle_controllers.remove(&oldest);
                }
                self.npc_idle_controllers
                    .insert(inst.id.clone(), NpcIdleScheduleController::new(inst.archetype));
            }
            if let Some(ctrl) = self.npc_idle_controllers.get_mut(&inst.id) {
                let _ = ctrl.step(dt_sec, inst.feet_pos_uu, inst.yaw_rad, player_eye_uu);
                ctrl.apply_to_draw_instance(inst);
            }
        }
        self.npc_idle_controllers
            .retain(|id, _| active_ids.contains(id));
    }

    /// Returns `(NpcIdleBehaviorState, NpcIdleGazeAngles)` for a tracked story NPC `actor_id`.
    pub fn npc_idle_state(&self, actor_id: &str) -> Option<(NpcIdleBehaviorState, NpcIdleGazeAngles)> {
        self.npc_idle_controllers
            .get(actor_id)
            .map(|c| (c.state(), c.gaze()))
    }

    /// Emits Wave 24 surface-typed bullet impact VFX (`spawn_surface_bullet_impact`) and records
    /// the dispatch counter (`#1449`; **UNVERIFIED**).
    pub fn dispatch_surface_bullet_impact(
        &mut self,
        vfx: &mut VfxState,
        pos: [f32; 3],
        normal: [f32; 3],
        surface: ImpactSurfaceKind,
    ) -> bool {
        if vfx.spawn_surface_bullet_impact(pos, normal, surface) {
            self.surface_bullet_impacts_spawned =
                self.surface_bullet_impacts_spawned.saturating_add(1);
            true
        } else {
            false
        }
    }

    /// Emits Wave 24 per-element muzzle flash VFX (`spawn_elemental_muzzle_flash`) and records
    /// the dispatch counter (`#1449`; **UNVERIFIED**).
    pub fn dispatch_elemental_muzzle_flash(
        &mut self,
        vfx: &mut VfxState,
        pos: [f32; 3],
        dir: [f32; 3],
        element: VfxElement,
    ) -> bool {
        if vfx.spawn_elemental_muzzle_flash(pos, dir, element) {
            self.elemental_muzzle_flashes_spawned =
                self.elemental_muzzle_flashes_spawned.saturating_add(1);
            true
        } else {
            false
        }
    }

    /// Emits Boom & Bewm's Wave 24 mortar landing telegraph ring
    /// (`spawn_boss_mortar_telegraph_ring`) and records the dispatch counter (`#1449`; **UNVERIFIED**).
    pub fn dispatch_boss_mortar_telegraph(
        &mut self,
        vfx: &mut VfxState,
        center: [f32; 3],
        radius_uu: f32,
        urgency_01: f32,
    ) -> bool {
        if vfx.spawn_boss_mortar_telegraph_ring(center, radius_uu, urgency_01) {
            self.boss_mortar_telegraphs_spawned =
                self.boss_mortar_telegraphs_spawned.saturating_add(1);
            true
        } else {
            false
        }
    }

    /// Emits Captain Flynt's Wave 24 360-degree fire-nova ring (`spawn_flynt_fire_nova_ring`)
    /// and records the dispatch counter (`#1449`; **UNVERIFIED**).
    pub fn dispatch_flynt_fire_nova(
        &mut self,
        vfx: &mut VfxState,
        center: [f32; 3],
        radius_uu: f32,
        intensity: f32,
    ) -> bool {
        if vfx.spawn_flynt_fire_nova_ring(center, radius_uu, intensity) {
            self.flynt_fire_novas_spawned = self.flynt_fire_novas_spawned.saturating_add(1);
            true
        } else {
            false
        }
    }

    /// Emits Bullymong hurled-boulder midair shatter VFX (`spawn_boulder_midair_shatter`) and
    /// records the dispatch counter (`#1449`; **UNVERIFIED**).
    pub fn dispatch_boulder_midair_shatter(
        &mut self,
        vfx: &mut VfxState,
        center: [f32; 3],
        incoming_dir: [f32; 3],
        scale: f32,
    ) -> bool {
        if vfx.spawn_boulder_midair_shatter(center, incoming_dir, scale) {
            self.boulder_shatters_spawned = self.boulder_shatters_spawned.saturating_add(1);
            true
        } else {
            false
        }
    }

    /// Drives live Boom & Bewm mortar telegraph rings from active [`CannonShellVisualSample`]s
    /// with per-shell cooldown throttling (`#1449`; **UNVERIFIED**).
    pub fn step_boss_mortar_telegraphs(
        &mut self,
        vfx: &mut VfxState,
        shells: &[CannonShellVisualSample],
        player_eye_z_uu: Option<f32>,
        dt_sec: f32,
    ) {
        let dt = if dt_sec.is_finite() && dt_sec > 0.0 {
            dt_sec.min(0.25)
        } else {
            0.0
        };
        for rem in self.mortar_telegraph_cooldowns.values_mut() {
            *rem = (*rem - dt).max(0.0);
        }
        let mut live_ids = BTreeSet::new();
        for shell in shells {
            if !shell.pos.iter().all(|c| c.is_finite()) || !shell.vel.iter().all(|c| c.is_finite()) {
                continue;
            }
            live_ids.insert(shell.id);
            let ready = self
                .mortar_telegraph_cooldowns
                .get(&shell.id)
                .is_none_or(|&rem| rem <= 0.0);
            if !ready {
                continue;
            }
            let ground_z = player_eye_z_uu
                .filter(|z| z.is_finite())
                .map_or(shell.pos[2] as f32, |ez| (ez - 140.0).min(shell.pos[2] as f32));
            let height_above = (shell.pos[2] as f32 - ground_z).max(0.0);
            let vz = shell.vel[2] as f32;
            // Predict short-horizon landing point (clamped 0..=1.2 s) and urgency in [0, 1].
            let t_imp = if vz < -30.0 {
                (height_above / (-vz)).clamp(0.0, 1.2)
            } else {
                (height_above / 450.0).clamp(0.0, 1.2)
            };
            let landing_center = [
                (shell.pos[0] + shell.vel[0] * f64::from(t_imp)) as f32,
                (shell.pos[1] + shell.vel[1] * f64::from(t_imp)) as f32,
                ground_z,
            ];
            let urgency_01 = (1.0 - t_imp / 1.2).clamp(0.0, 1.0);
            let radius = if shell.blast_radius_uu.is_finite() && shell.blast_radius_uu > 0.0 {
                shell.blast_radius_uu
            } else {
                crate::projectiles::BIG_BERTHA_BLAST_RADIUS_UU as f32
            };
            if self.dispatch_boss_mortar_telegraph(vfx, landing_center, radius, urgency_01) {
                if !self.mortar_telegraph_cooldowns.contains_key(&shell.id)
                    && self.mortar_telegraph_cooldowns.len() >= MAX_MORTAR_TELEGRAPH_COOLDOWNS
                    && let Some(&oldest) = self.mortar_telegraph_cooldowns.keys().next()
                {
                    self.mortar_telegraph_cooldowns.remove(&oldest);
                }
                self.mortar_telegraph_cooldowns
                    .insert(shell.id, MORTAR_TELEGRAPH_INTERVAL_SEC);
            }
        }
        self.mortar_telegraph_cooldowns
            .retain(|id, _| live_ids.contains(id));
    }

    /// Detects midair disappearance of Bullymong hurled boulders when shot/intercepted and spawns
    /// [`VfxState::spawn_boulder_midair_shatter`] (`#1449`; **UNVERIFIED**).
    pub fn track_thrown_rocks_for_midair_shatter(
        &mut self,
        vfx: &mut VfxState,
        current_rocks: &[ThrownRockVisualSample],
        player_fired_or_hit: bool,
    ) {
        if player_fired_or_hit && !self.prev_thrown_rocks.is_empty() {
            let prev = std::mem::take(&mut self.prev_thrown_rocks);
            for (prev_pos, prev_vel, prev_radius) in prev {
                let still_present = current_rocks.iter().any(|r| {
                    let dx = r.pos[0] as f32 - prev_pos[0];
                    let dy = r.pos[1] as f32 - prev_pos[1];
                    let dz = r.pos[2] as f32 - prev_pos[2];
                    let d2 = dx * dx + dy * dy + dz * dz;
                    d2.is_finite() && d2 <= 220.0 * 220.0
                });
                if !still_present {
                    let scale = (prev_radius / 22.0).clamp(0.6, 2.2);
                    let _ = self.dispatch_boulder_midair_shatter(vfx, prev_pos, prev_vel, scale);
                }
            }
        }
        self.prev_thrown_rocks.clear();
        for rock in current_rocks.iter().take(16) {
            let pos = [rock.pos[0] as f32, rock.pos[1] as f32, rock.pos[2] as f32];
            let vel = [rock.vel[0] as f32, rock.vel[1] as f32, rock.vel[2] as f32];
            if pos.iter().all(|c| c.is_finite()) && vel.iter().all(|c| c.is_finite()) {
                let rad = if rock.radius_uu.is_finite() && rock.radius_uu > 0.0 {
                    rock.radius_uu
                } else {
                    22.0
                };
                self.prev_thrown_rocks.push((pos, vel, rad));
            }
        }
    }

    /// Evaluates Wave 24 spatial air-absorption LPF cutoff (Hz) between `listener_eye` and
    /// `source_pos` (`#1447`; **UNVERIFIED**).
    pub fn evaluate_distance_air_absorption_lpf_hz(
        &mut self,
        listener_eye: [f32; 3],
        source_pos: [f32; 3],
    ) -> f32 {
        let dist_uu = if listener_eye.iter().all(|c| c.is_finite())
            && source_pos.iter().all(|c| c.is_finite())
        {
            let dx = f64::from(source_pos[0]) - f64::from(listener_eye[0]);
            let dy = f64::from(source_pos[1]) - f64::from(listener_eye[1]);
            let dz = f64::from(source_pos[2]) - f64::from(listener_eye[2]);
            sqrt_f64(dx * dx + dy * dy + dz * dz) as f32
        } else {
            f32::NAN
        };
        let hz = compute_distance_air_absorption_lpf_hz(dist_uu);
        self.last_air_absorption_lpf_hz = hz;
        self.air_absorption_eval_count = self.air_absorption_eval_count.saturating_add(1);
        hz
    }

    /// Updates live Wave 24 [`VehicleEngineAudioParams`] (`from_outrunner` / `from_bandit_technical`)
    /// from the active driving HUD snapshot, camera yaw turn rate, and `dt_sec` (`#1447`; **UNVERIFIED**).
    pub fn update_vehicle_engine_audio(
        &mut self,
        driving_hud: Option<&DrivingVehicleHudSnapshot>,
        view: Option<ViewPose>,
        dt_sec: f32,
    ) -> Option<VehicleEngineAudioParams> {
        let Some(hud) = driving_hud else {
            self.active_vehicle_engine_audio = None;
            self.last_vehicle_speed_uu = 0.0;
            self.last_vehicle_yaw_rad = None;
            return None;
        };
        let chassis_lc = hud.chassis_label.to_ascii_lowercase();
        let is_technical = chassis_lc.contains("technical") || chassis_lc.contains("bandit");
        let ref_max_speed = if is_technical {
            BANDIT_TECHNICAL_REF_MAX_SPEED_UU_S
        } else {
            OUTRUNNER_REF_MAX_SPEED_UU_S
        };
        let speed_uu = if hud.speed_uu.is_finite() {
            hud.speed_uu.max(0.0)
        } else {
            0.0
        };
        let speed_ratio_01 = (speed_uu / ref_max_speed).clamp(0.0, 1.0);
        let accel_bonus = if dt_sec.is_finite() && dt_sec > 1e-4 && speed_uu > self.last_vehicle_speed_uu {
            ((speed_uu - self.last_vehicle_speed_uu) / (ref_max_speed * dt_sec)).clamp(0.0, 0.5)
        } else {
            0.0
        };
        let throttle_01 = if hud.boost_active {
            1.0
        } else {
            (speed_ratio_01 * 0.85 + accel_bonus).clamp(0.0, 1.0)
        };
        let current_yaw_rad = view.map(|v| {
            let y = (f64::from(v.rotation.yaw) / ROTATOR_UNITS_PER_DEGREE).to_radians();
            if y.is_finite() { y as f32 } else { 0.0 }
        });
        let lateral_slip_01 = match (self.last_vehicle_yaw_rad, current_yaw_rad) {
            (Some(prev_y), Some(curr_y)) if dt_sec.is_finite() && dt_sec > 1e-4 => {
                let mut dy = (curr_y - prev_y).rem_euclid(std::f32::consts::TAU);
                if dy > std::f32::consts::PI {
                    dy -= std::f32::consts::TAU;
                }
                let yaw_rate = (dy.abs() / dt_sec).clamp(0.0, 4.0);
                ((yaw_rate / 2.5) * speed_ratio_01).clamp(0.0, 1.0)
            }
            _ => 0.0,
        };
        self.last_vehicle_speed_uu = speed_uu;
        self.last_vehicle_yaw_rad = current_yaw_rad;

        let params = if is_technical {
            VehicleEngineAudioParams::from_bandit_technical(
                speed_ratio_01,
                throttle_01,
                hud.boost_active,
                lateral_slip_01,
            )
        } else {
            VehicleEngineAudioParams::from_outrunner(
                speed_ratio_01,
                throttle_01,
                hud.boost_active,
                lateral_slip_01,
            )
        };
        self.active_vehicle_engine_audio = Some(params);
        Some(params)
    }

    /// Returns `(surface_impacts, elem_muzzles, mortar_telegraphs, flynt_novas, boulder_shatters)`.
    pub const fn wave24_vfx_counts(&self) -> (usize, usize, usize, usize, usize) {
        (
            self.surface_bullet_impacts_spawned,
            self.elemental_muzzle_flashes_spawned,
            self.boss_mortar_telegraphs_spawned,
            self.flynt_fire_novas_spawned,
            self.boulder_shatters_spawned,
        )
    }
}

/// ABA-safe `Weak`-liveness-pruned per-[`PlayDrawer`] Wave 21C–25C registry entry (**UNVERIFIED**).
pub(super) struct DrawerWave21Entry {
    owner: Weak<RefCell<PlayDrawReport>>,
    pub(super) state: Wave21To25DrawerState,
}

impl DrawerWave21Entry {
    fn new(report: &Rc<RefCell<PlayDrawReport>>) -> Self {
        Self {
            owner: Rc::downgrade(report),
            state: Wave21To25DrawerState::new(),
        }
    }

    fn is_live_for(&self, report: &Rc<RefCell<PlayDrawReport>>) -> bool {
        self.owner.strong_count() > 0 && std::ptr::eq(self.owner.as_ptr(), Rc::as_ptr(report))
    }
}

thread_local! {
    static WAVE21_25_DRAWER_STATE_MAP: RefCell<BTreeMap<usize, DrawerWave21Entry>> =
        const { RefCell::new(BTreeMap::new()) };
}

/// Mutably accesses (creating on first use and pruning dead `Weak` owners) the
/// [`Wave21To25DrawerState`] bound to `report`.
pub(super) fn with_wave21_25_drawer_mut<R>(
    report: &Rc<RefCell<PlayDrawReport>>,
    f: impl FnOnce(&mut Wave21To25DrawerState) -> R,
) -> R {
    let key = Rc::as_ptr(report) as usize;
    WAVE21_25_DRAWER_STATE_MAP.with(|map| {
        let mut guard = map.borrow_mut();
        guard.retain(|_, entry| entry.owner.strong_count() > 0);
        let needs_fresh = guard
            .get(&key)
            .is_none_or(|entry| !entry.is_live_for(report));
        if needs_fresh {
            guard.insert(key, DrawerWave21Entry::new(report));
        }
        if let Some(entry) = guard.get_mut(&key) {
            f(&mut entry.state)
        } else {
            let mut fallback = Wave21To25DrawerState::new();
            f(&mut fallback)
        }
    })
}

/// Immutably inspects the live [`Wave21To25DrawerState`] bound to `report`, if initialized.
pub(super) fn with_wave21_25_drawer_ref<R>(
    report: &Rc<RefCell<PlayDrawReport>>,
    f: impl FnOnce(Option<&Wave21To25DrawerState>) -> R,
) -> R {
    let key = Rc::as_ptr(report) as usize;
    WAVE21_25_DRAWER_STATE_MAP.with(|map| {
        let guard = map.borrow();
        let live = guard
            .get(&key)
            .filter(|entry| entry.is_live_for(report))
            .map(|entry| &entry.state);
        f(live)
    })
}

/// Number of live (non-dropped) per-drawer Wave 21C–25C state entries on the current thread
/// after pruning dead `Weak` owners (**UNVERIFIED** diagnostic helper).
pub(super) fn live_wave21_25_drawer_state_entries() -> usize {
    WAVE21_25_DRAWER_STATE_MAP.with(|map| {
        let mut guard = map.borrow_mut();
        guard.retain(|_, entry| entry.owner.strong_count() > 0);
        guard.len()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compose_viewmodel_feel_for_arms_mode_suppresses_tactile_for_native_arms() {
        let base_feel = ([-1.2, 0.35, -0.6], [0.02, -0.015, 0.008]);
        let sprint_tactile = ViewmodelTactileOffset {
            pos_uu: [-1.5, -2.0, -3.2],
            rot_rad: [-0.22, 0.08, 0.21],
            sprint_tuck_01: 1.0,
            ..ViewmodelTactileOffset::default()
        };
        let equip_tactile = ViewmodelTactileOffset {
            pos_uu: [-2.0, 0.5, -5.0],
            rot_rad: [-0.34, -0.05, 0.21],
            equip_tilt_01: 1.0,
            ..ViewmodelTactileOffset::default()
        };
        let recoil = RecoilAdditiveSample {
            kickback_uu: 5.5,
            pitch_rad: 0.14,
            yaw_rad: 0.025,
            roll_rad: 0.045,
        };

        // Native arms mode (`true`) suppresses tactile sprint/equip pitch, roll, duplicate sway,
        // and duplicate recoil kick while preserving `base_feel`.
        let native_sprint =
            compose_viewmodel_feel_for_arms_mode(base_feel, sprint_tactile, recoil, true);
        let native_equip =
            compose_viewmodel_feel_for_arms_mode(base_feel, equip_tactile, recoil, true);
        let expected_base = clamp_viewmodel_offset_near_plane_safe(base_feel.0, base_feel.1);
        assert_eq!(
            native_sprint, expected_base,
            "native arms must suppress -0.22 rad sprint tactile & duplicate recoil"
        );
        assert_eq!(
            native_equip, expected_base,
            "native arms must suppress -0.34 rad equip tactile & duplicate recoil"
        );

        // Non-finite and extreme `base_feel` in native mode still sanitize and clamp cleanly.
        let extreme_native = compose_viewmodel_feel_for_arms_mode(
            ([-999.0, f32::NAN, 999.0], [f32::INFINITY, -99.0, f32::NAN]),
            sprint_tactile,
            recoil,
            true,
        );
        assert!(extreme_native.0.iter().all(|v| v.is_finite()));
        assert!(extreme_native.1.iter().all(|v| v.is_finite()));
        assert_eq!(
            extreme_native.0[0],
            crate::viewmodel::VIEWMODEL_MIN_FORWARD_OFFSET_UU
        );
        assert_eq!(extreme_native.1[0], 0.0);

        // Procedural arms mode (`false`) delegates to `compose_viewmodel_feel_with_tactile`,
        // preserving tactile sprint/equip pitch, roll, and recoil feel.
        let proc_sprint =
            compose_viewmodel_feel_for_arms_mode(base_feel, sprint_tactile, recoil, false);
        let direct_sprint =
            compose_viewmodel_feel_with_tactile(base_feel, sprint_tactile, recoil);
        assert_eq!(proc_sprint, direct_sprint);
        assert!(
            proc_sprint.1[0] < -0.10,
            "procedural arms mode must preserve tactile sprint pitch, got {:?}",
            proc_sprint.1[0]
        );

        let proc_equip =
            compose_viewmodel_feel_for_arms_mode(base_feel, equip_tactile, recoil, false);
        let direct_equip = compose_viewmodel_feel_with_tactile(base_feel, equip_tactile, recoil);
        assert_eq!(proc_equip, direct_equip);
        assert!(
            proc_equip.1[0] < -0.20,
            "procedural arms mode must preserve tactile equip pitch, got {:?}",
            proc_equip.1[0]
        );
    }
}
