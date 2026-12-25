//! Windowed `PlayDrawer` rendering, scene draw loop, viewmodels, VFX, and inspect layer.
//! Extracted from `play.rs` without behaviour change (AI-assisted (Antigravity / Gemini 4 Neon)).
//!
//! Lane PERF-UI-HUD-THROTTLE (AI-assisted (Antigravity / Gemini 4 Neon)): skips redundant per-frame
//! static dynamic-light sorting/re-uploading when the camera moves `<= DYNAMIC_LIGHT_REUPLOAD_MOVE_UU`
//! with no transient combat lights, adds zero-alloc fast paths in `encode`, and adds opt-in
//! `OW_PERF_LOG=1` per-60-frame timing summaries (**UNVERIFIED** host performance heuristics).
//!
//! Lane PERF-R2-WIRE-IGPU-AND-RAM (AI-assisted (Antigravity / Gemini 4 Neon)): wires the real wgpu
//! adapter [`wgpu::DeviceType`] (with optional `OW_GPU_PROFILE` override) into
//! [`SceneRenderer::configure_for_device_type`], drops upload-only texture/plan/LUT buffers immediately
//! inside [`PlayDrawer::attach`] before gameplay frame 1, and adds `prewarm_ms` / `other_ms` to
//! `OW_PERF_LOG=1` (**UNVERIFIED** host performance heuristics).

use std::sync::OnceLock;

use ow_core::fmt::fmt_f;
use ow_assets::story_cast::StoryAnimRole;

use super::*;

use crate::hud_movie::{HudMinimapIcon, HudMinimapIconKind, HudMinimapState};

/// Converts a live [`MinimapOverlayState`] snapshot into the typed [`HudMinimapState`] consumed
/// by [`crate::hud_movie::Bl2HudDriver`] (`p1.minimapEcho.minimap`).
fn hud_minimap_state_from_overlay(mm: &MinimapOverlayState) -> HudMinimapState {
    let icons = mm
        .blips
        .iter()
        .filter_map(|blip| {
            let x = f64::from(blip.world_pos[0]);
            let y = f64::from(blip.world_pos[1]);
            if !x.is_finite() || !y.is_finite() {
                return None;
            }
            let kind = match blip.kind {
                MinimapBlipKind::MissionObjective => HudMinimapIconKind::Objective,
                MinimapBlipKind::Enemy => HudMinimapIconKind::Enemy,
                MinimapBlipKind::FriendlyNpc | MinimapBlipKind::TurretOrCompanion => {
                    HudMinimapIconKind::Ally
                }
                _ => return None,
            };
            Some(HudMinimapIcon { kind, x, y })
        })
        .collect();
    HudMinimapState {
        player_x: f64::from(mm.player_pos[0]),
        player_y: f64::from(mm.player_pos[1]),
        yaw_deg: f64::from(mm.player_yaw_rad).to_degrees(),
        icons,
    }
}

/// Minimum camera translation in UE3 uu before re-sorting and re-uploading static dynamic lights
/// when no transient combat lights are active or just expired (**UNVERIFIED** host performance
/// heuristic; lane PERF-UI-HUD-THROTTLE).
pub(super) const DYNAMIC_LIGHT_REUPLOAD_MOVE_UU: f32 = 24.0;

/// Rolling window size in frames for opt-in `OW_PERF_LOG=1` frame breakdown summaries.
const PERF_LOG_WINDOW_FRAMES: u32 = 60;

/// Returns `true` when `OW_PERF_LOG=1` is set in the process environment (checked once via
/// [`OnceLock`] so unset runs pay zero syscalls and zero overhead).
fn perf_log_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("OW_PERF_LOG")
            .ok()
            .is_some_and(|v| v.trim() == "1")
    })
}

/// Returns `true` when [`PlayDrawer`] should re-run `merge_frame_dynamic_lights` and re-upload the
/// GPU dynamic-light uniform buffer for `eye` (**UNVERIFIED** host performance heuristic).
pub(super) fn should_reupload_dynamic_lights(
    has_static_lights: bool,
    has_transient_lights: bool,
    last_eye: Option<[f32; 3]>,
    last_had_transient: bool,
    eye: [f32; 3],
) -> bool {
    // Empty fast-path: zero static lights and no active/just-ended transient lights.
    if !has_static_lights && !has_transient_lights && !last_had_transient {
        return false;
    }
    // Transient combat lights (muzzle flash, elemental burst, Phaselock orb) appearing, active, or
    // just expired always upload immediately.
    if has_transient_lights || last_had_transient {
        return true;
    }
    // First frame with static lights always uploads nearest lights around spawn.
    let Some(prev) = last_eye else {
        return true;
    };
    if !eye.iter().all(|c| c.is_finite()) || !prev.iter().all(|c| c.is_finite()) {
        return true;
    }
    let dx = f64::from(eye[0]) - f64::from(prev[0]);
    let dy = f64::from(eye[1]) - f64::from(prev[1]);
    let dz = f64::from(eye[2]) - f64::from(prev[2]);
    let dist_sq = dx * dx + dy * dy + dz * dz;
    let threshold = f64::from(DYNAMIC_LIGHT_REUPLOAD_MOVE_UU);
    !dist_sq.is_finite() || dist_sq > threshold * threshold
}

// ------------------------------------------------------------------------------------------------
// Wave G2-2 helpers: surface impacts, 240+ FPS interpolation, WorldSkeletalPropLayer + Sm3Skinned,
// 3D tumbling boulders, 3D ClaptrapEye pickup, and zero-hitch async weapon visual worker.
// ------------------------------------------------------------------------------------------------

/// Maps the active floor/hit [`crate::audio::FootstepSurface`] (and optional hit surface/material
/// hint) to a matching [`crate::vfx::ImpactSurfaceKind`] and [`crate::vfx::ImpactDecalKind`] so
/// bullets hitting snow produce snow puffs + ice cracks while bullets hitting metal surfaces
/// (e.g. Claptrap's Place cabinet/floors) produce metallic sparks + bullet holes (**UNVERIFIED**).
pub fn classify_impact_surface_and_decal(
    hit_surface_hint: Option<&str>,
    footstep_surface: crate::audio::FootstepSurface,
    map_name: &str,
) -> (crate::vfx::ImpactSurfaceKind, crate::vfx::ImpactDecalKind) {
    let resolved = hit_surface_hint
        .and_then(crate::audio::cues::try_classify_footstep_surface)
        .unwrap_or(footstep_surface);
    let surface = match resolved {
        crate::audio::FootstepSurface::Snow => crate::vfx::ImpactSurfaceKind::Snow,
        crate::audio::FootstepSurface::Ice => crate::vfx::ImpactSurfaceKind::Ice,
        crate::audio::FootstepSurface::Metal => crate::vfx::ImpactSurfaceKind::Metal,
        crate::audio::FootstepSurface::Wood => crate::vfx::ImpactSurfaceKind::Wood,
        crate::audio::FootstepSurface::Dirt | crate::audio::FootstepSurface::Water => {
            crate::vfx::ImpactSurfaceKind::Stone
        }
        crate::audio::FootstepSurface::Concrete => {
            let map_lc = map_name.to_ascii_lowercase();
            if map_lc.contains("glacial")
                || map_lc.contains("southernshelf")
                || map_lc.starts_with("ice")
            {
                crate::vfx::ImpactSurfaceKind::Snow
            } else {
                crate::vfx::ImpactSurfaceKind::Stone
            }
        }
    };
    let decal = surface
        .default_decal_kind()
        .unwrap_or(crate::vfx::ImpactDecalKind::BulletHole);
    (surface, decal)
}

/// Shortest-arc angular interpolation (radians) for enemy / story actor yaw across 60 Hz sim ticks.
fn lerp_angle_rad(a: f32, b: f32, alpha: f32) -> f32 {
    if !a.is_finite() || !b.is_finite() {
        return if b.is_finite() { b } else { 0.0 };
    }
    let t = alpha.clamp(0.0, 1.0);
    let tau = std::f32::consts::TAU;
    let mut diff = (b - a).rem_euclid(tau);
    if diff > std::f32::consts::PI {
        diff -= tau;
    }
    a + diff * t
}

fn lerp_f32(a: f32, b: f32, alpha: f32) -> f32 {
    if !a.is_finite() || !b.is_finite() {
        return if b.is_finite() { b } else { 0.0 };
    }
    let t = alpha.clamp(0.0, 1.0);
    a + (b - a) * t
}

fn lerp_vec3(a: [f32; 3], b: [f32; 3], alpha: f32) -> [f32; 3] {
    [
        lerp_f32(a[0], b[0], alpha),
        lerp_f32(a[1], b[1], alpha),
        lerp_f32(a[2], b[2], alpha),
    ]
}

/// Maximum per-tick translation (uu) over which an actor interpolates smoothly; larger jumps
/// snap immediately so spawns, teleports, and Matinee cuts never streak across the level.
const RENDER_INTERP_TELEPORT_GUARD_UU: f32 = 512.0;

/// Simulation tick duration (60 Hz) used to compute sub-tick render interpolation `alpha`.
const RENDER_INTERP_SIM_TICK_SEC: f32 = 1.0 / 60.0;

/// 240+ FPS render-frame interpolator bridging 60 Hz simulation ticks cleanly across `weapon_feel`,
/// `ads_blend`, `effective_fov`, and story/enemy actor `[feet_pos_uu, yaw_rad]` (**UNVERIFIED**).
#[derive(Debug, Clone, Default)]
pub struct RenderFrameInterpolator {
    last_sim_time: Option<Duration>,
    render_elapsed_since_sim: f32,
    prev_feel_offset: ([f32; 3], [f32; 3]),
    curr_feel_offset: ([f32; 3], [f32; 3]),
    prev_ads_blend: f32,
    curr_ads_blend: f32,
    prev_effective_fov_deg: Option<f32>,
    curr_effective_fov_deg: Option<f32>,
    prev_actor_poses: std::collections::BTreeMap<String, ([f32; 3], f32)>,
    curr_actor_poses: std::collections::BTreeMap<String, ([f32; 3], f32)>,
}

impl RenderFrameInterpolator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records the latest simulation snapshot targets, advancing `prev <- curr` whenever
    /// `sim_time` advances and resetting sub-tick accumulator `render_elapsed_since_sim`.
    pub fn record_snapshot(
        &mut self,
        sim_time: Duration,
        feel_offset: ([f32; 3], [f32; 3]),
        ads_blend: f32,
        effective_fov_deg: Option<f32>,
        actors: &[crate::story_actors::StoryActorDrawInstance],
    ) {
        let sim_advanced = self.last_sim_time.is_some_and(|prev| sim_time > prev);
        let reset_sample = self.last_sim_time.is_none_or(|prev| sim_time < prev);
        if reset_sample {
            self.prev_feel_offset = feel_offset;
            self.curr_feel_offset = feel_offset;
            self.prev_ads_blend = ads_blend;
            self.curr_ads_blend = ads_blend;
            self.prev_effective_fov_deg = effective_fov_deg;
            self.curr_effective_fov_deg = effective_fov_deg;
            self.prev_actor_poses.clear();
            self.curr_actor_poses.clear();
            for a in actors {
                if a.visible && a.feet_pos_uu.iter().all(|c| c.is_finite()) && a.yaw_rad.is_finite() {
                    self.prev_actor_poses
                        .insert(a.id.clone(), (a.feet_pos_uu, a.yaw_rad));
                    self.curr_actor_poses
                        .insert(a.id.clone(), (a.feet_pos_uu, a.yaw_rad));
                }
            }
            self.last_sim_time = Some(sim_time);
            self.render_elapsed_since_sim = 0.0;
            return;
        }
        if sim_advanced {
            self.prev_feel_offset = self.curr_feel_offset;
            self.prev_ads_blend = self.curr_ads_blend;
            self.prev_effective_fov_deg = self.curr_effective_fov_deg;
            std::mem::swap(&mut self.prev_actor_poses, &mut self.curr_actor_poses);
            self.curr_actor_poses.clear();
            self.render_elapsed_since_sim = 0.0;
            self.last_sim_time = Some(sim_time);
        }
        self.curr_feel_offset = feel_offset;
        self.curr_ads_blend = ads_blend;
        self.curr_effective_fov_deg = effective_fov_deg;
        self.curr_actor_poses.clear();
        for a in actors {
            if a.visible && a.feet_pos_uu.iter().all(|c| c.is_finite()) && a.yaw_rad.is_finite() {
                self.curr_actor_poses
                    .insert(a.id.clone(), (a.feet_pos_uu, a.yaw_rad));
            }
        }
    }

    /// Advances the render-frame clock by `dt_sec` and returns the clamped sub-tick interpolation
    /// factor `alpha` in `[0.0, 1.0]` (`1.0` when `dt_sec == 0.0` or paused).
    pub fn advance_render_dt(&mut self, dt_sec: f32, paused: bool) -> f32 {
        if paused || !dt_sec.is_finite() || dt_sec <= 0.0 {
            return 1.0;
        }
        self.render_elapsed_since_sim =
            (self.render_elapsed_since_sim + dt_sec.min(0.25)).min(RENDER_INTERP_SIM_TICK_SEC);
        (self.render_elapsed_since_sim / RENDER_INTERP_SIM_TICK_SEC).clamp(0.0, 1.0)
    }

    /// Returns interpolated `(feel_offset, ads_blend, effective_fov_deg)` at `alpha` (`0.0..=1.0`).
    pub fn sample_camera_and_viewmodel(
        &self,
        alpha: f32,
        base_fov_deg: f64,
    ) -> (([f32; 3], [f32; 3]), f32, Option<f32>) {
        let t = if alpha.is_finite() {
            alpha.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let feel = (
            lerp_vec3(self.prev_feel_offset.0, self.curr_feel_offset.0, t),
            lerp_vec3(self.prev_feel_offset.1, self.curr_feel_offset.1, t),
        );
        let ads = lerp_f32(self.prev_ads_blend, self.curr_ads_blend, t).clamp(0.0, 1.0);
        let fov = match (self.prev_effective_fov_deg, self.curr_effective_fov_deg) {
            (Some(a), Some(b)) => Some(lerp_f32(a, b, t)),
            (None, Some(b)) => Some(lerp_f32(base_fov_deg as f32, b, t)),
            (Some(a), None) => Some(lerp_f32(a, base_fov_deg as f32, t)),
            (None, None) => None,
        };
        (feel, ads, fov)
    }

    /// Writes interpolated story/enemy actor instances into `out` at `alpha` (`0.0..=1.0`),
    /// guarding against teleports (`> 512 uu`) and Matinee cuts.
    pub fn sample_story_actors(
        &self,
        src: &[crate::story_actors::StoryActorDrawInstance],
        alpha: f32,
        out: &mut Vec<crate::story_actors::StoryActorDrawInstance>,
    ) {
        out.clear();
        out.reserve(src.len());
        let t = if alpha.is_finite() {
            alpha.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let guard_sq = RENDER_INTERP_TELEPORT_GUARD_UU * RENDER_INTERP_TELEPORT_GUARD_UU;
        for inst in src {
            let mut copy = inst.clone();
            if inst.visible
                && !inst.matinee_driven
                && t < 0.999
                && let Some(&(prev_pos, prev_yaw)) = self.prev_actor_poses.get(&inst.id)
            {
                let dx = inst.feet_pos_uu[0] - prev_pos[0];
                let dy = inst.feet_pos_uu[1] - prev_pos[1];
                let dz = inst.feet_pos_uu[2] - prev_pos[2];
                let dist_sq = dx * dx + dy * dy + dz * dz;
                if dist_sq.is_finite() && dist_sq <= guard_sq {
                    copy.feet_pos_uu = lerp_vec3(prev_pos, inst.feet_pos_uu, t);
                    copy.yaw_rad = lerp_angle_rad(prev_yaw, inst.yaw_rad, t);
                }
            }
            out.push(copy);
        }
    }
}

/// Returns `true` when an actor or skeletal mesh path represents a rotating fan mesh (such as
/// Claptrap's Place overhead fan hidden during the Eye-Rip cinematic via `Snapshot::hide_rotating_fan`).
pub fn is_rotating_fan_name(name: &str) -> bool {
    let lc = name.to_ascii_lowercase();
    lc.contains("rotatingfan") || lc.contains("rotating_fan") || lc.contains("fanblade") || lc.contains("ceilingfan")
}

fn has_delimited_token(text_lc: &str, token: &str) -> bool {
    text_lc
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| part == token)
}

/// Returns `true` when a placed `SkeletalMeshActor` is an interactive loot container or story
/// character/creature pawn already rendered by `LootContainerMeshLayer` or `StoryActorLayer`
/// (preserving environment skeletal props like Bullymong den holes and cloth banners!).
pub fn is_excluded_world_skeletal_prop(actor_path: &str, skeletal_mesh: &str) -> bool {
    let mesh_lc = skeletal_mesh.to_ascii_lowercase();
    let actor_lc = actor_path.to_ascii_lowercase();
    let mesh_leaf = mesh_lc.rsplit('.').next().unwrap_or(&mesh_lc);

    // Whole underscore/dot-delimited den-hole / tunnel tokens on `mesh_lc` only (never raw
    // substrings and never actor-path tokens, so `Skel_GoldenChest`, `Skel_WoodenCrate`,
    // `Skel_Warden`, and creature `Skel_Bullymong` actors near a den are NEVER mis-allowed).
    let is_mesh_den_hole_token = has_delimited_token(&mesh_lc, "den")
        || has_delimited_token(&mesh_lc, "denhole")
        || has_delimited_token(&mesh_lc, "hole")
        || has_delimited_token(&mesh_lc, "tunnel");

    // Check EXCLUDED_MESH_TOKENS first so loot containers & story pawns are never accidentally
    // allowed by substring collisions (e.g. `golden` != `den`, `wooden` != `den`, `warden` != `den`).
    const EXCLUDED_MESH_TOKENS: &[&str] = &[
        "skel_bullymongpile",
        "bullymongpile",
        "skel_treasurechest",
        "skel_goldenchest",
        "goldenchest",
        "skel_woodencrate",
        "woodencrate",
        "skel_hyperionchest",
        "skel_dahlchest",
        "skel_hyperionammolocker",
        "skel_storagelocker",
        "skel_cardboardbox",
        "skel_cashbox",
        "skel_dumpster",
        "skel_mailbox",
        "skel_strongbox",
        "skel_toilet",
        "skel_hyperionmisclocker",
        "skel_hyperion_misc",
        "skel_claptrap",
        "skel_primalbeast",
        "skel_knuckledragger",
        "skel_warden",
        "skel_siren",
        "skel_roland",
        "skel_lilith",
        "skel_marcus",
        "skel_moxxi",
        "skel_scooter",
        "skel_zed",
        "skel_mordecai",
        "skel_hammerlock",
    ];
    if EXCLUDED_MESH_TOKENS
        .iter()
        .any(|tok| mesh_lc.contains(tok) || actor_lc.contains(tok))
    {
        return true;
    }
    // Exclude creature `skel_bullymong` pawns while still preserving explicit den-hole meshes
    // such as `Skel_Bullymong_DenHole` (matched strictly on delimited `mesh_lc` tokens above).
    (mesh_leaf == "skel_bullymong" || mesh_lc.contains("skel_bullymong")) && !is_mesh_den_hole_token
}

/// Filters already-decoded [`DecodedWorldSkeletalProp`]s against live world container and story
/// actor positions (used when background `world_map_extras_handle` finishes ingesting in `encode()`).
pub fn filter_decoded_world_skeletal_props_against_positions(
    props: &mut Vec<DecodedWorldSkeletalProp>,
    exclude_positions_uu: &[[f32; 3]],
    proximity_uu: f32,
) {
    if exclude_positions_uu.is_empty() || !proximity_uu.is_finite() || proximity_uu <= 0.0 {
        return;
    }
    let prox_sq = f64::from(proximity_uu) * f64::from(proximity_uu);
    props.retain(|prop| {
        let origin = prop.placement.world_affine.translation;
        !exclude_positions_uu.iter().any(|pos| {
            let dx = origin[0] - f64::from(pos[0]);
            let dy = origin[1] - f64::from(pos[1]);
            let dz = origin[2] - f64::from(pos[2]);
            let d2 = dx * dx + dy * dy + dz * dz;
            d2.is_finite() && d2 <= prox_sq
        })
    });
}

/// Filters and deduplicates extracted [`ow_assets::scene::SkeletalActorPlacement`]s for
/// [`WorldSkeletalPropLayer`]: drops hidden actors, excludes interactive loot containers and
/// story character pawns (avoiding double-draw), drops placements within `proximity_uu` of any
/// excluded dynamic anchor position, and removes duplicate `(mesh, rounded_origin)` entries.
pub fn deduplicate_world_skeletal_placements(
    placements: Vec<ow_assets::scene::SkeletalActorPlacement>,
    exclude_positions_uu: &[[f32; 3]],
    proximity_uu: f32,
) -> Vec<ow_assets::scene::SkeletalActorPlacement> {
    let prox_sq = if proximity_uu.is_finite() && proximity_uu > 0.0 {
        f64::from(proximity_uu) * f64::from(proximity_uu)
    } else {
        0.0
    };
    let mut seen_keys = std::collections::BTreeSet::new();
    let mut seen_mesh_pos = std::collections::BTreeSet::new();
    let mut out = Vec::with_capacity(placements.len());
    for p in placements {
        if p.hidden.hidden_game || p.hidden.owner_hidden {
            continue;
        }
        if !p.world_affine.is_finite() {
            continue;
        }
        if is_excluded_world_skeletal_prop(&p.actor_path, &p.skeletal_mesh) {
            continue;
        }
        let origin = p.world_affine.translation;
        if prox_sq > 0.0 {
            let near_excluded = exclude_positions_uu.iter().any(|pos| {
                let dx = origin[0] - f64::from(pos[0]);
                let dy = origin[1] - f64::from(pos[1]);
                let dz = origin[2] - f64::from(pos[2]);
                let d2 = dx * dx + dy * dy + dz * dz;
                d2.is_finite() && d2 <= prox_sq
            });
            if near_excluded {
                continue;
            }
        }
        if !seen_keys.insert(p.key) {
            continue;
        }
        let q = (
            p.skeletal_mesh.to_ascii_lowercase(),
            (origin[0].round() as i64),
            (origin[1].round() as i64),
            (origin[2].round() as i64),
        );
        if !seen_mesh_pos.insert(q) {
            continue;
        }
        out.push(p);
    }
    out
}

/// CPU-decoded world skeletal prop instance ready for GPU upload into [`WorldSkeletalPropLayer`].
#[derive(Debug, Clone)]
pub struct DecodedWorldSkeletalProp {
    pub placement: ow_assets::scene::SkeletalActorPlacement,
    pub mesh: ow_assets::skeletal::SkeletalMesh,
    pub normals: Vec<[f32; 3]>,
    pub section_sm3: Vec<Option<crate::draw::Sm3MaterialData>>,
    pub section_diffuse_textures: Vec<Option<ow_assets::texture::TextureAsset>>,
    pub is_rotating_fan: bool,
}

fn u32_slice_to_le_bytes(data: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() * 4);
    for &v in data {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn mat4_from_affine(aff: &ow_assets::placement::Affine) -> Mat4 {
    Mat4 {
        cols: [
            [aff.rows[0][0] as f32, aff.rows[1][0] as f32, aff.rows[2][0] as f32, 0.0],
            [aff.rows[0][1] as f32, aff.rows[1][1] as f32, aff.rows[2][1] as f32, 0.0],
            [aff.rows[0][2] as f32, aff.rows[1][2] as f32, aff.rows[2][2] as f32, 0.0],
            [
                aff.translation[0] as f32,
                aff.translation[1] as f32,
                aff.translation[2] as f32,
                1.0,
            ],
        ],
    }
}

fn compute_skeletal_smooth_normals(mesh: &ow_assets::skeletal::SkeletalMesh) -> Vec<[f32; 3]> {
    let mut accum = vec![[0.0f64; 3]; mesh.vertices.len()];
    for tri in mesh.indices.chunks_exact(3) {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if i0 >= mesh.vertices.len() || i1 >= mesh.vertices.len() || i2 >= mesh.vertices.len() {
            continue;
        }
        let p0 = mesh.vertices[i0].position;
        let p1 = mesh.vertices[i1].position;
        let p2 = mesh.vertices[i2].position;
        let e1 = [
            f64::from(p1[0] - p0[0]),
            f64::from(p1[1] - p0[1]),
            f64::from(p1[2] - p0[2]),
        ];
        let e2 = [
            f64::from(p2[0] - p0[0]),
            f64::from(p2[1] - p0[1]),
            f64::from(p2[2] - p0[2]),
        ];
        let n = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        if n.iter().all(|c| c.is_finite()) {
            for idx in [i0, i1, i2] {
                accum[idx][0] += n[0];
                accum[idx][1] += n[1];
                accum[idx][2] += n[2];
            }
        }
    }
    accum
        .into_iter()
        .map(|a| {
            let len = ow_core::num::sqrt_f64(a[0] * a[0] + a[1] * a[1] + a[2] * a[2]);
            if len.is_finite() && len > 1e-6 {
                [(a[0] / len) as f32, (a[1] / len) as f32, (a[2] / len) as f32]
            } else {
                [0.0, 0.0, 1.0]
            }
        })
        .collect()
}

/// CPU-decoded `Skel_BullymongPile` mesh + cooked glowing cyan SM3 section materials ready to bind
/// via [`SceneRenderer::build_sm3_skinned_runtime`] (with atomic fallback to `LootContainerMeshLayer`).
#[derive(Debug, Clone)]
pub struct DecodedSm3BullymongPile {
    pub mesh: ow_assets::skeletal::SkeletalMesh,
    pub normals: Vec<[f32; 3]>,
    pub section_sm3: Vec<Option<crate::draw::Sm3MaterialData>>,
    pub texture_cache: ow_core::DetMap<String, (u32, u32, Vec<u8>)>,
}

/// Background map-extras payload decoded off the render thread for `PlayDrawer`:
/// environment skeletal props (den holes, banners), `Skel_BullymongPile` SM3 shader data,
/// story-actor SM3 probe materials, 3D `AkAmbientSound` placements, cooked `ClaptrapEye` mesh,
/// dynamic actor placement index (`InterpActor_30` etc.), cooked map soundscape
/// (`WillowReplicatedAmbientSound` + `WwiseSoundVolume`), cooked Cascade SubUV weather textures,
/// and cooked `WillowSkelControl_LookAtActor` specs (Wave A2-1; **UNVERIFIED**).
pub struct LoadedWorldMapExtras {
    pub skeletal_props: Vec<DecodedWorldSkeletalProp>,
    pub sm3_bullymong_pile: Option<DecodedSm3BullymongPile>,
    pub sm3_texture_cache: ow_core::DetMap<String, (u32, u32, Vec<u8>)>,
    pub ambient_sounds: Vec<ow_assets::scene::AmbientSoundPlacement>,
    pub claptrap_eye_mesh: Option<(Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<u32>)>,
    pub dynamic_actors_scene: Option<ow_assets::scene::Scene>,
    pub soundscape: ow_assets::sound_volumes::MapSoundscapeExtraction,
    pub cooked_weather_textures: Option<crate::ambient_vfx::CookedGlacialWeatherTextures>,
    pub archetype_look_at_controls: Vec<(
        ow_assets::story_cast::StoryActorArchetype,
        Vec<crate::anim::tree::data::SkelControlLookAtSpec>,
    )>,
}

/// Maximum `AnimNotify_AkEvent` foley dispatches processed per frame (`UNVERIFIED` host bound).
const MAX_ANIM_NOTIFY_DISPATCH_PER_FRAME: usize = 32;
/// Minimum cooldown (seconds) per `(actor_id, event_name)` for rapid Claptrap servo/pneumatic
/// `AnimNotify_AkEvent` cues so looping idle/wave wraps never spam noise bursts (`UNVERIFIED`).
const ANIM_NOTIFY_SERVO_COOLDOWN_SEC: f32 = 2.0;
/// Maximum tracked `(actor_id, event_name)` cooldown entries retained on `PlayDrawer` (`UNVERIFIED`).
const MAX_ANIM_NOTIFY_COOLDOWN_KEYS: usize = 64;
/// Base spatial gain for cooked `AnimNotify_AkEvent` foley on `AudioBus::Sfx` (`UNVERIFIED`).
const ANIM_NOTIFY_FOLEY_GAIN: f32 = 0.80;
/// Maximum spatial attenuation distance (uu) for cooked `AnimNotify_AkEvent` foley (`UNVERIFIED`).
const ANIM_NOTIFY_FOLEY_MAX_DIST_UU: f32 = 1_600.0;
/// Maximum queued visibility overrides retained on `PlayDrawer` before renderer attach (`UNVERIFIED`).
const MAX_DRAWER_VISIBILITY_QUEUE: usize = 256;
/// Single-frame camera jump threshold (uu) treated as a teleport / cut when computing weather velocity (`UNVERIFIED`).
const WEATHER_CAM_TELEPORT_CLAMP_UU: f32 = 1_000.0;
/// Look-at engagement range (uu) for Claptrap's ±18° body/lens pitch (`UNVERIFIED`).
const CLAPTRAP_LOOK_AT_MAX_DIST_UU: f64 = 2_400.0;
/// Look-at engagement range (uu) for Bullymongs and named NPCs (`UNVERIFIED`).
const NPC_ENEMY_LOOK_AT_MAX_DIST_UU: f64 = 1_800.0;

/// Merges `src` into `dst`, deduplicating `replicated_ambient_sounds` and `sound_volumes` by full
/// `actor_path` (ASCII case-insensitive) while strictly enforcing `MAX_REPLICATED_AMBIENT_SOUNDS`
/// and `MAX_SOUND_VOLUMES` (Wave A2-1; **UNVERIFIED**).
pub fn merge_soundscape_extraction(
    dst: &mut ow_assets::sound_volumes::MapSoundscapeExtraction,
    src: ow_assets::sound_volumes::MapSoundscapeExtraction,
) {
    for rep in src.replicated_ambient_sounds {
        if dst.replicated_ambient_sounds.len()
            >= ow_assets::sound_volumes::MAX_REPLICATED_AMBIENT_SOUNDS
        {
            break;
        }
        let dup = dst
            .replicated_ambient_sounds
            .iter()
            .any(|existing| existing.actor_path.eq_ignore_ascii_case(&rep.actor_path));
        if !dup {
            dst.replicated_ambient_sounds.push(rep);
        }
    }
    for vol in src.sound_volumes {
        if dst.sound_volumes.len() >= ow_assets::sound_volumes::MAX_SOUND_VOLUMES {
            break;
        }
        let dup = dst
            .sound_volumes
            .iter()
            .any(|existing| existing.actor_path.eq_ignore_ascii_case(&vol.actor_path));
        if !dup {
            dst.sound_volumes.push(vol);
        }
    }
    dst.replicated_ambient_sounds
        .sort_by(|a, b| a.level.cmp(&b.level).then_with(|| a.actor_path.cmp(&b.actor_path)));
    dst.sound_volumes
        .sort_by(|a, b| a.level.cmp(&b.level).then_with(|| a.actor_path.cmp(&b.actor_path)));
}

/// Extracts and merges cooked `WillowReplicatedAmbientSound` + `WwiseSoundVolume` zones across
/// every loaded level in `scene` plus an optional `<map_stem>_Audio.upk` sibling package when
/// not already in `scene.levels` (Wave A2-1; **UNVERIFIED**).
pub fn extract_merged_soundscape_from_scene(
    defs: &ow_defs::DefStore,
    scene: &ow_assets::scene::Scene,
    cooked_dir: Option<&Path>,
    map_name: &str,
) -> ow_assets::sound_volumes::MapSoundscapeExtraction {
    let mut merged = ow_assets::sound_volumes::MapSoundscapeExtraction::default();
    let packages = defs.packages();
    let mut saw_audio_sublevel = false;
    for level in &scene.levels {
        if level.name.to_ascii_lowercase().ends_with("_audio") {
            saw_audio_sublevel = true;
        }
        let pkg = packages.get(level.package);
        let local = ow_assets::sound_volumes::extract_soundscape_from_package(pkg, &level.name);
        merge_soundscape_extraction(&mut merged, local);
    }
    if !saw_audio_sublevel
        && let Some(dir) = cooked_dir
    {
        let trimmed = map_name.trim();
        let leaf = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
        let stem = leaf
            .strip_suffix(".upk")
            .or_else(|| leaf.strip_suffix(".UPK"))
            .unwrap_or(leaf);
        let base = stem
            .strip_suffix("_P")
            .or_else(|| stem.strip_suffix("_p"))
            .unwrap_or(stem);
        if !base.is_empty() {
            let audio_upk = format!("{base}_Audio.upk");
            if let Ok(Some(path)) = ow_core::install::resolve(dir, &audio_upk)
                && path.is_file()
                && let Ok(pkg) = ow_package::package::Package::load(&path)
            {
                let level_label = format!("{base}_Audio");
                let local =
                    ow_assets::sound_volumes::extract_soundscape_from_package(&pkg, &level_label);
                merge_soundscape_extraction(&mut merged, local);
            }
        }
    }
    merged
}

/// Resolves `(actor_path, visible)` through `scene.find_placements_for_actor` onto exact UPK
/// `p.path` keys registered on `renderer` (with direct `set_actor_visibility(&actor_path, visible)`
/// fallback when `scene` is absent or finds no placements; Wave A2-1; **UNVERIFIED**).
pub fn resolve_and_apply_actor_visibility(
    renderer: &mut SceneRenderer,
    scene: Option<&ow_assets::scene::Scene>,
    actor_path: &str,
    visible: bool,
) -> bool {
    let trimmed = actor_path.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Some(sc) = scene {
        let matches = sc.find_placements_for_actor(trimmed);
        if !matches.is_empty() {
            let mut seen = std::collections::BTreeSet::<&str>::new();
            let mut applied_any = false;
            for (_, placement) in matches {
                if seen.insert(placement.path.as_str()) {
                    applied_any |= renderer.set_actor_visibility(placement.path.as_str(), visible);
                }
            }
            if applied_any {
                return true;
            }
        }
    }
    renderer.set_actor_visibility(trimmed, visible)
}

/// Non-blocking handle for background extraction of environment skeletal props, `Skel_BullymongPile`
/// SM3 materials, and 3D `AkAmbientSound` placements.
pub struct WorldMapExtrasLoadHandle {
    rx: std::sync::mpsc::Receiver<LoadedWorldMapExtras>,
    pending: bool,
}

impl WorldMapExtrasLoadHandle {
    pub fn try_take(&mut self) -> Option<LoadedWorldMapExtras> {
        if !self.pending {
            return None;
        }
        match self.rx.try_recv() {
            Ok(payload) => {
                self.pending = false;
                Some(payload)
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.pending = false;
                None
            }
        }
    }

    pub fn is_pending(&self) -> bool {
        self.pending
    }
}

/// Packs transformed world-space skeletal vertices into the exact `Sm3SkinnedRuntime` two-buffer
/// layout (`OUT_VERTEX_BYTES = 48`: `[pos_w.xyz, 1.0, normal_w.xyz, 0.0, tangent_w.xyz, 1.0]`,
/// plus 16-byte UV buffer `[uv0.xy, uv1.xy]`).
fn pack_world_skeletal_sm3_buffers(
    mesh: &ow_assets::skeletal::SkeletalMesh,
    normals: &[[f32; 3]],
    world_affine: &ow_assets::placement::Affine,
) -> (Vec<u8>, Vec<u8>, Vec<u32>, [f32; 4]) {
    let mut skinned_bytes = Vec::with_capacity(mesh.vertices.len() * (crate::anim::gpu::OUT_VERTEX_BYTES as usize));
    let mut uv_bytes = Vec::with_capacity(mesh.vertices.len() * 16);
    let mut min_p = [f32::INFINITY; 3];
    let mut max_p = [f32::NEG_INFINITY; 3];
    for (idx, v) in mesh.vertices.iter().enumerate() {
        let wp = world_affine.point([f64::from(v.position[0]), f64::from(v.position[1]), f64::from(v.position[2])]);
        let px = wp[0] as f32;
        let py = wp[1] as f32;
        let pz = wp[2] as f32;
        min_p[0] = min_p[0].min(px);
        min_p[1] = min_p[1].min(py);
        min_p[2] = min_p[2].min(pz);
        max_p[0] = max_p[0].max(px);
        max_p[1] = max_p[1].max(py);
        max_p[2] = max_p[2].max(pz);

        let raw_n = normals.get(idx).copied().unwrap_or([0.0, 0.0, 1.0]);
        let wn = [
            (world_affine.rows[0][0] * f64::from(raw_n[0])
                + world_affine.rows[0][1] * f64::from(raw_n[1])
                + world_affine.rows[0][2] * f64::from(raw_n[2])) as f32,
            (world_affine.rows[1][0] * f64::from(raw_n[0])
                + world_affine.rows[1][1] * f64::from(raw_n[1])
                + world_affine.rows[1][2] * f64::from(raw_n[2])) as f32,
            (world_affine.rows[2][0] * f64::from(raw_n[0])
                + world_affine.rows[2][1] * f64::from(raw_n[1])
                + world_affine.rows[2][2] * f64::from(raw_n[2])) as f32,
        ];
        let n_len = ow_core::num::sqrt_f64(
            f64::from(wn[0]) * f64::from(wn[0])
                + f64::from(wn[1]) * f64::from(wn[1])
                + f64::from(wn[2]) * f64::from(wn[2]),
        ) as f32;
        let n = if n_len.is_finite() && n_len > 1e-6 {
            [wn[0] / n_len, wn[1] / n_len, wn[2] / n_len]
        } else {
            [0.0, 0.0, 1.0]
        };
        // Smooth orthonormal tangent orthogonal to `n`.
        let up = if n[2].abs() < 0.99 { [0.0f32, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
        let tx = up[1] * n[2] - up[2] * n[1];
        let ty = up[2] * n[0] - up[0] * n[2];
        let tz = up[0] * n[1] - up[1] * n[0];
        let t_len = ow_core::num::sqrt_f64(
            f64::from(tx) * f64::from(tx) + f64::from(ty) * f64::from(ty) + f64::from(tz) * f64::from(tz),
        ) as f32;
        let tang = if t_len.is_finite() && t_len > 1e-6 {
            [tx / t_len, ty / t_len, tz / t_len]
        } else {
            [1.0, 0.0, 0.0]
        };

        for f in [px, py, pz, 1.0, n[0], n[1], n[2], 0.0, tang[0], tang[1], tang[2], 1.0] {
            skinned_bytes.extend_from_slice(&f.to_le_bytes());
        }
        let u = if v.uv[0].is_finite() { v.uv[0] } else { 0.0 };
        let vv = if v.uv[1].is_finite() { v.uv[1] } else { 0.0 };
        for f in [u, vv, u, vv] {
            uv_bytes.extend_from_slice(&f.to_le_bytes());
        }
    }
    let center_radius = if min_p[0].is_finite() && max_p[0].is_finite() {
        let cx = 0.5 * (min_p[0] + max_p[0]);
        let cy = 0.5 * (min_p[1] + max_p[1]);
        let cz = 0.5 * (min_p[2] + max_p[2]);
        let rx = 0.5 * (max_p[0] - min_p[0]);
        let ry = 0.5 * (max_p[1] - min_p[1]);
        let rz = 0.5 * (max_p[2] - min_p[2]);
        let rad = (ow_core::num::sqrt_f64(
            f64::from(rx * rx + ry * ry + rz * rz),
        ) as f32)
            .max(32.0);
        [cx, cy, cz, rad]
    } else {
        [
            world_affine.translation[0] as f32,
            world_affine.translation[1] as f32,
            world_affine.translation[2] as f32,
            128.0,
        ]
    };
    (skinned_bytes, uv_bytes, mesh.indices.clone(), center_radius)
}

struct GpuWorldSkeletalProp {
    #[allow(dead_code)]
    actor_path: String,
    #[allow(dead_code)]
    skeletal_mesh: String,
    is_rotating_fan: bool,
    world_mat: Mat4,
    skinned_vb: wgpu::Buffer,
    uv_vb: wgpu::Buffer,
    index_buf: wgpu::Buffer,
    section_ranges: Vec<(usize, std::ops::Range<u32>)>,
    fallback_mesh: Option<crate::anim::gpu::SkinnedMesh>,
}

struct GpuSm3BullymongPile {
    mesh: ow_assets::skeletal::SkeletalMesh,
    normals: Vec<[f32; 3]>,
    section_ranges: Vec<(usize, std::ops::Range<u32>)>,
    sm3_runtime: crate::sm3_runtime::Sm3SkinnedRuntime,
    all_sections_bound: bool,
    uv_vb: wgpu::Buffer,
    index_buf: wgpu::Buffer,
    instance_vbs: Vec<wgpu::Buffer>,
    active_count: usize,
}

/// GPU layer rendering environment `SkeletalMeshActor` placements (e.g. `Glacial_P`'s 3 Bullymong
/// den holes in ice pillars and hanging cloth/banners) AND glowing cyan `Skel_BullymongPile`
/// containers via [`crate::sm3_runtime::Sm3SkinnedRuntime`] with clean atomic fallback to
/// [`crate::anim::gpu::SkinnedMesh`] / [`crate::loot_meshes::LootContainerMeshLayer`] (**UNVERIFIED**).
pub struct WorldSkeletalPropLayer {
    props: Vec<GpuWorldSkeletalProp>,
    sm3_runtime: Option<crate::sm3_runtime::Sm3SkinnedRuntime>,
    bullymong_pile_sm3: Option<GpuSm3BullymongPile>,
    last_viewport_size: Option<(u32, u32)>,
    hide_rotating_fan: bool,
}

impl Default for WorldSkeletalPropLayer {
    fn default() -> Self {
        Self::new()
    }
}

impl WorldSkeletalPropLayer {
    pub fn new() -> Self {
        Self {
            props: Vec::new(),
            sm3_runtime: None,
            bullymong_pile_sm3: None,
            last_viewport_size: None,
            hide_rotating_fan: false,
        }
    }

    pub fn set_hide_rotating_fan(&mut self, hidden: bool) {
        self.hide_rotating_fan = hidden;
    }

    pub fn prop_count(&self) -> usize {
        self.props.len()
    }

    pub fn has_ready_draws(&self) -> bool {
        !self.props.is_empty()
            || self
                .bullymong_pile_sm3
                .as_ref()
                .is_some_and(|p| p.all_sections_bound && p.active_count > 0)
    }

    pub fn has_active_sm3_bullymong_pile(&self) -> bool {
        self.bullymong_pile_sm3
            .as_ref()
            .is_some_and(|p| p.all_sections_bound)
    }

    /// Returns combined `(bound_sections, total_sections)` across `WorldSkeletalPropLayer` and
    /// `Skel_BullymongPile`'s `Sm3SkinnedRuntime`s.
    pub fn sm3_skinned_stats(&self) -> (usize, usize) {
        let mut bound = 0usize;
        let mut total = 0usize;
        if let Some(rt) = self.sm3_runtime.as_ref() {
            bound += rt.stats.bound_sections;
            total += rt.stats.total_sections;
        }
        if let Some(pile) = self.bullymong_pile_sm3.as_ref() {
            bound += pile.sm3_runtime.stats.bound_sections;
            total += pile.sm3_runtime.stats.total_sections;
        }
        (bound, total)
    }

    /// Uploads CPU-decoded world skeletal props and optional `Skel_BullymongPile` SM3 materials
    /// onto the GPU, building [`crate::sm3_runtime::Sm3SkinnedRuntime`] via
    /// [`SceneRenderer::build_sm3_skinned_runtime`] whenever the renderer has an SM3 shader library.
    pub fn ingest_loaded(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene_fmt: wgpu::TextureFormat,
        renderer: &SceneRenderer,
        loaded: LoadedWorldMapExtras,
    ) {
        use wgpu::util::DeviceExt as _;

        // Pre-upload cached decoded RGBA textures for SM3 sampler resolution.
        let mut uploaded_views: ow_core::DetMap<(String, bool), wgpu::TextureView> = ow_core::DetMap::new();
        let upload_rgba = |label: &str, w: u32, h: u32, rgba: &[u8], srgb: bool| -> Option<wgpu::TextureView> {
            if w == 0 || h == 0 || rgba.len() != (w as usize) * (h as usize) * 4 {
                return None;
            }
            let fmt = if srgb {
                wgpu::TextureFormat::Rgba8UnormSrgb
            } else {
                wgpu::TextureFormat::Rgba8Unorm
            };
            let tex = device.create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: fmt,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                rgba,
            );
            Some(tex.create_view(&wgpu::TextureViewDescriptor::default()))
        };

        let mut section_sm3_storage: Vec<(usize, Option<crate::draw::Sm3MaterialData>, [f32; 4])> = Vec::new();
        let mut next_global_sec = 0usize;
        let mut gpu_props = Vec::with_capacity(loaded.skeletal_props.len());

        for prop in loaded.skeletal_props {
            if prop.mesh.vertices.is_empty() || prop.mesh.indices.is_empty() {
                continue;
            }
            let (skinned_bytes, uv_bytes, indices, center_radius) =
                pack_world_skeletal_sm3_buffers(&prop.mesh, &prop.normals, &prop.placement.world_affine);
            let skinned_vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("world skeletal prop skinned vb"),
                contents: &skinned_bytes,
                usage: wgpu::BufferUsages::VERTEX,
            });
            let uv_vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("world skeletal prop uv vb"),
                contents: &uv_bytes,
                usage: wgpu::BufferUsages::VERTEX,
            });
            let index_bytes = u32_slice_to_le_bytes(&indices);
            let index_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("world skeletal prop ib"),
                contents: &index_bytes,
                usage: wgpu::BufferUsages::INDEX,
            });
            let mut section_ranges = Vec::new();
            let raw_sections: Vec<(usize, std::ops::Range<u32>)> = if prop.mesh.sections.is_empty() {
                vec![(0, 0..indices.len() as u32)]
            } else {
                prop.mesh
                    .sections
                    .iter()
                    .enumerate()
                    .filter_map(|(si, sec)| {
                        let start = u32::try_from(sec.first_index).ok()?;
                        let tris = u32::try_from(sec.triangle_count).ok()?;
                        let end = start.checked_add(tris.saturating_mul(3))?;
                        (end <= indices.len() as u32 && start < end).then_some((si, start..end))
                    })
                    .collect()
            };
            for (local_sec, range) in raw_sections {
                let global_sec = next_global_sec;
                next_global_sec += 1;
                let sm3 = prop.section_sm3.get(local_sec).cloned().flatten();
                section_sm3_storage.push((global_sec, sm3, center_radius));
                section_ranges.push((global_sec, range));
            }
            // Build atomic fallback SkinnedMesh for any section not bound in Sm3SkinnedRuntime.
            let mat_specs: Vec<crate::anim::gpu::SkinnedMaterialSpec> = prop
                .section_diffuse_textures
                .iter()
                .map(|diff_opt| {
                    if let Some(tex) = diff_opt {
                        crate::anim::gpu::SkinnedMaterialSpec::flat([1.0, 1.0, 1.0])
                            .with_diffuse(Some(tex.clone()))
                    } else {
                        crate::anim::gpu::SkinnedMaterialSpec::flat([0.62, 0.66, 0.72])
                    }
                })
                .collect();
            let fallback_mesh = if mat_specs.is_empty() {
                crate::anim::gpu::SkinnedMesh::new(device, scene_fmt, &prop.mesh, &prop.normals).ok()
            } else {
                crate::anim::gpu::SkinnedMesh::new_with_specs(
                    device,
                    queue,
                    scene_fmt,
                    &prop.mesh,
                    Some(&prop.normals),
                    &mat_specs,
                )
                .ok()
            };
            let world_mat = mat4_from_affine(&prop.placement.world_affine);
            gpu_props.push(GpuWorldSkeletalProp {
                actor_path: prop.placement.actor_path,
                skeletal_mesh: prop.placement.skeletal_mesh,
                is_rotating_fan: prop.is_rotating_fan,
                world_mat,
                skinned_vb,
                uv_vb,
                index_buf,
                section_ranges,
                fallback_mesh,
            });
        }

        let tex_cache = &loaded.sm3_texture_cache;
        let sm3_inputs: Vec<crate::sm3_runtime::Sm3SkinnedSectionInput<'_>> = section_sm3_storage
            .iter()
            .map(|(sec_idx, sm3_opt, center_radius)| crate::sm3_runtime::Sm3SkinnedSectionInput {
                section_index: *sec_idx,
                sm3_data: sm3_opt.as_ref(),
                pass: crate::sm3_runtime::Sm3PassKind::Opaque,
                two_sided: false,
                unlit: false,
                fallback_diffuse_path: None,
                object_center_radius: *center_radius,
            })
            .collect();
        self.sm3_runtime = if !sm3_inputs.is_empty() {
            renderer.build_sm3_skinned_runtime(device, queue, &sm3_inputs, |path, srgb| {
                let key = (path.to_ascii_lowercase(), srgb);
                if let Some(v) = uploaded_views.get(&key) {
                    return Some(v.clone());
                }
                let entry = tex_cache
                    .get(&key.0)
                    .or_else(|| {
                        let leaf = key.0.rsplit('.').next().unwrap_or(&key.0);
                        tex_cache.iter().find_map(|(k, v)| {
                            k.rsplit('.').next().is_some_and(|kl| kl == leaf).then_some(v)
                        })
                    })?;
                let view = upload_rgba(path, entry.0, entry.1, &entry.2, srgb)?;
                uploaded_views.insert(key, view.clone());
                Some(view)
            })
        } else {
            None
        };
        self.props = gpu_props;

        // Build glowing cyan `Skel_BullymongPile` Sm3SkinnedRuntime with atomic fallback!
        self.bullymong_pile_sm3 = None;
        if let Some(pile) = loaded.sm3_bullymong_pile
            && !pile.mesh.vertices.is_empty()
            && !pile.mesh.indices.is_empty()
        {
            let raw_sections: Vec<(usize, std::ops::Range<u32>)> = if pile.mesh.sections.is_empty() {
                vec![(0, 0..pile.mesh.indices.len() as u32)]
            } else {
                pile.mesh
                    .sections
                    .iter()
                    .enumerate()
                    .filter_map(|(si, sec)| {
                        let start = u32::try_from(sec.first_index).ok()?;
                        let tris = u32::try_from(sec.triangle_count).ok()?;
                        let end = start.checked_add(tris.saturating_mul(3))?;
                        (end <= pile.mesh.indices.len() as u32 && start < end).then_some((si, start..end))
                    })
                    .collect()
            };
            let pile_inputs: Vec<crate::sm3_runtime::Sm3SkinnedSectionInput<'_>> = raw_sections
                .iter()
                .map(|&(si, _)| crate::sm3_runtime::Sm3SkinnedSectionInput {
                    section_index: si,
                    sm3_data: pile.section_sm3.get(si).and_then(|o| o.as_ref()),
                    pass: crate::sm3_runtime::Sm3PassKind::Opaque,
                    two_sided: false,
                    unlit: false,
                    fallback_diffuse_path: None,
                    object_center_radius: [0.0, 0.0, 26.75, 96.0],
                })
                .collect();
            let pile_tex_cache = &pile.texture_cache;
            if let Some(pile_rt) = renderer.build_sm3_skinned_runtime(
                device,
                queue,
                &pile_inputs,
                |path, srgb| {
                    let key = (path.to_ascii_lowercase(), srgb);
                    if let Some(v) = uploaded_views.get(&key) {
                        return Some(v.clone());
                    }
                    let entry = pile_tex_cache
                        .get(&key.0)
                        .or_else(|| tex_cache.get(&key.0))
                        .or_else(|| {
                            let leaf = key.0.rsplit('.').next().unwrap_or(&key.0);
                            pile_tex_cache
                                .iter()
                                .chain(tex_cache.iter())
                                .find_map(|(k, v)| {
                                    k.rsplit('.').next().is_some_and(|kl| kl == leaf).then_some(v)
                                })
                        })?;
                    let view = upload_rgba(path, entry.0, entry.1, &entry.2, srgb)?;
                    uploaded_views.insert(key, view.clone());
                    Some(view)
                },
            ) {
                let all_sections_bound = !raw_sections.is_empty()
                    && raw_sections.iter().all(|&(si, _)| pile_rt.has_section(si));
                if all_sections_bound {
                    let (_, uv_bytes, indices, _) = pack_world_skeletal_sm3_buffers(
                        &pile.mesh,
                        &pile.normals,
                        &ow_assets::placement::Affine::IDENTITY,
                    );
                    let uv_vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("sm3 bullymong pile uv vb"),
                        contents: &uv_bytes,
                        usage: wgpu::BufferUsages::VERTEX,
                    });
                    let pile_ib_bytes = u32_slice_to_le_bytes(&indices);
                    let index_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("sm3 bullymong pile ib"),
                        contents: &pile_ib_bytes,
                        usage: wgpu::BufferUsages::INDEX,
                    });
                    self.bullymong_pile_sm3 = Some(GpuSm3BullymongPile {
                        mesh: pile.mesh,
                        normals: pile.normals,
                        section_ranges: raw_sections,
                        sm3_runtime: pile_rt,
                        all_sections_bound,
                        uv_vb,
                        index_buf,
                        instance_vbs: Vec::new(),
                        active_count: 0,
                    });
                }
            }
        }
        self.last_viewport_size = renderer.scene_copy_target_size();
    }

    /// Prepares fallback skinned props, updates SM3 uniforms, rebinds viewport targets on resize,
    /// and uploads active `Skel_BullymongPile` instances for SM3 rendering.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        renderer: &SceneRenderer,
        vp: &Mat4,
        lighting: &crate::render::Lighting,
        bullymong_piles: &[&crate::interact::LootContainerTransformUpdate],
    ) {
        let cur_vp_size = renderer.scene_copy_target_size();
        if cur_vp_size != self.last_viewport_size {
            if let Some(rt) = self.sm3_runtime.as_mut() {
                let _ = renderer.rebind_sm3_skinned_targets(device, rt);
            }
            if let Some(pile) = self.bullymong_pile_sm3.as_mut() {
                let _ = renderer.rebind_sm3_skinned_targets(device, &mut pile.sm3_runtime);
            }
            self.last_viewport_size = cur_vp_size;
        }
        if let Some(frame_uniforms) = renderer.last_sm3_frame_uniforms() {
            if let Some(rt) = self.sm3_runtime.as_mut() {
                rt.update_uniforms(queue, frame_uniforms);
            }
            if let Some(pile) = self.bullymong_pile_sm3.as_mut() {
                pile.sm3_runtime.update_uniforms(queue, frame_uniforms);
            }
        }
        // Prepare fallback SkinnedMesh draws for any prop without full SM3 section coverage.
        for prop in &mut self.props {
            if self.hide_rotating_fan && prop.is_rotating_fan {
                continue;
            }
            let all_bound = !prop.section_ranges.is_empty()
                && self.sm3_runtime.as_ref().is_some_and(|rt| {
                    prop.section_ranges
                        .iter()
                        .all(|&(sec_idx, _)| rt.has_section(sec_idx))
                });
            if !all_bound && let Some(fb) = prop.fallback_mesh.as_mut() {
                let bone_count = fb.bone_count().max(1);
                let mats = vec![Mat4::IDENTITY; bone_count];
                if fb.skin(queue, encoder, &mats, &prop.world_mat).is_ok() {
                    fb.set_view(queue, vp, lighting);
                }
            }
        }
        // Upload transformed world vertices for each active glowing cyan `Skel_BullymongPile`.
        if let Some(pile) = self.bullymong_pile_sm3.as_mut()
            && pile.all_sections_bound
        {
            let count = bullymong_piles.len().min(MAX_SM3_BULLYMONG_PILES);
            pile.active_count = 0;
            for u in bullymong_piles.iter().take(count) {
                let open_scale = (1.0 - 0.55 * u.lid_open_fraction.clamp(0.0, 1.0)).max(0.25);
                let cy = ow_core::num::cos_f64(f64::from(u.yaw_rad));
                let sy = ow_core::num::sin_f64(f64::from(u.yaw_rad));
                // Match cooked BullymongPile `SkeletalMeshComponent.Translation.Z ~= +26.75` lift.
                let aff = ow_assets::placement::Affine {
                    rows: [
                        [cy, -sy, 0.0],
                        [sy, cy, 0.0],
                        [0.0, 0.0, f64::from(open_scale)],
                    ],
                    translation: [
                        f64::from(u.pos[0]),
                        f64::from(u.pos[1]),
                        f64::from(u.pos[2]) + 26.75 * f64::from(open_scale),
                    ],
                };
                if !aff.is_finite() {
                    continue;
                }
                let (skinned_bytes, _, _, _) =
                    pack_world_skeletal_sm3_buffers(&pile.mesh, &pile.normals, &aff);
                let slot_idx = pile.active_count;
                if slot_idx >= pile.instance_vbs.len() {
                    let vb = device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("sm3 bullymong pile instance vb"),
                        size: skinned_bytes.len() as u64,
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    pile.instance_vbs.push(vb);
                }
                queue.write_buffer(&pile.instance_vbs[slot_idx], 0, &skinned_bytes);
                pile.active_count += 1;
            }
        }
    }

    /// Draws all environment skeletal props and SM3-bound `Skel_BullymongPile` containers into the
    /// scene pass, using `Sm3SkinnedRuntime` only when ALL sections of a prop are bound and falling
    /// back atomically to `fallback_mesh` otherwise (zero partial-section double draws).
    pub fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        globals_group: &wgpu::BindGroup,
        sun_active: bool,
    ) {
        for prop in &self.props {
            if self.hide_rotating_fan && prop.is_rotating_fan {
                continue;
            }
            let all_bound = !prop.section_ranges.is_empty()
                && self.sm3_runtime.as_ref().is_some_and(|rt| {
                    prop.section_ranges
                        .iter()
                        .all(|&(sec_idx, _)| rt.has_section(sec_idx))
                });
            if all_bound && let Some(rt) = self.sm3_runtime.as_ref() {
                for &(sec_idx, ref range) in &prop.section_ranges {
                    let _ = rt.draw_section(
                        pass,
                        sec_idx,
                        globals_group,
                        prop.skinned_vb.slice(..),
                        prop.uv_vb.slice(..),
                        prop.index_buf.slice(..),
                        range.clone(),
                        sun_active,
                    );
                }
            } else if let Some(fb) = prop.fallback_mesh.as_ref() {
                fb.draw_in(pass);
            }
        }
        if let Some(pile) = self.bullymong_pile_sm3.as_ref()
            && pile.all_sections_bound
        {
            for slot_idx in 0..pile.active_count {
                if let Some(vb) = pile.instance_vbs.get(slot_idx) {
                    for &(sec_idx, ref range) in &pile.section_ranges {
                        let _ = pile.sm3_runtime.draw_section(
                            pass,
                            sec_idx,
                            globals_group,
                            vb.slice(..),
                            pile.uv_vb.slice(..),
                            pile.index_buf.slice(..),
                            range.clone(),
                            sun_active,
                        );
                    }
                }
            }
        }
    }
}

/// Spawns a background worker thread to extract environment `SkeletalMeshActor` placements
/// (den holes, banners), `Skel_BullymongPile` SM3 materials, cooked `ClaptrapEye` mesh, and 3D
/// `AkAmbientSound` placements from `cooked_dir` + `map_name` with zero Frame 1 stall.
pub fn spawn_world_map_extras_loader(
    cooked_dir: PathBuf,
    map_name: String,
    exclude_positions_uu: Vec<[f32; 3]>,
) -> WorldMapExtrasLoadHandle {
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("ow-world-skeletal-ambient".to_string())
        .spawn(move || {
            let payload = load_world_map_extras_cpu(&cooked_dir, &map_name, &exclude_positions_uu);
            let _ = tx.send(payload);
        })
        .is_ok();
    WorldMapExtrasLoadHandle { rx, pending: spawned }
}

/// Decodes environment skeletal props, `Skel_BullymongPile` SM3 data, `AkAmbientSound` placements,
/// and `ClaptrapEye` mesh on CPU (runs on a background thread in live `--play` or directly in tests).
pub fn load_world_map_extras_cpu(
    cooked_dir: &Path,
    map_name: &str,
    exclude_positions_uu: &[[f32; 3]],
) -> LoadedWorldMapExtras {
    let mut out = LoadedWorldMapExtras {
        skeletal_props: Vec::new(),
        sm3_bullymong_pile: None,
        sm3_texture_cache: ow_core::DetMap::new(),
        ambient_sounds: Vec::new(),
        claptrap_eye_mesh: None,
        dynamic_actors_scene: None,
        soundscape: ow_assets::sound_volumes::MapSoundscapeExtraction::default(),
        cooked_weather_textures: None,
        archetype_look_at_controls: Vec::new(),
    };
    let weather = crate::ambient_vfx::load_cooked_map_weather_textures(cooked_dir, map_name);
    if weather.loaded_count() > 0 {
        out.cooked_weather_textures = Some(weather);
    }
    let Ok((mut scene, mut defs, mut space)) =
        ow_assets::scene::Scene::load_at_cached(cooked_dir, map_name, None)
    else {
        return out;
    };
    out.ambient_sounds = scene.extract_ambient_sound_placements(&defs);
    out.soundscape =
        extract_merged_soundscape_from_scene(&defs, &scene, Some(cooked_dir), map_name);

    // Extract cooked `WillowSkelControl_LookAtActor` specs from open level packages for
    // Bullymongs (`AnimTree_PrimalBeastShared`) and named NPC `AnimTree`s (Wave A2-1; UNVERIFIED).
    {
        use ow_assets::story_cast::StoryActorArchetype;
        let mut by_archetype: DetMap<
            StoryActorArchetype,
            Vec<crate::anim::tree::data::SkelControlLookAtSpec>,
        > = DetMap::new();
        let npc_filters: [(&str, &[StoryActorArchetype]); 11] = [
            (
                "AnimTree_PrimalBeastShared",
                &[
                    StoryActorArchetype::BullymongMonglet,
                    StoryActorArchetype::BullymongAdult,
                    StoryActorArchetype::BossKnuckleDragger,
                ],
            ),
            ("AnimTree_Claptrap", &[StoryActorArchetype::Claptrap]),
            ("AnimTree_Hammerlock", &[StoryActorArchetype::SirHammerlock]),
            ("AnimTree_Marcus", &[StoryActorArchetype::Marcus]),
            ("AnimTree_Scooter", &[StoryActorArchetype::Scooter]),
            ("AnimTree_Moxxi", &[StoryActorArchetype::Moxxi]),
            ("AnimTree_Roland", &[StoryActorArchetype::Roland]),
            ("AnimTree_Lilith", &[StoryActorArchetype::Lilith]),
            ("AnimTree_DrZed", &[StoryActorArchetype::DrZed]),
            ("AnimTree_Tannis", &[StoryActorArchetype::Tannis]),
            ("AnimTree_CrazyEarl", &[StoryActorArchetype::CrazyEarl]),
        ];
        for level in &scene.levels {
            let pkg = defs.packages().shared(level.package);
            for &(tree_filter, archetypes) in &npc_filters {
                let controls = crate::anim::tree::eval::extract_look_at_controls_from_package(
                    &pkg,
                    Some(tree_filter),
                );
                if controls.is_empty() {
                    continue;
                }
                for &arch in archetypes {
                    by_archetype.entry(arch).or_insert_with(|| controls.clone());
                }
            }
        }
        out.archetype_look_at_controls = by_archetype.into_iter().collect();
    }

    let raw_skels = scene.extract_skeletal_actors(&defs);
    let deduped = deduplicate_world_skeletal_placements(raw_skels, exclude_positions_uu, 24.0);
    let mut mat_lib = crate::material::MaterialLibrary::read(&mut defs, &mut space, &scene);

    let resolve_tex = |tex_path: &str,
                       cache: &mut ow_core::DetMap<String, (u32, u32, Vec<u8>)>,
                       defs: &ow_defs::DefStore,
                       scene: &ow_assets::scene::Scene,
                       mat_lib: &crate::material::MaterialLibrary| {
        let key = tex_path.to_ascii_lowercase();
        if cache.contains_key(&key) {
            return;
        }
        if let Ok(tex) = crate::material::decode_texture(defs, scene, mat_lib, tex_path)
            && let Some(mip) = tex.mips.first()
        {
            cache.insert(key, (mip.width, mip.height, mip.rgba.clone()));
        }
    };

    for placement in deduped {
        let Some(holder) = placement.mesh_holder.as_ref() else {
            continue;
        };
        let pkg = defs.packages().shared(holder.package);
        let Ok(native) = ow_assets::skeletal_lods::lod0_to_skeletal_mesh(&pkg, holder.export) else {
            continue;
        };
        let mesh = native.mesh;
        let normals = compute_skeletal_smooth_normals(&mesh);
        let sec_count = mesh.sections.len().max(1);
        let mut section_sm3 = Vec::with_capacity(sec_count);
        let mut section_diffuse_textures = Vec::with_capacity(sec_count);
        for si in 0..sec_count {
            let mat_path = placement
                .materials
                .get(si)
                .and_then(|m| m.as_deref())
                .or_else(|| mesh.materials.get(si).map(String::as_str));
            let sm3 = mat_path.and_then(|mp| {
                mat_lib.resolve_material_sm3_data(&mut defs, &mut space, &scene, mp)
            });
            if let Some(ref data) = sm3 {
                for tp in data.cooked_textures.iter().flatten() {
                    resolve_tex(tp, &mut out.sm3_texture_cache, &defs, &scene, &mat_lib);
                }
                for (_, tp) in &data.named_textures {
                    resolve_tex(tp, &mut out.sm3_texture_cache, &defs, &scene, &mat_lib);
                }
            }
            let diff_path = sm3
                .as_ref()
                .and_then(|data| {
                    data.named_textures
                        .iter()
                        .find(|(k, _)| k.to_ascii_lowercase().contains("diff"))
                        .map(|(_, v)| v.as_str())
                        .or_else(|| {
                            data.cooked_textures
                                .iter()
                                .flatten()
                                .find(|p| {
                                    let lc = p.to_ascii_lowercase();
                                    lc.contains("_dif") || lc.contains("diffuse")
                                })
                                .map(String::as_str)
                        })
                        .or_else(|| data.cooked_textures.iter().flatten().next().map(String::as_str))
                })
                .map(str::to_string);
            let diff_tex = diff_path
                .and_then(|dp| crate::material::decode_texture(&defs, &scene, &mat_lib, &dp).ok());
            section_sm3.push(sm3);
            section_diffuse_textures.push(diff_tex);
        }
        let is_fan =
            is_rotating_fan_name(&placement.actor_path) || is_rotating_fan_name(&placement.skeletal_mesh);
        out.skeletal_props.push(DecodedWorldSkeletalProp {
            placement,
            mesh,
            normals,
            section_sm3,
            section_diffuse_textures,
            is_rotating_fan: is_fan,
        });
    }

    // Locate `Skel_BullymongPile` inside loaded scene packages so it renders with its cooked
    // glowing cyan ice SM3 shader when `Sm3SkinnedRuntime` binds all sections.
    let mut pile_holder: Option<(ow_package::package::PackageId, i32)> = None;
    for level in &scene.levels {
        let pkg = defs.packages().shared(level.package);
        for (ei, exp) in pkg.exports.iter().enumerate() {
            let Ok(cls) = pkg.path_of(exp.class) else { continue };
            if !cls.ends_with("SkeletalMesh") {
                continue;
            }
            let Ok(rel) = pkg.path_of(ei as i32 + 1) else { continue };
            if rel.to_ascii_lowercase().contains("skel_bullymongpile") {
                pile_holder = Some((level.package, ei as i32 + 1));
                break;
            }
        }
        if pile_holder.is_some() {
            break;
        }
    }
    if let Some((pid, exp)) = pile_holder {
        let pkg = defs.packages().shared(pid);
        if let Ok(native) = ow_assets::skeletal_lods::lod0_to_skeletal_mesh(&pkg, exp) {
            let mesh = native.mesh;
            let normals = compute_skeletal_smooth_normals(&mesh);
            let sec_count = mesh.sections.len().max(1);
            let mut section_sm3 = Vec::with_capacity(sec_count);
            let mut texture_cache = ow_core::DetMap::new();
            for si in 0..sec_count {
                let sm3 = mesh.materials.get(si).and_then(|mp| {
                    mat_lib.resolve_material_sm3_data(&mut defs, &mut space, &scene, mp)
                });
                if let Some(ref data) = sm3 {
                    for tp in data.cooked_textures.iter().flatten() {
                        resolve_tex(tp, &mut texture_cache, &defs, &scene, &mat_lib);
                    }
                    for (_, tp) in &data.named_textures {
                        resolve_tex(tp, &mut texture_cache, &defs, &scene, &mat_lib);
                    }
                }
                section_sm3.push(sm3);
            }
            out.sm3_bullymong_pile = Some(DecodedSm3BullymongPile {
                mesh,
                normals,
                section_sm3,
                texture_cache,
            });
        }
    }

    // Try extracting cooked `ClaptrapEye` geometry for standalone 3D quest pickup rendering.
    for level in &scene.levels {
        let pkg = defs.packages().shared(level.package);
        for (ei, exp) in pkg.exports.iter().enumerate() {
            let Ok(cls) = pkg.path_of(exp.class) else { continue };
            if !cls.ends_with("StaticMesh") && !cls.ends_with("SkeletalMesh") {
                continue;
            }
            let Ok(rel) = pkg.path_of(ei as i32 + 1) else { continue };
            let lc = rel.to_ascii_lowercase();
            if lc.contains("claptrapeye") || lc.contains("claptrap_eye") {
                if cls.ends_with("SkeletalMesh")
                    && let Ok(native) = ow_assets::skeletal_lods::lod0_to_skeletal_mesh(&pkg, ei as i32 + 1)
                    && !native.mesh.vertices.is_empty()
                    && !native.mesh.indices.is_empty()
                {
                    let normals = compute_skeletal_smooth_normals(&native.mesh);
                    let verts: Vec<[f32; 3]> = native.mesh.vertices.iter().map(|v| v.position).collect();
                    out.claptrap_eye_mesh = Some((verts, normals, native.mesh.indices));
                    break;
                }
            }
        }
        if out.claptrap_eye_mesh.is_some() {
            break;
        }
    }

    // Retain a lightweight placement-only `Scene` for dynamic actor registration
    // (`SceneRenderer::register_dynamic_actors_from_scene`) and exact UPK actor-path lookup
    // (`scene.find_placements_for_actor`), dropping heavy CPU mesh/material/texture maps first.
    scene.meshes = ow_core::OrderedMap::new();
    scene.materials = ow_core::OrderedMap::new();
    scene.textures = ow_core::OrderedMap::new();
    scene.terrains = ow_core::OrderedMap::new();
    scene.models = ow_core::OrderedMap::new();
    scene.excluded = ow_core::OrderedMap::new();
    out.dynamic_actors_scene = Some(scene);

    out
}

/// WGSL shader for lit 3D faceted boulders and standalone 3D quest pickup meshes (reverse-Z HDR).
const DYNAMIC_PROP_3D_WGSL: &str = r#"
struct Uniforms {
    mvp: mat4x4<f32>,
    model: mat4x4<f32>,
    base_color: vec4<f32>,
    emissive_rim: vec4<f32>,
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    sky_color: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: Uniforms;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) local_pos: vec3<f32>,
};

@vertex
fn vs_main(v: VsIn) -> VsOut {
    var out: VsOut;
    let wp = u.model * vec4<f32>(v.pos, 1.0);
    out.clip_pos = u.mvp * vec4<f32>(v.pos, 1.0);
    out.world_normal = normalize((u.model * vec4<f32>(v.normal, 0.0)).xyz);
    out.local_pos = v.pos;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let n = normalize(in.world_normal);
    let l = normalize(u.sun_dir.xyz);
    let ndl = max(dot(n, l), 0.0);
    // Crisp cel-friendly two-tone ramp + hemisphere sky fill.
    let diffuse = u.sun_color.rgb * (0.28 + 0.72 * ndl) + u.sky_color.rgb * (0.35 + 0.25 * max(n.z, 0.0));
    var albedo = u.base_color.rgb;
    var emissive = u.emissive_rim.rgb * u.emissive_rim.a;
    // When rendering ClaptrapEye (base_color.a > 1.5), paint the front +X lens iris glowing cyan.
    if (u.base_color.a > 1.5) {
        let lp = normalize(in.local_pos);
        if (lp.x > 0.65) {
            albedo = vec3<f32>(0.22, 0.88, 1.0);
            emissive = vec3<f32>(0.45, 1.65, 2.20);
        } else if (lp.x > 0.45) {
            albedo = vec3<f32>(0.12, 0.14, 0.18);
        }
    }
    let lit = albedo * diffuse + emissive;
    return vec4<f32>(lit, 1.0);
}
"#;

const MAX_DYNAMIC_PROP_DRAWS: usize = 32;
const DYNAMIC_PROP_UNIFORM_STRIDE: u64 = 256;

#[repr(C)]
#[derive(Clone, Copy)]
struct DynamicPropUniforms {
    mvp: [[f32; 4]; 4],
    model: [[f32; 4]; 4],
    base_color: [f32; 4],
    emissive_rim: [f32; 4],
    sun_dir: [f32; 4],
    sun_color: [f32; 4],
    sky_color: [f32; 4],
}

fn pack_dynamic_prop_uniforms(u: &DynamicPropUniforms) -> [u8; 208] {
    let mut out = [0u8; 208];
    let mut off = 0usize;
    for col in &u.mvp {
        for f in col {
            out[off..off + 4].copy_from_slice(&f.to_le_bytes());
            off += 4;
        }
    }
    for col in &u.model {
        for f in col {
            out[off..off + 4].copy_from_slice(&f.to_le_bytes());
            off += 4;
        }
    }
    for arr in [&u.base_color, &u.emissive_rim, &u.sun_dir, &u.sun_color, &u.sky_color] {
        for f in arr {
            out[off..off + 4].copy_from_slice(&f.to_le_bytes());
            off += 4;
        }
    }
    out
}

fn build_dynamic_prop_vb_bytes(vertices: &[[f32; 3]], normals: &[[f32; 3]]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vertices.len() * 24);
    for (i, v) in vertices.iter().enumerate() {
        let n = normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0]);
        for f in [v[0], v[1], v[2], n[0], n[1], n[2]] {
            bytes.extend_from_slice(&f.to_le_bytes());
        }
    }
    bytes
}

struct DynamicPropGpuMesh {
    vb: wgpu::Buffer,
    ib: wgpu::Buffer,
    index_count: u32,
}

/// GPU renderer for 3D tumbling Bullymong/Knuckle Dragger hurled boulders
/// (`projectiles::generate_faceted_boulder_mesh` + `projectiles::boulder_world_matrix`) and
/// standalone 3D `ClaptrapEye` quest pickups (`story_actors::compute_world_pickup_prop_matrix`)
/// rendered inside the reverse-Z HDR scene pass (**UNVERIFIED** host rendering).
pub struct Dynamic3dPropRenderer {
    pipeline: wgpu::RenderPipeline,
    uniform_buf: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    ice_boulder: DynamicPropGpuMesh,
    rock_boulder: DynamicPropGpuMesh,
    claptrap_eye: DynamicPropGpuMesh,
    active_draws: Vec<(u8, u32)>,
}

impl Dynamic3dPropRenderer {
    pub fn new(device: &wgpu::Device, scene_fmt: wgpu::TextureFormat) -> Self {
        use wgpu::util::DeviceExt as _;

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("dynamic 3d prop shader"),
            source: wgpu::ShaderSource::Wgsl(DYNAMIC_PROP_3D_WGSL.into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("dynamic 3d prop bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: std::num::NonZeroU64::new(208),
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("dynamic 3d prop layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("dynamic 3d prop pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: 24,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: crate::render::FRONT_FACE,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: crate::render::DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: scene_fmt,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("dynamic 3d prop uniform ring"),
            size: (MAX_DYNAMIC_PROP_DRAWS as u64) * DYNAMIC_PROP_UNIFORM_STRIDE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("dynamic 3d prop bg"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &uniform_buf,
                    offset: 0,
                    size: std::num::NonZeroU64::new(208),
                }),
            }],
        });

        let make_mesh = |label: &str, verts: &[[f32; 3]], norms: &[[f32; 3]], indices: &[u32]| {
            let vb_bytes = build_dynamic_prop_vb_bytes(verts, norms);
            let ib_bytes = u32_slice_to_le_bytes(indices);
            let vb = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: &vb_bytes,
                usage: wgpu::BufferUsages::VERTEX,
            });
            let ib = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: &ib_bytes,
                usage: wgpu::BufferUsages::INDEX,
            });
            DynamicPropGpuMesh {
                vb,
                ib,
                index_count: indices.len() as u32,
            }
        };

        // Unit-radius faceted boulders (scaled dynamically by `rock.radius_uu` in `boulder_world_matrix`).
        let ice_geom = crate::projectiles::generate_faceted_boulder_mesh(1.0, 0x1CEB_001D);
        let rock_geom = crate::projectiles::generate_faceted_boulder_mesh(1.0, 0x570A_E551);
        let eye_geom = crate::projectiles::generate_faceted_boulder_mesh(14.0, 0xC1A9_7E7E);
        let ice_boulder = make_mesh("ice boulder", &ice_geom.vertices, &ice_geom.normals, &ice_geom.indices);
        let rock_boulder = make_mesh("rock boulder", &rock_geom.vertices, &rock_geom.normals, &rock_geom.indices);
        let claptrap_eye = make_mesh("claptrap eye", &eye_geom.vertices, &eye_geom.normals, &eye_geom.indices);

        Self {
            pipeline,
            uniform_buf,
            bind_group,
            ice_boulder,
            rock_boulder,
            claptrap_eye,
            active_draws: Vec::new(),
        }
    }

    /// Replaces the `ClaptrapEye` mesh with real cooked geometry extracted from BL2 packages.
    pub fn set_cooked_claptrap_eye_mesh(
        &mut self,
        device: &wgpu::Device,
        verts: &[[f32; 3]],
        norms: &[[f32; 3]],
        indices: &[u32],
    ) {
        use wgpu::util::DeviceExt as _;
        if verts.is_empty() || indices.is_empty() {
            return;
        }
        let vb_bytes = build_dynamic_prop_vb_bytes(verts, norms);
        let ib_bytes = u32_slice_to_le_bytes(indices);
        self.claptrap_eye = DynamicPropGpuMesh {
            vb: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("cooked claptrap eye vb"),
                contents: &vb_bytes,
                usage: wgpu::BufferUsages::VERTEX,
            }),
            ib: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("cooked claptrap eye ib"),
                contents: &ib_bytes,
                usage: wgpu::BufferUsages::INDEX,
            }),
            index_count: indices.len() as u32,
        };
    }

    pub fn has_ready_draws(&self) -> bool {
        !self.active_draws.is_empty()
    }

    pub fn active_draw_count(&self) -> usize {
        self.active_draws.len()
    }

    pub fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        vp: &Mat4,
        lighting: &crate::render::Lighting,
        thrown_rocks: &[crate::projectiles::ThrownRockVisualSample],
        claptrap_eye_pose: Option<([f32; 3], f32)>,
        elapsed_sec: f32,
    ) {
        self.active_draws.clear();
        let sun_dir = [lighting.sun_direction[0], lighting.sun_direction[1], lighting.sun_direction[2], 0.0];
        let sun_color = [lighting.sun[0], lighting.sun[1], lighting.sun[2], 1.0];
        let sky_color = [lighting.sky_upper[0], lighting.sky_upper[1], lighting.sky_upper[2], 1.0];

        let mut slot = 0usize;
        for rock in thrown_rocks {
            if slot >= MAX_DYNAMIC_PROP_DRAWS {
                break;
            }
            let Some(model_cols) = crate::projectiles::boulder_world_matrix(rock) else {
                continue;
            };
            let model = Mat4 { cols: model_cols };
            let mvp = vp.mul(&model);
            let (mesh_kind, base_color, emissive_rim) = if rock.is_ice_rock {
                (0u8, [0.58, 0.78, 0.96, 1.0], [0.16, 0.42, 0.65, 0.35])
            } else {
                (1u8, [0.46, 0.43, 0.40, 1.0], [0.05, 0.05, 0.05, 0.10])
            };
            let u = DynamicPropUniforms {
                mvp: mvp.cols,
                model: model.cols,
                base_color,
                emissive_rim,
                sun_dir,
                sun_color,
                sky_color,
            };
            let offset = (slot as u64) * DYNAMIC_PROP_UNIFORM_STRIDE;
            queue.write_buffer(&self.uniform_buf, offset, &pack_dynamic_prop_uniforms(&u));
            self.active_draws.push((mesh_kind, offset as u32));
            slot += 1;
        }

        if slot < MAX_DYNAMIC_PROP_DRAWS
            && let Some((eye_pos, eye_yaw)) = claptrap_eye_pose
            && let Some(model) = crate::story_actors::compute_world_pickup_prop_matrix(
                eye_pos,
                eye_yaw,
                elapsed_sec,
                1.0,
            )
        {
            let mvp = vp.mul(&model);
            let u = DynamicPropUniforms {
                mvp: mvp.cols,
                model: model.cols,
                base_color: [0.92, 0.72, 0.16, 2.0], // `a > 1.5` enables cyan iris lens shading
                emissive_rim: [0.22, 0.75, 1.0, 0.45],
                sun_dir,
                sun_color,
                sky_color,
            };
            let offset = (slot as u64) * DYNAMIC_PROP_UNIFORM_STRIDE;
            queue.write_buffer(&self.uniform_buf, offset, &pack_dynamic_prop_uniforms(&u));
            self.active_draws.push((2u8, offset as u32));
        }
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.active_draws.is_empty() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        for &(mesh_kind, dyn_offset) in &self.active_draws {
            let mesh = match mesh_kind {
                0 => &self.ice_boulder,
                1 => &self.rock_boulder,
                _ => &self.claptrap_eye,
            };
            pass.set_bind_group(0, &self.bind_group, &[dyn_offset]);
            pass.set_vertex_buffer(0, mesh.vb.slice(..));
            pass.set_index_buffer(mesh.ib.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.index_count, 0, 0..1);
        }
    }
}

/// Maximum number of `Skel_BullymongPile` instances routed to `Sm3SkinnedRuntime` per frame;
/// any overflow (or non-finite) instances stay on `LootContainerMeshLayer` so zero piles drop.
pub const MAX_SM3_BULLYMONG_PILES: usize = 32;

/// Maximum cached pre-warmed [`WeaponVisualSlot`] entries retained in `PlayDrawer` so rapid
/// weapon switching never accumulates unbounded decoded meshes/textures.
const MAX_PREWARMED_WEAPON_SLOTS: usize = 8;

/// Splits `loot_container_updates` into `(sm3_piles, fallback_containers)`: only the first
/// [`MAX_SM3_BULLYMONG_PILES`] finite `BullymongPile` entries route to `Sm3SkinnedRuntime`, while
/// overflow piles and all other containers stay in `fallback_containers` (zero dropped piles).
pub fn split_bullymong_piles_for_sm3<'a>(
    loot_container_updates: &'a [crate::interact::LootContainerTransformUpdate],
    use_sm3_piles: bool,
) -> (
    Vec<&'a crate::interact::LootContainerTransformUpdate>,
    Vec<crate::interact::LootContainerTransformUpdate>,
) {
    if !use_sm3_piles {
        return (Vec::new(), loot_container_updates.to_vec());
    }
    let mut sm3_piles = Vec::new();
    let mut fallback = Vec::with_capacity(loot_container_updates.len());
    for u in loot_container_updates {
        let is_finite_pile = u.mesh_hint == crate::interact::LootContainerMeshHint::BullymongPile
            && u.pos.iter().all(|c| c.is_finite())
            && u.yaw_rad.is_finite()
            && u.lid_open_fraction.is_finite();
        if is_finite_pile && sm3_piles.len() < MAX_SM3_BULLYMONG_PILES {
            sm3_piles.push(u);
        } else {
            fallback.push(u.clone());
        }
    }
    (sm3_piles, fallback)
}

/// Non-blocking background worker thread decoding newly looted weapon visual slots
/// (`DefStore::open` + `assemble_weapon_slot_visual` + 2048² BCn CPU decode) off the render
/// thread so picking up a gun never hitches the frame loop (**UNVERIFIED** host optimization).
pub struct AsyncWeaponVisualWorker {
    req_tx: Option<std::sync::mpsc::Sender<(usize, LoadoutSlot)>>,
    res_rx: std::sync::mpsc::Receiver<(crate::viewmodel::WeaponVisualKey, Result<WeaponVisualSlot, String>)>,
    worker_handle: Option<std::thread::JoinHandle<()>>,
    in_flight: Vec<crate::viewmodel::WeaponVisualKey>,
    failed: Vec<crate::viewmodel::WeaponVisualKey>,
    disconnected: bool,
}

impl Drop for AsyncWeaponVisualWorker {
    fn drop(&mut self) {
        drop(self.req_tx.take());
        if let Some(handle) = self.worker_handle.take() {
            let _ = handle.join();
        }
    }
}

impl AsyncWeaponVisualWorker {
    /// Spawns a background weapon-visual decode worker backed by `cooked_dir`.
    pub fn spawn(cooked_dir: PathBuf) -> Option<Self> {
        let (req_tx, req_rx) = std::sync::mpsc::channel::<(usize, LoadoutSlot)>();
        let (res_tx, res_rx) = std::sync::mpsc::channel::<(
            crate::viewmodel::WeaponVisualKey,
            Result<WeaponVisualSlot, String>,
        )>();
        let worker_handle = std::thread::Builder::new()
            .name("ow-weapon-visual-decode".to_string())
            .spawn(move || {
                let mut ctx: Option<(
                    ow_defs::DefStore,
                    ow_object::heap::ObjectSpace,
                    ow_assets::scene::Scene,
                    crate::material::MaterialLibrary,
                    ow_core::DetMap<String, ow_assets::skeletal_lods::NativeSkeletalMesh>,
                )> = None;
                while let Ok((slot_idx, slot)) = req_rx.recv() {
                    let key = crate::viewmodel::WeaponVisualKey::from_slot(&slot);
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        if ctx.is_none() {
                            match ow_defs::DefStore::open(
                                cooked_dir.clone(),
                                ow_defs::identity::IdentityPolicy::FirstInScanOrder,
                                ow_core::ParityMode::Off,
                            ) {
                                Ok(mut defs) => {
                                    let mut space = ow_object::heap::ObjectSpace::new();
                                    let scene = ow_assets::scene::Scene::empty(
                                        "",
                                        ow_assets::scene::SceneAssets::new(&cooked_dir),
                                    );
                                    let library = crate::material::MaterialLibrary::read(
                                        &mut defs, &mut space, &scene,
                                    );
                                    ctx = Some((defs, space, scene, library, ow_core::DetMap::new()));
                                }
                                Err(e) => {
                                    return Err(format!("open cooked dir: {e}"));
                                }
                            }
                        }
                        if let Some((defs, space, scene, library, base_cache)) = ctx.as_mut() {
                            crate::viewmodel::assemble_weapon_slot_visual(
                                slot_idx,
                                &slot,
                                defs,
                                space,
                                scene,
                                library,
                                base_cache,
                            )
                            .map(|(visual, _)| visual)
                        } else {
                            Err("weapon decode context unavailable".to_string())
                        }
                    }))
                    .unwrap_or_else(|_| Err("weapon visual decode worker panicked".to_string()));
                    let _ = res_tx.send((key, result));
                }
            })
            .ok()?;
        Some(Self {
            req_tx: Some(req_tx),
            res_rx,
            worker_handle: Some(worker_handle),
            in_flight: Vec::new(),
            failed: Vec::new(),
            disconnected: false,
        })
    }

    /// Spawns a custom-decoder background worker (used in synthetic unit tests to prove
    /// non-blocking off-thread weapon handoff without needing installed BL2 `.upk` packages).
    pub fn spawn_with_decoder<F>(mut decode: F) -> Option<Self>
    where
        F: FnMut(usize, &LoadoutSlot) -> Result<WeaponVisualSlot, String> + Send + 'static,
    {
        let (req_tx, req_rx) = std::sync::mpsc::channel::<(usize, LoadoutSlot)>();
        let (res_tx, res_rx) = std::sync::mpsc::channel::<(
            crate::viewmodel::WeaponVisualKey,
            Result<WeaponVisualSlot, String>,
        )>();
        let worker_handle = std::thread::Builder::new()
            .name("ow-weapon-visual-test".to_string())
            .spawn(move || {
                while let Ok((slot_idx, slot)) = req_rx.recv() {
                    let key = crate::viewmodel::WeaponVisualKey::from_slot(&slot);
                    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        decode(slot_idx, &slot)
                    }))
                    .unwrap_or_else(|_| Err("weapon visual test decoder panicked".to_string()));
                    let _ = res_tx.send((key, res));
                }
            })
            .ok()?;
        Some(Self {
            req_tx: Some(req_tx),
            res_rx,
            worker_handle: Some(worker_handle),
            in_flight: Vec::new(),
            failed: Vec::new(),
            disconnected: false,
        })
    }

    /// Closes the worker request sender (useful in tests to exercise clean disconnect recovery).
    pub fn close_for_test(&mut self) {
        drop(self.req_tx.take());
    }

    fn mark_disconnected_and_fail_in_flight(&mut self) -> usize {
        self.disconnected = true;
        self.req_tx = None;
        let mut failed_count = 0usize;
        for key in self.in_flight.drain(..) {
            if !self.failed.contains(&key) {
                self.failed.push(key);
            }
            failed_count += 1;
        }
        failed_count
    }

    /// Submits `slot` for off-thread decoding if not already in-flight or permanently failed.
    /// Returns `true` if newly queued.
    pub fn enqueue(&mut self, slot_idx: usize, slot: &LoadoutSlot) -> bool {
        let key = crate::viewmodel::WeaponVisualKey::from_slot(slot);
        if self.in_flight.contains(&key) || self.failed.contains(&key) {
            return false;
        }
        if self.disconnected {
            self.failed.push(key);
            return false;
        }
        if let Some(tx) = self.req_tx.as_ref()
            && tx.send((slot_idx, slot.clone())).is_ok()
        {
            self.in_flight.push(key);
            true
        } else {
            let _ = self.mark_disconnected_and_fail_in_flight();
            if !self.failed.contains(&key) {
                self.failed.push(key);
            }
            false
        }
    }

    /// Non-blockingly drains all completed background decodes into `ready_out` (capping
    /// `ready_out` to `MAX_PREWARMED_WEAPON_SLOTS` via oldest eviction). Returns the number of
    /// completed or disconnect-failed jobs drained.
    pub fn drain_ready(&mut self, ready_out: &mut Vec<WeaponVisualSlot>) -> usize {
        let mut count = 0usize;
        loop {
            match self.res_rx.try_recv() {
                Ok((key, res)) => {
                    self.in_flight.retain(|k| k != &key);
                    match res {
                        Ok(mut visual) => {
                            if visual.key.is_none() {
                                visual.key = Some(key.clone());
                            }
                            ready_out.retain(|v| v.key.as_ref() != Some(&key));
                            while ready_out.len() >= MAX_PREWARMED_WEAPON_SLOTS {
                                ready_out.remove(0);
                            }
                            ready_out.push(visual);
                        }
                        Err(_) => {
                            if !self.failed.contains(&key) {
                                self.failed.push(key);
                            }
                        }
                    }
                    count += 1;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    count += self.mark_disconnected_and_fail_in_flight();
                    break;
                }
            }
        }
        count
    }

    pub fn in_flight_count(&self) -> usize {
        self.in_flight.len()
    }

    pub fn is_failed(&self, key: &crate::viewmodel::WeaponVisualKey) -> bool {
        self.failed.contains(key)
    }

    pub fn is_disconnected(&self) -> bool {
        self.disconnected
    }
}

/// Resolves the effective GPU [`wgpu::DeviceType`] profile from the detected wgpu adapter tier and
/// an optional `OW_GPU_PROFILE` override (`"integrated"` / `"igpu"` / `"low"` -> [`wgpu::DeviceType::IntegratedGpu`],
/// `"discrete"` / `"dgpu"` / `"high"` -> [`wgpu::DeviceType::DiscreteGpu`]; **UNVERIFIED** host performance profile).
pub(super) fn resolve_effective_device_type(
    detected: wgpu::DeviceType,
    env_override: Option<&str>,
) -> wgpu::DeviceType {
    match env_override.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("integrated" | "igpu" | "low") => wgpu::DeviceType::IntegratedGpu,
        Some("discrete" | "dgpu" | "high") => wgpu::DeviceType::DiscreteGpu,
        _ => detected,
    }
}

/// Resolves the effective GPU [`wgpu::DeviceType`] using the process `OW_GPU_PROFILE` (or legacy
/// alias `OW_GPU_TIER`) environment variable if present.
fn resolve_effective_device_type_from_env(detected: wgpu::DeviceType) -> wgpu::DeviceType {
    let raw = std::env::var("OW_GPU_PROFILE")
        .ok()
        .or_else(|| std::env::var("OW_GPU_TIER").ok());
    resolve_effective_device_type(detected, raw.as_deref())
}

/// True when the active adapter tier should run `1x` UI offscreen targets for fast integrated/CPU
/// frame times instead of `2x` discrete-GPU UI supersampling (lane UI-PARITY-WIRE, AI-assisted
/// (Antigravity / Gemini 4 Neon)).
const fn is_integrated_or_cpu_device(device_type: wgpu::DeviceType) -> bool {
    matches!(
        device_type,
        wgpu::DeviceType::IntegratedGpu | wgpu::DeviceType::Cpu
    )
}

/// Formats one concise startup notice describing the active GPU tier profile (**UNVERIFIED** host profile).
pub(super) fn gpu_profile_startup_notice(effective: wgpu::DeviceType) -> String {
    match effective {
        wgpu::DeviceType::IntegratedGpu => {
            "gpu profile: IntegratedGpu fast mode active (capped dynamic lights, detail culling)".to_string()
        }
        wgpu::DeviceType::Cpu | wgpu::DeviceType::VirtualGpu => format!(
            "gpu profile: {effective:?} fast mode active (capped dynamic lights, detail culling)"
        ),
        wgpu::DeviceType::DiscreteGpu => "gpu profile: DiscreteGpu profile active".to_string(),
        wgpu::DeviceType::Other => "gpu profile: Other balanced profile active".to_string(),
    }
}

/// Per-60-frame rolling diagnostic accumulator for opt-in `OW_PERF_LOG=1` frame breakdown logging
/// (**UNVERIFIED** host diagnostic; zero work when `OW_PERF_LOG` is unset).
#[derive(Debug, Default)]
pub(super) struct PlayPerfLogState {
    frames: u32,
    scene_encode_ms_sum: f64,
    hud_ui_encode_ms_sum: f64,
    prewarm_encode_ms_sum: f64,
    total_encode_ms_sum: f64,
    light_uploads_window: u32,
    last_hud_hits_base: u64,
    last_hud_misses_base: u64,
}

impl PlayPerfLogState {
    /// Records one encoded frame and returns a formatted N6-compliant summary line every
    /// [`PERF_LOG_WINDOW_FRAMES`] frames.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_frame(
        &mut self,
        visible_draws: usize,
        culled_draws: usize,
        scene_encode_ms: f64,
        hud_ui_encode_ms: f64,
        prewarm_encode_ms: f64,
        total_encode_ms: f64,
        light_uploaded: bool,
        last_light_count: usize,
        hud_hits_total: u64,
        hud_misses_total: u64,
    ) -> Option<String> {
        self.frames = self.frames.saturating_add(1);
        if scene_encode_ms.is_finite() && scene_encode_ms >= 0.0 {
            self.scene_encode_ms_sum += scene_encode_ms;
        }
        if hud_ui_encode_ms.is_finite() && hud_ui_encode_ms >= 0.0 {
            self.hud_ui_encode_ms_sum += hud_ui_encode_ms;
        }
        if prewarm_encode_ms.is_finite() && prewarm_encode_ms >= 0.0 {
            self.prewarm_encode_ms_sum += prewarm_encode_ms;
        }
        if total_encode_ms.is_finite() && total_encode_ms >= 0.0 {
            self.total_encode_ms_sum += total_encode_ms;
        }
        if light_uploaded {
            self.light_uploads_window = self.light_uploads_window.saturating_add(1);
        }
        if self.frames < PERF_LOG_WINDOW_FRAMES {
            return None;
        }
        let n = f64::from(self.frames);
        let avg_scene = self.scene_encode_ms_sum / n;
        let avg_ui = self.hud_ui_encode_ms_sum / n;
        let avg_prewarm = self.prewarm_encode_ms_sum / n;
        let avg_total = self.total_encode_ms_sum / n;
        let window_hits = hud_hits_total.saturating_sub(self.last_hud_hits_base);
        let window_misses = hud_misses_total.saturating_sub(self.last_hud_misses_base);
        let window_hud_total = window_hits.saturating_add(window_misses);
        let hud_hit_pct = if window_hud_total > 0 {
            (window_hits as f64 / window_hud_total as f64) * 100.0
        } else {
            0.0
        };
        let line = format_perf_log_line(
            self.frames,
            visible_draws,
            culled_draws,
            avg_scene,
            avg_ui,
            avg_prewarm,
            hud_hit_pct,
            self.light_uploads_window,
            last_light_count,
            avg_total,
        );
        self.frames = 0;
        self.scene_encode_ms_sum = 0.0;
        self.hud_ui_encode_ms_sum = 0.0;
        self.prewarm_encode_ms_sum = 0.0;
        self.total_encode_ms_sum = 0.0;
        self.light_uploads_window = 0;
        self.last_hud_hits_base = hud_hits_total;
        self.last_hud_misses_base = hud_misses_total;
        Some(line)
    }
}

/// Formats one concise `OW_PERF_LOG=1` frame breakdown line using [`ow_core::fmt::fmt_f`] (N6 compliant).
#[allow(clippy::too_many_arguments)]
pub(super) fn format_perf_log_line(
    frames: u32,
    visible_draws: usize,
    culled_draws: usize,
    avg_scene_ms: f64,
    avg_ui_ms: f64,
    avg_prewarm_ms: f64,
    hud_hit_pct: f64,
    light_uploads: u32,
    last_light_count: usize,
    avg_total_ms: f64,
) -> String {
    let total_draws = visible_draws.saturating_add(culled_draws);
    let other_ms = (avg_total_ms - avg_scene_ms - avg_ui_ms - avg_prewarm_ms).max(0.0);
    format!(
        "[OW_PERF] {frames}f: draws={visible_draws}/{total_draws}(culled={culled_draws}) scene={}ms ui={}ms(hud_hit={}%) prewarm={}ms other={}ms lights_up={light_uploads}/{frames}(n={last_light_count}) total={}ms",
        fmt_f(avg_scene_ms, 2),
        fmt_f(avg_ui_ms, 2),
        fmt_f(hud_hit_pct, 1),
        fmt_f(avg_prewarm_ms, 2),
        fmt_f(other_ms, 2),
        fmt_f(avg_total_ms, 2),
    )
}

/// Default sun elevation (degrees) used when `--live-tune` sets `sun_azimuth_deg` without
/// `sun_elevation_deg` (Wave 7 W7-6; **UNVERIFIED** host dev tooling).
const LIVE_TUNE_DEFAULT_SUN_ELEVATION_DEG: f32 = 35.0;

/// Default sun azimuth (degrees) used when `--live-tune` sets `sun_elevation_deg` without
/// `sun_azimuth_deg` (Wave 7 W7-6; **UNVERIFIED** host dev tooling).
const LIVE_TUNE_DEFAULT_SUN_AZIMUTH_DEG: f32 = 0.0;

/// Maps [`crate::live_tune::LiveTuneParams`] into [`crate::render::LiveRenderOverrides`] for
/// [`SceneRenderer::set_live_render_overrides`] (Wave 7 W7-1 / W7-6; **UNVERIFIED** host dev
/// tooling). Clearing all fields back to `None` returns [`crate::render::LiveRenderOverrides::default`].
pub fn live_render_overrides_from_params(
    params: &crate::live_tune::LiveTuneParams,
) -> crate::render::LiveRenderOverrides {
    let clean = params.sanitized();
    let sun_direction = match (clean.sun_elevation_deg, clean.sun_azimuth_deg) {
        (Some(elev), Some(azim)) => Some(crate::live_tune::sun_direction_from_angles_deg(elev, azim)),
        (Some(elev), None) => Some(crate::live_tune::sun_direction_from_angles_deg(
            elev,
            LIVE_TUNE_DEFAULT_SUN_AZIMUTH_DEG,
        )),
        (None, Some(azim)) => Some(crate::live_tune::sun_direction_from_angles_deg(
            LIVE_TUNE_DEFAULT_SUN_ELEVATION_DEG,
            azim,
        )),
        (None, None) => None,
    };
    crate::render::LiveRenderOverrides {
        sun_direction,
        sun_intensity_scale: clean.sun_intensity_scale,
        sun_color_rgb: clean.sun_color_rgb,
        shadow_strength: clean.shadow_strength,
        shadow_bias: clean.shadow_bias,
        fog_density_scale: clean.fog_density_scale,
        fog_color_rgb: clean.fog_color_rgb,
        sky_tint_rgb: clean.sky_tint_rgb,
        aurora_intensity: clean.aurora_intensity,
        star_visibility: clean.star_visibility,
        cloud_brightness: clean.cloud_brightness,
    }
}

/// Maps [`crate::live_tune::LiveTuneParams`] into [`crate::postprocess::PostProcessLiveOverrides`]
/// (including nested [`crate::ink::InkLiveOverrides`]) for [`crate::postprocess::PostProcessPass::set_live_overrides`]
/// (Wave 7 W7-2 / W7-6; **UNVERIFIED** host dev tooling).
pub fn post_process_live_overrides_from_params(
    params: &crate::live_tune::LiveTuneParams,
) -> crate::postprocess::PostProcessLiveOverrides {
    let clean = params.sanitized();
    let ink = crate::ink::InkLiveOverrides {
        ink_strength: clean.ink_strength,
        depth_threshold_scale: clean.ink_depth_threshold_scale,
        normal_threshold_scale: clean.ink_normal_threshold_scale,
        far_fade_start_uu: clean.ink_far_fade_start_uu,
        far_fade_end_uu: clean.ink_far_fade_end_uu,
    }
    .sanitized();
    crate::postprocess::PostProcessLiveOverrides {
        exposure_scale: clean.exposure_scale,
        bloom_intensity: clean.bloom_intensity,
        bloom_threshold: clean.bloom_threshold,
        ssao_strength: clean.ssao_strength,
        contrast: clean.contrast,
        saturation: clean.saturation,
        ink_overrides: (!ink.is_empty()).then_some(ink),
    }
    .sanitized()
}

/// Maps [`crate::live_tune::LiveTuneParams`] into [`crate::angel_vog::AngelVogLiveOverrides`] for
/// [`crate::angel_vog::AngelVogPass::set_live_overrides`] (Wave 7 W7-4 / W7-6; **UNVERIFIED**
/// host dev tooling).
pub fn angel_vog_live_overrides_from_params(
    params: &crate::live_tune::LiveTuneParams,
) -> crate::angel_vog::AngelVogLiveOverrides {
    let clean = params.sanitized();
    crate::angel_vog::AngelVogLiveOverrides {
        brightness: clean.angel_brightness,
        dot_grid_cols: clean.angel_dot_grid_cols,
        square_cell_fill: clean.angel_square_cell_fill,
        core_white_boost: clean.angel_core_white_boost,
        alpha_scale: None,
    }
}

/// Resolves the companion camera telemetry JSON path written alongside a live-tune `F9` /
/// `capture_now` PNG snapshot (`local/live_tune_snapshot.png` -> `local/live_tune_camera.json`,
/// otherwise `<parent>/<stem>_camera.json`; Wave 7 W7-6; **UNVERIFIED** host dev tooling).
pub fn companion_camera_telemetry_path(snapshot_path: &Path) -> PathBuf {
    let file_name = snapshot_path.file_name().and_then(|n| n.to_str());
    if file_name.is_some_and(|n| n.eq_ignore_ascii_case("live_tune_snapshot.png")) {
        return snapshot_path.with_file_name("live_tune_camera.json");
    }
    let stem = snapshot_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("live_tune");
    snapshot_path.with_file_name(format!("{stem}_camera.json"))
}

/// Computes whether the top-right mission tracker (`p1.MissionNotifications`) is unlocked for
/// display in [`crate::hud_movie::Bl2HudDriver`] from `PlayWorld`'s ECHO boot state and active
/// `p1.init` bootup module (Wave 7 W7-4 / W7-6; **UNVERIFIED** live).
///
/// - Pre-ECHO opening (`!hud_booted`, e.g. `Glacial_P` before Claptrap's ECHO handover): `false`
/// - Active `Health` / `Objective` bootup reveal: `false`
/// - Post-ECHO gameplay and non-opening maps (`SouthernShelf_P`, `Ice_P`, `Sanctuary_P`): `true`
pub fn mission_tracker_unlocked_for_hud(
    hud_booted: bool,
    hud_bootup: Option<crate::hud_movie::HudBootupHudState>,
) -> bool {
    if !hud_booted {
        return false;
    }
    !hud_bootup.is_some_and(|b| {
        b.active
            && matches!(
                b.module,
                crate::hud_movie::HudBootupModule::Health
                    | crate::hud_movie::HudBootupModule::Objective
            )
    })
}

/// Live HUD warning pulse & viewport layout snapshot computed each frame from
/// [`crate::hud_movie::low_health_warning_pulse`],
/// [`crate::hud_movie::shield_depleted_warning_pulse`], and
/// [`crate::hud_movie::compute_hud_viewport_layout`] (`w5-hud-echo`, Wave 6 live wire-up;
/// **UNVERIFIED** host presentation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct LiveHudWarningState {
    pub(super) low_health_pulse: f32,
    pub(super) shield_depleted_pulse: f32,
    pub(super) viewport_layout: crate::hud_movie::HudViewportLayout,
}

impl Default for LiveHudWarningState {
    fn default() -> Self {
        Self {
            low_health_pulse: 0.0,
            shield_depleted_pulse: 0.0,
            viewport_layout: crate::hud_movie::compute_hud_viewport_layout(
                crate::hud_movie::HUD_STAGE_WIDTH,
                crate::hud_movie::HUD_STAGE_HEIGHT,
            ),
        }
    }
}

/// Maximum tracked Big Bertha cannon shell IDs retained on [`PlayDrawer`] for fire-cue dedup (`UNVERIFIED`).
const MAX_SEEN_CANNON_SHELL_IDS: usize = 256;

/// H2's scene renderer seen from the snapshot's view.
/// Live presentation-only Pandora Day/Night Matinee runtime stepped inside [`PlayDrawer::encode`]
/// (never mutates `PlayWorld` simulation so `--walk` and `--slice-gate` stay bit-identical;
/// lane PERF-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live progression).
pub(super) struct DayNightRuntime {
    pub(super) base_lights: Box<crate::lighting::SceneLights>,
    pub(super) cycle: crate::daynight::DayNightCycle,
    pub(super) elapsed_sec: f32,
    pub(super) time_scale: f32,
}

pub struct PlayDrawer {
    pub(super) plan: Option<DrawPlan>,
    pub(super) lighting: Lighting,
    /// Baseline `RimShader_Color` captured from initial lighting / level post-process so
    /// [`Self::sync_camera_post_process`] restores it cleanly when exiting a bounded
    /// `PostProcessVolume` back to global `WorldInfo` (lane W4-ECHO-TRACKER-OVERLAP; **UNVERIFIED**).
    pub(super) base_rim_color: Option<[f32; 3]>,
    /// Optional live Pandora Day/Night Matinee progression state (presentation-only; **UNVERIFIED**).
    pub(super) day_night: Option<DayNightRuntime>,
    pub(super) post_process: Option<PostProcessSettings>,
    pub(super) post_process_lut: Option<ow_assets::texture::TextureAsset>,
    /// Optional scene lights retained solely for per-camera bounded `PostProcessVolume` stacking
    /// (`SceneLights::post_process_for_camera`; lane W3-INTEGRATION-HOST, **UNVERIFIED**).
    pub(super) bounded_pp_lights: Option<Box<crate::lighting::SceneLights>>,
    /// Dirty-check cache of the last per-camera stacked `PostProcessSettings` applied to
    /// `renderer.post_process_mut()` so zero unnecessary uniform rebuilds occur when stationary.
    pub(super) last_camera_post_process: Option<PostProcessSettings>,
    pub(super) dynamic_lights: Vec<DynamicLight>,
    /// Per-frame transient dynamic combat lights (muzzle flash, elemental bursts, Phaselock orb;
    /// lane WFG-INT / WF4; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub(super) transient_lights: TransientLightPool,
    /// Camera eye position of the last GPU dynamic-light upload (`None` before first upload;
    /// lane PERF-UI-HUD-THROTTLE; **UNVERIFIED** host cache).
    pub(super) last_light_upload_eye: Option<[f32; 3]>,
    /// True if the previous GPU dynamic-light upload included any transient combat lights, so
    /// their expiry triggers an immediate clean re-upload.
    pub(super) last_light_upload_had_transient: bool,
    /// Number of dynamic lights uploaded on the most recent GPU dynamic-light update.
    pub(super) last_light_upload_count: usize,
    /// Rolling 60-frame telemetry state for opt-in `OW_PERF_LOG=1` frame breakdown logging.
    pub(super) perf_log: PlayPerfLogState,
    pub(super) terrain_meshes: Vec<TerrainMesh>,
    /// Optional explicit per-`(mesh_index, layer_slot)` cooked terrain normal-map path overrides
    /// queried ahead of `lookup_terrain_layer_normal` during `PlayDrawer::attach` (**UNVERIFIED**).
    pub(super) terrain_layer_normal_overrides: DetMap<(usize, usize), String>,
    /// Count of cooked companion terrain normal maps uploaded into `TerrainRenderer` during
    /// `PlayDrawer::attach` (`w5-visual-ink` live wire-up; **UNVERIFIED**).
    pub(super) uploaded_terrain_normal_maps: usize,
    pub(super) bsp_batches: Vec<BspSurfaceBatch>,
    pub(super) bsp_materials: DetMap<String, BspMaterialPaths>,
    /// Attached GPU BSP renderer owned by `PlayDrawer` so per-frame capped dynamic lights and
    /// `BspFogParams::with_twilight_weight` synchronize alongside `SceneRenderer` (**UNVERIFIED**).
    pub(super) bsp_renderer: Option<BspRenderer>,
    /// Upload-only RGBA texture decoder closure; taken and dropped inside [`Drawer::attach`] right after GPU upload
    /// completes so decoded UPK buffers and `DefStore`/`Scene`/`MaterialLibrary`/`SceneLighting` are freed before frame 1.
    pub(super) textures: Option<TextureSource>,
    /// Upload-only GPU-native texture decoder closure; taken and dropped inside [`Drawer::attach`] right after GPU upload.
    pub(super) gpu_textures: Option<GpuTextureSource>,
    /// Effective wgpu adapter [`wgpu::DeviceType`] applied to [`SceneRenderer::configure_for_device_type`]
    /// (detected from the real adapter, optionally overridden by `OW_GPU_PROFILE`; **UNVERIFIED** host profile).
    pub(super) adapter_device_type: Option<wgpu::DeviceType>,
    /// Ensures the startup GPU profile notice prints at most once per `PlayDrawer`.
    pub(super) gpu_profile_logged: bool,
    pub(super) renderer: Option<SceneRenderer>,
    /// The placeholder first-person overlay (lane H4-WEAPON) and the last shot it draws.
    pub(super) overlay: Option<crate::overlay::Overlay>,
    pub(super) shot: Option<ShotView>,
    pub(super) hud: Option<HudSnapshot>,
    pub(super) view: Option<ViewPose>,
    pub(super) finished: bool,
    pub(super) size: Option<(u32, u32)>,
    pub(super) window: Option<(u32, u32)>,
    /// The start screenshot after this many presented frames (or on the last frame, [`start_shot_due`]), and the
    /// end one when the snapshot says finished.
    pub(super) start_shot: Option<(u64, PathBuf)>,
    pub(super) end_shot: Option<PathBuf>,
    pub(super) presented: u64,
    pub(super) last_present: Option<Instant>,
    pub(super) report: Rc<RefCell<PlayDrawReport>>,
    /// Maya's first-person arms, drawn over the scene when given (lane H6-SKIN, `crate::anim::arms`).
    pub(super) arms: Option<crate::anim::arms::ArmsLayer>,
    /// Fixed campaign clock while waking. Resume by delta so a pause cannot
    /// fast-forward a new action on the first frame back in control.
    arms_time: Duration,
    /// Assembled 3D Gestalt weapon slots synced with the active loadout slot and rendered into Maya's shared
    /// first-person reverse-Z depth buffer (lane G4, `crate::viewmodel::LoadoutVisuals`).
    pub(super) weapons: Option<LoadoutVisuals>,
    /// Live 3D VFX state & renderer (muzzle flashes, bullet tracers, impact sparks, Phaselock orb; lanes G2/G4).
    pub(super) vfx_state: VfxState,
    /// Ambient Sanctuary particle emitters + camera-local sunlit Pandora dust motes (lane VP5).
    pub(super) ambient_vfx: Option<AmbientVfxState>,
    pub(super) vfx_renderer: Option<VfxRenderer>,
    pub(super) vfx_sim_time: Duration,
    /// Camera-space first-person weapon/arms feel offset `(pos_uu, [pitch, yaw, roll]_rad)` from the latest snapshot.
    pub(super) feel_offset: ([f32; 3], [f32; 3]),
    /// Compact first-person loadout + Phaselock HUD data from the latest snapshot (lane G4).
    pub(super) loadout_hud: Option<LoadoutHudView>,
    /// Third-person skinned pawns drawn in the scene pass (lane H-PAWNS, `crate::anim::pawns`).
    pub(super) pawns: Option<PawnLayer>,
    /// Optional dynamic spawner for newly appeared enemy pawns (loot markers spawn automatically).
    pub(super) pawn_spawner: Option<PawnSpawner>,
    /// Optional windowed Ruffle UI + WGSL `UiCompositor` pass (lane H-PLAY-SYNC).
    pub(super) ui: Option<WindowedUiLayer>,
    /// Optional live-play Wwise audio bridge (default `None` so headless / `--slice-gate` / tests stay silent; lane A3).
    pub(super) audio: Option<PlayAudioBridge>,
    /// Previous `Snapshot::sim_time` seen by the audio bridge (`None` on first frame so `audio_dt` starts at `0.0`).
    pub(super) audio_sim_time: Option<Duration>,
    /// Queued dynamic door GPU transform updates buffered from `snapshot()` and flushed in `encode()`.
    pub(super) pending_door_updates: Vec<DoorTransformUpdate>,
    /// Queued dynamic loot container GPU transform updates buffered from `snapshot()` and flushed in `encode()`.
    pub(super) pending_loot_updates: Vec<LootTransformUpdate>,
    /// Optional 3D Gestalt weapon slot builder for rebuilding changed loadout slots on loot/vendor buy (lane I2).
    pub(super) weapon_builder: Option<WeaponSlotBuilder>,
    /// Optional 256px mip-capped 3D weapon thumbnail builder avoiding full 2048² BCn CPU decode for backpack thumbs.
    pub(super) thumb_weapon_builder: Option<WeaponSlotBuilder>,
    /// Optional 3D non-weapon gear builder reusing Sanctuary's loaded packages/materials (lane T1-WIRE).
    pub(super) gear_builder: Option<GearSlotBuilder>,
    /// Last synced loadout revision and pending updated slots waiting for GPU upload in `encode()`.
    pub(super) last_loadout_revision: u64,
    pub(super) pending_loadout_sync: Option<Vec<LoadoutSlot>>,
    /// Latest requested active weapon slot index (applied again after `sync_slots` expands the slot vector).
    pub(super) pending_active_slot: Option<usize>,
    /// Pre-assembled 3D weapon visuals (e.g. Chapter 1 starter pistol on unarmed `Glacial_P` start) swapped
    /// in on `loadout_slots_sync` in 0 ms without synchronous UPK/texture decode (lane W5-INT; **UNVERIFIED**).
    pub(super) prewarmed_weapon_slots: Vec<crate::viewmodel::WeaponVisualSlot>,
    /// Active interactive vendor shop overlay view, if open (lane I2).
    pub(super) vendor_ui: Option<VendorOverlayView>,
    /// Active interactive ECHO inventory & backpack overlay view, if open (zero-clone `Arc`; lanes INV3/P5).
    pub(super) inventory_ui: Option<Arc<InventoryOverlayView>>,
    /// Optional cooked package directory passed from `main.rs` for lazy 3D weapon thumbnail & Maya assembly
    /// (`None` in headless/synthetic tests; lane VP-INV3).
    pub(super) cooked: Option<PathBuf>,
    /// Lazy 3D weapon + 4x4 SDF gear thumbnail renderer, LRU cache, and occlusion-aware compositor.
    /// Kept `None` until the first frame `inventory_ui.is_some()` AND `WindowedUiLayer::is_bl2_inventory_ready()`
    /// (or Inspect mode opens) unless opt-in background pre-warm is enabled (lanes VP-INV3/P3/P5/T1-WIRE).
    pub(super) inventory_thumbs: Option<InventoryThumbLayer>,
    /// Strictly lazy 3rd-person Maya ECHO display actor stage (initialized ONLY on the first visible
    /// non-compare, non-inspect open-inventory frame or via opt-in background pre-warm; lanes P4/P5/T1-WIRE).
    pub(super) inventory_maya: Option<InventoryMayaStage>,
    /// Framing/shading preset for [`Self::inventory_maya`].
    pub(super) maya_stage_config: MayaStageConfig,
    /// Optional shared [`ActionBridge`] used by [`PlayDrawer::window_event`] to deliver typed Inventory mouse
    /// commands back to [`PlayWorld::step`] (lane P5).
    pub(super) action_bridge: Option<ActionBridge>,
    /// Pure Inventory pointer state machine for hover, click/double-click, drag-and-drop, and Inspect orbit/zoom.
    pub(super) inventory_pointer: InventoryPointerState,
    /// Loaded map display name synced into `StatusMenuTabState::map` while StatusMenu is open (lane A6).
    pub(super) map_name: String,
    /// Last synchronized `UI_StatusMenu` tab (mirrors `ui.active_status_tab()` when attached; lane A6).
    pub(super) active_status_tab: StatusMenuTab,
    /// Last player level used to seed `MayaSkillTreeState` points (prevents per-frame revision churn; lane A6).
    pub(super) seeded_skill_level: Option<u32>,
    /// Last `MayaSkillTreeState::revision()` published over `ActionBridge` to `PlayWorld` (0 idle work; lane SM2).
    pub(super) last_published_skill_revision: u64,
    /// Latest physical window pointer coordinates `(px, py)` for `WindowedUiLayer::handle_status_tab_click`.
    pub(super) last_cursor_physical_pos: Option<(f32, f32)>,
    /// Smooth 200 ms open / 140 ms close tween + mouse-parallax sway presentation controller (lane T1-WIRE).
    pub(super) inv_presentation: InventoryPresentationController,
    /// Opt-in zero-stall background Inventory pre-warm (enabled for windowed `--play`, disabled in unit tests).
    pub(super) inventory_prewarm_enabled: bool,
    /// Set once all background pre-warm slices finish so closed gameplay runs 0 ns / 0 GPU pre-warm work.
    pub(super) inventory_prewarm_done: bool,
    /// Non-blocking receiver delivering off-thread decoded Maya CPU assets (`PreparedMayaAssets`).
    pub(super) prewarm_maya_rx: Option<mpsc::Receiver<Result<PreparedMayaAssets, String>>>,
    /// Non-blocking receiver delivering off-thread pre-parsed `Startup.upk` + 4 base gear meshes.
    pub(super) prewarm_startup_rx: Option<mpsc::Receiver<Result<PrewarmedStartupContext, String>>>,
    /// Equipped weapon `LoadoutSlot`s primed 1-per-idle-frame from `self.weapons` before first Inventory open.
    pub(super) prewarm_loadout_slots: Vec<LoadoutSlot>,
    /// Next equipped weapon slot index (`0..4`) to prime during idle closed-inventory frames.
    pub(super) prewarm_primed_weapons: usize,
    /// Optional starter `InventoryOverlayView` pre-synced once during idle pre-warm so `owRows` + `$WillowBody`
    /// glyphs + Vulkan pipelines are hot before the player ever presses `Tab`/`I` (lane T1-WIRE).
    pub(super) prewarm_inventory_view: Option<InventoryOverlayView>,
    /// Set once `prewarm_inventory_view` has synced & settled into `StatusMenu.swf`.
    pub(super) prewarm_ui_synced: bool,
    /// Tracks previous open-inventory state so CPU base-mesh caches can be released once on close.
    pub(super) last_inventory_open: bool,
    /// True on the very first frame Inventory ever opens so `presented()` records `first_inventory_open_ms`.
    pub(super) measuring_first_open: bool,
    /// True after the first-open frame has been measured once in this session.
    pub(super) recorded_first_open: bool,
    /// Encode start instant for measuring exact first-open frame latency even on frame 1.
    pub(super) first_open_encode_start: Option<Instant>,
    /// Active interaction prompt banner drawn alongside `UI_HUD` (lane I1).
    pub(super) interact_prompt: Option<String>,
    /// Latest Mission Log view pushed by `SanctuaryFireMissionState` (lane SL3; 0-render idle cache).
    pub(super) sanctuary_mission_log_view: Option<MissionLogTabView>,
    /// Active top-right HUD mission tracker state from `Snapshot::mission_tracker` (lane SL3).
    pub(super) mission_tracker: Option<MissionTrackerState>,
    /// Live interactive play down/respawn phase from `Snapshot::down_phase` (lane SL3).
    pub(super) down_phase: DownPhase,
    /// Remaining FFYL bleed-out fraction in `0.0..=1.0` from `Snapshot::ffyl_remaining_ratio` (lane SL3).
    pub(super) ffyl_remaining_ratio: Option<f32>,
    /// True while Second Wind banner is active from `Snapshot::second_wind_active` (lane SL3).
    pub(super) second_wind_active: bool,
    /// Optional top-center status toast text from `Snapshot::status_toast` (lane SL3).
    pub(super) status_toast: Option<String>,
    /// Optional FFYL sub-prompt override (e.g. Give Up hold progress; Wave 2).
    pub(super) injured_tip: Option<String>,
    /// Progressive FFYL / Bleed-Out / Death Cam / New-U / Second Wind GPU post-process params (Wave 2).
    pub(super) down_post_process: DownPostProcessParams,
    /// Camera eye-height / roll / pull-back overlay from `Snapshot::down_camera` (Wave 2).
    pub(super) down_camera: DownCameraOverlay,
    /// Active interactive Pause Menu state when open (Wave 2).
    pub(super) pause_menu: Option<PauseMenuState>,
    /// True while Pause -> `UI_Options.Options` SWF submenu is open (`Snapshot::pause_options_open`).
    pub(super) pause_options_open: bool,
    /// Live Pause -> `UI_Options.Options` menu state (`Snapshot::pause_options_menu`).
    pub(super) pause_options_menu: Option<crate::pause_movie::OptionsMenuState>,
    /// Monotonic level-up counter forwarded into `Bl2HudState::level_up_count` so native `p1.levelup` fires cleanly.
    pub(super) level_up_count: u32,
    /// Environment `SkeletalMeshActor` layer (den holes, cloth/banners) + glowing cyan
    /// `Skel_BullymongPile` rendered via `Sm3SkinnedRuntime` with atomic fallback.
    pub(super) world_skeletal_props: WorldSkeletalPropLayer,
    /// Non-blocking background loader for `WorldSkeletalPropLayer`, `Skel_BullymongPile` SM3,
    /// cooked `ClaptrapEye`, and 3D `AkAmbientSound` placements.
    pub(super) world_map_extras_handle: Option<WorldMapExtrasLoadHandle>,
    /// Pre-configured 3D `AkAmbientSound` placements awaiting `self.audio` ingestion (tests/manual wiring).
    pub(super) pending_ambient_sounds: Option<Vec<ow_assets::scene::AmbientSoundPlacement>>,
    /// 3D tumbling boulder + standalone 3D `ClaptrapEye` quest pickup GPU renderer.
    pub(super) dynamic_3d_props: Option<Dynamic3dPropRenderer>,
    /// Active `ThrownRockVisualSample` boulders copied from `ProjectileVisualFrame` for 3D rendering.
    pub(super) pending_thrown_rocks: Vec<crate::projectiles::ThrownRockVisualSample>,
    /// World pose `(pos_uu, yaw_rad)` of the dropped 3D `ClaptrapEye` quest pickup (`Snapshot::claptrap_eye_pickup_pose`).
    pub(super) claptrap_eye_pickup_pose: Option<([f32; 3], f32)>,
    /// Tracked actor IDs that currently hold an active `StoryActorPoseOverride` so departed actors clear cleanly.
    pub(super) applied_story_actor_override_ids: std::collections::BTreeSet<String>,
    /// Tracked actor IDs that currently hold a `look_at_target_uu` so departed actors clear cleanly (Wave A2-1).
    pub(super) applied_story_actor_look_at_ids: std::collections::BTreeSet<String>,
    /// Placement-only [`ow_assets::scene::Scene`] retained for dynamic actor registration and
    /// `find_placements_for_actor` UPK path lookup (`InterpActor_30`, `SnowClump1/2`; Wave A2-1).
    pub(super) dynamic_actors_scene: Option<ow_assets::scene::Scene>,
    /// Queued `(actor_path, visible)` overrides waiting for renderer attach or next `encode()` flush.
    pub(super) pending_visibility_overrides: Vec<(String, bool)>,
    /// Retained history of applied visibility overrides replayed when dynamic actors register asynchronously.
    pub(super) replay_visibility_overrides: DetMap<String, bool>,
    /// True when `renderer.reset_actor_visibility()` must run on the next `encode()` (map reload / reset).
    pub(super) pending_visibility_reset: bool,
    /// Pre-configured cooked map soundscape awaiting `self.audio` attach (`with_audio`; Wave A2-1).
    pub(super) pending_soundscape: Option<ow_assets::sound_volumes::MapSoundscapeExtraction>,
    /// True when a non-empty cooked map soundscape (`WillowReplicatedAmbientSound` / `WwiseSoundVolume`)
    /// is active, suppressing legacy `PlayAudioCue::GlacialAmbience` (prevents double blizzard wind!).
    pub(super) soundscape_active: bool,
    /// Cooked `Glacial_P.upk` Cascade SubUV weather textures awaiting GPU upload into `VfxRenderer`.
    pub(super) pending_weather_textures: Option<crate::ambient_vfx::CookedGlacialWeatherTextures>,
    /// Previous camera eye position (uu) used to compute finite, teleport-clamped camera velocity for
    /// `PSA_Velocity` + `VelocityInheritParent` weather streaks (Wave A2-1; **UNVERIFIED**).
    pub(super) last_ambient_cam_pos: Option<[f32; 3]>,
    /// Cooked `WillowSkelControl_LookAtActor` specs extracted from character/enemy packages and applied
    /// onto `self.story_actors` as archetypes become ready (Wave A2-1; **UNVERIFIED**).
    pub(super) pending_archetype_look_at_controls: Vec<(
        ow_assets::story_cast::StoryActorArchetype,
        Vec<crate::anim::tree::data::SkelControlLookAtSpec>,
    )>,
    /// Last `story_actors.loaded_archetype_count()` observed so late async cast loads receive look-at controls.
    pub(super) last_story_cast_archetype_count: usize,
    /// Diagnostic counters for cooked `AnimNotify_AkEvent` foley dispatches & VO-prefix skips (Wave A2-1).
    pub(super) anim_notify_foley_dispatched: u64,
    pub(super) anim_notify_vo_suppressed: u64,
    /// Per-`(actor_id, event_name)` last dispatch timestamp (s) enforcing a minimum cooldown on
    /// rapid Claptrap servo/pneumatic notifies across looping idle/wave wraps (`UNVERIFIED`).
    pub(super) anim_notify_servo_last_sec: std::collections::BTreeMap<(String, String), f32>,
    /// Active Eye-Rip sole audio authority flag (`Snapshot::has_cooked_eye_rip_audio_authority`).
    pub(super) has_cooked_eye_rip_audio_authority: bool,
    /// Active Eye-Rip RGB color scale flash (`Snapshot::eye_rip_color_scale`, e.g. `[3.0, 3.0, 3.0]`).
    pub(super) eye_rip_color_scale: Option<[f32; 3]>,
    /// True when the overhead rotating fan in Claptrap's Place must be hidden (`Snapshot::hide_rotating_fan`).
    pub(super) hide_rotating_fan: bool,
    /// True while Claptrap's damaged eye socket emits sparks (`Snapshot::eye_sparks_active`).
    pub(super) eye_sparks_active: bool,
    /// Periodic spawn accumulator for Claptrap's eye-socket sparks while `eye_sparks_active` is true.
    pub(super) eye_sparks_accum: f32,
    /// Deduplication set for one-shot Eye-Rip cinematic audio events (prevents double/triple playback).
    pub(super) played_eye_rip_cinematic_events: std::collections::BTreeSet<String>,
    /// Active wake-up intro elapsed clock (`Some(t)` while waking up, keeping arms on a single 1x clock).
    pub(super) active_wake_elapsed: Option<f32>,
    /// Active floor footstep surface from `Snapshot::footstep_surface` (drives footsteps + impact VFX).
    pub(super) footstep_surface: crate::audio::FootstepSurface,
    /// Non-blocking background worker decoding newly looted `WeaponVisualSlot`s off the render thread.
    pub(super) async_weapon_worker: Option<AsyncWeaponVisualWorker>,
    /// Pending loadout slots waiting for off-thread weapon visual decoding while keeping the previous mesh visible.
    pub(super) pending_async_loadout_slots: Option<Vec<LoadoutSlot>>,
    /// 240+ FPS sub-tick render-frame interpolator bridging 60 Hz simulation ticks cleanly.
    pub(super) render_interp: RenderFrameInterpolator,
    /// Reusable scratch buffer holding interpolated story actor instances per render frame.
    pub(super) interp_story_actors_scratch: Vec<crate::story_actors::StoryActorDrawInstance>,
    /// Active interactive Fast Travel menu state when open (Wave 2).
    pub(super) fast_travel_menu: Option<FastTravelMenuState>,
    /// Rich vendor card/ammo/health details synced from `PlayWorld` over `ActionBridge` (Wave 2).
    pub(super) vendor_details: Option<VendorMovieDetails>,
    /// 3D thumbnail recipes for visible Vendor stock/sell rows & IOTD (Wave 2).
    pub(super) vendor_thumb_payload: Option<VendorThumbPayload>,
    /// Active in-world 3rd-person Maya materialization visual pose during `ReMaterializing` (Wave 2).
    pub(super) rerez_visual: Option<RerezMayaVisual>,
    /// Strictly lazy in-world 3rd-person Maya mesh renderer for `ReMaterializing` (Wave 2; cyan hologram).
    pub(super) rerez_maya: RerezMayaRenderer,
    /// Strictly lazy natural cel-shaded 3rd-person Maya podium renderer for `Menumap.upk` (lane WE-POLISH).
    pub(super) podium_maya: RerezMayaRenderer,
    /// GPU-skinned 3D cooked opening-campaign story NPC, enemy, and boss renderer (lane STORY-C3,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub(super) story_actors: crate::story_actors::StoryActorLayer,
    /// Optional pre-spawned background cast load handle passed from `main.rs` (`None` once ingested).
    pub(super) story_cast_handle: Option<crate::story_actors::StoryCastLoadHandle>,
    /// Visible story actor draw instances copied from the latest `Snapshot::story_actors`.
    pub(super) pending_story_actors: Vec<crate::story_actors::StoryActorDrawInstance>,
    /// GPU-skinned 3D cooked skeletal loot containers (Bullymong piles, chests, boxes, lockers).
    pub(super) loot_container_meshes: crate::loot_meshes::LootContainerMeshLayer,
    /// Optional pre-spawned background skeletal loot-container template loader passed from `main.rs`.
    pub(super) loot_container_meshes_handle: Option<crate::loot_meshes::LootContainerMeshLoadHandle>,
    /// Visible skeletal loot-container transforms copied from `Snapshot::loot_container_updates`.
    pub(super) pending_loot_container_updates: Vec<crate::interact::LootContainerTransformUpdate>,
    /// GPU 3D dropped & perched world pickup mesh renderer (lane W5-INT / W5-5; **UNVERIFIED**).
    pub(super) world_pickups: crate::loot_meshes::WorldPickupMeshLayer,
    /// Optional pre-spawned background static world-pickup catalog loader passed from `main.rs`
    /// so ammo/cash/health/eridium/gun drops resolve in 0 ms without synchronous `DefStore::open`
    /// (Wave 7B / W7-5; **UNVERIFIED**).
    pub(super) static_pickup_catalog_handle:
        Option<crate::loot_meshes::StaticPickupCatalogLoadHandle>,
    /// Visible 3D world pickups copied from `Snapshot::loot_pickups_3d`.
    pub(super) pending_loot_pickups_3d: Vec<crate::loot::LootPickup3dVisual>,
    /// Opening Chapter 1 `Glacial_P` fade-from-white overlay opacity (`SeqAct_CameraFade_2`, `5.0 s`).
    pub(super) opening_fade_from_white_alpha: f32,
    /// Active live VM-native Kismet `SeqAct_CameraFade` overlay state (`alpha` + linear RGB color;
    /// replaces hardcoded white fade when active; `Phase 4A`, **UNVERIFIED**).
    pub(super) kismet_camera_fade: Option<ow_mission::kismet::KismetCameraFadeState>,
    /// Standalone live Matinee `InterpTrackFade` alpha (`[0.0, 1.0]`) bridged when no
    /// `InterpTrackDirector` camera cut is active (`Phase 4A`, **UNVERIFIED**).
    pub(super) live_matinee_fade_alpha: Option<f32>,
    /// Last `ActionBridge` identity seen by `PlayDrawer::snapshot` (clears stale Kismet fade on swap).
    pub(super) last_kismet_bridge_key: Option<usize>,
    /// One-shot live Matinee `AkEvent` names consumed on the most recent `PlayDrawer::snapshot` call.
    pub(super) last_bridged_matinee_ak_events: Vec<String>,
    /// Active graphic-novel freeze-frame boss intro splash card from `Snapshot::boss_intro_card`.
    pub(super) boss_intro_card: Option<crate::overlay::BossIntroCardView>,
    /// Native `p1.WorldDiscovery` state from `Snapshot::world_discovery`.
    pub(super) world_discovery: Option<crate::hud_movie::WorldDiscoveryHudState>,
    /// Per-`sequence_id` elapsed display timer for `world_discovery` so area discovery banners
    /// auto-expire cleanly after `HUD_WORLD_DISCOVERY_AUTO_EXPIRE_SEC` (~3.5 s) while walking
    /// around (lane W4-ECHO-TRACKER-OVERLAP; **UNVERIFIED** live).
    pub(super) world_discovery_timer: Option<(u64, f32)>,
    /// Native `p1.minimapEcho.echo` state from `Snapshot::echo_caller`.
    pub(super) echo_caller: Option<crate::hud_movie::EchoCallerHudState>,
    /// Native `p1.MissionNotifications` state from `Snapshot::mission_fanfare`.
    pub(super) mission_fanfare: Option<crate::hud_movie::MissionFanfareHudState>,
    /// Native `p1.init` HUD bootup state from `Snapshot::hud_bootup`.
    pub(super) hud_bootup: Option<crate::hud_movie::HudBootupHudState>,
    /// True once the ECHO HUD has booted (`Snapshot::hud_booted`).
    pub(super) hud_booted: bool,
    /// Projected 3D world-space mission waypoint for native `HUD.swf` `"objective clip"`.
    pub(super) world_waypoint: Option<crate::hud_movie::WorldWaypointHudState>,
    /// Active post-respawn `Reconstruction` cost notice fallback timer when native HUD is absent (Wave 2).
    pub(super) active_respawn_notice: Option<(RespawnCostNotice, f32)>,
    /// Extracted `Startup.upk` Badass Rank / Challenges view cached for `WindowedUiLayer` sync (Wave 2).
    pub(super) extracted_badass_rank_view: Option<BadassRankTabView>,
    /// World-space floating damage numbers from the latest snapshot (lane WAB-INT; UNVERIFIED).
    pub(super) floating_damage: Vec<FloatingDamageView>,
    /// World-space overhead enemy health/shield/status bars from the latest snapshot (lane WAB-INT; UNVERIFIED).
    pub(super) enemy_health_bars: Vec<OverheadEnemyBarView>,
    /// Active bottom-center NPC dialog subtitle banner from the latest snapshot (lane WAB-INT; UNVERIFIED).
    pub(super) dialog_subtitle: Option<DialogSubtitleView>,
    /// Active native Front-End Main Menu / Character Select state from the latest snapshot (lane WAB-INT; UNVERIFIED).
    pub(super) front_end_menu: Option<FrontEndMenuState>,
    /// Active Front-End `UI_Options.Options` state synced from `PlayWorld` (`MENUMAP-EXACT-1`).
    pub(super) front_end_options_menu: Option<crate::pause_movie::OptionsMenuState>,
    /// True while the user is dragging the mouse to orbit `Menumap`'s 360° camera (`MENUMAP-EXACT-1`).
    pub(super) menumap_orbit_dragging: bool,
    /// Last physical cursor position while dragging `Menumap`'s orbital camera (`MENUMAP-EXACT-1`).
    pub(super) menumap_drag_last_pos: Option<(f32, f32)>,
    /// Live wgpu instance/adapter forwarded from `app.rs` (`AdapterDrawer::configure_wgpu_context`)
    /// so `WindowedUiLayer` reuses the host's live GPU context for `LoadCharacterMovieStage`.
    pub(super) wgpu_context: Option<(wgpu::Instance, wgpu::Adapter)>,
    /// Presentation-only elapsed seconds on `Menumap` driving background Claptrap skits and waterfall
    /// spray even while `PlayWorld` simulation ticks stay paused (`MENUMAP-EXACT-1`; UNVERIFIED).
    pub(super) menumap_elapsed_sec: f32,
    /// Live rotating minimap state from the latest snapshot (lane WD-INT / WD3; UNVERIFIED).
    pub(super) minimap: Option<MinimapOverlayState>,
    /// Active reticle hitmarker confirmation state from the latest snapshot (lane WD-INT / WD3; UNVERIFIED).
    pub(super) hitmarker: Option<HitmarkerOverlayState>,
    /// Directional incoming-damage arcs from the latest snapshot (lane WD-INT / WD3; UNVERIFIED).
    pub(super) directional_damage: Vec<DirectionalDamageArc>,
    /// Active floating `+XP` popups from the latest snapshot (lane WD-INT / WD3; UNVERIFIED).
    pub(super) xp_popups: Vec<XpPopupEntry>,
    /// Active `"LEVEL UP!"` banner from the latest snapshot (lane WD-INT / WD3; UNVERIFIED).
    pub(super) level_up_banner: Option<LevelUpBannerState>,
    /// First-person ADS / melee / grenade combat viewmodel pose from the latest snapshot (lane WD-INT / WD1; UNVERIFIED).
    pub(super) combat_viewmodel_pose: CombatViewmodelPose,
    /// Native `UI_HUD.HUD` 6-Vault-Hunter class icon, active drain, buff slots, and shield-break pulse (lane WD-INT / WD7; UNVERIFIED).
    pub(super) hud_skill_class: Option<Bl2HudSkillClassOverlay>,
    /// Smoothly interpolated ADS horizontal FOV in degrees (`None` when hip-firing; lane WD-INT / WD1; UNVERIFIED).
    pub(super) effective_fov_deg: Option<f32>,
    /// Active boss title-card horizontal FOV override (`50° -> 45°` vertical FOV lead-in matching
    /// `Glacial_Dynamic.upk` `InterpData_1` `Camera2`; `None` outside active boss title-card framing;
    /// lanes L6-3 / L8-2; UNVERIFIED).
    pub(super) title_card_fov_deg: Option<f64>,
    /// Optional live `World` Matinee director camera override (pose, `FOVAngle`, fade, and color scale
    /// from [`crate::world::matinee::MatineeRuntime::active_director_camera_state`]; lane L8-2; UNVERIFIED).
    pub(super) matinee_director_camera: Option<crate::world::matinee::DirectorCameraState>,
    /// Live player grenade count `(current, max)` for native `UI_HUD.HUD` (lane WD-INT / WD1; UNVERIFIED).
    pub(super) grenade_counts: Option<(u32, u32)>,
    /// Active full-screen magnifying scope optic overlay state (`None` when hip-firing/iron-sighting; lane WE-INT / WE2).
    pub(super) scope_overlay: Option<ScopeOverlayState>,
    /// True when the 1st-person arms + weapon viewmodel should be suppressed (Front-End menu or magnifying scope; lane WE-INT / WE1).
    pub(super) hide_viewmodel_for_scope: bool,
    /// True when the hip-fire crosshair should be suppressed while aiming down sights (lane WE-INT / WE1).
    pub(super) hide_hip_crosshair: bool,
    /// Live `Menumap.upk` 3rd-person Vault Hunter podium placement `(feet_world_uu, rotation)` (lane WE-INT / WE3).
    pub(super) menu_podium_avatar: Option<([f32; 3], Rotator)>,
    /// Active Vault Hunter class selected for `Menumap`'s live 3D `PlayerStandIn_2` podium (lane WFG-INT / WF2).
    pub(super) active_podium_class: VaultHunterClass,
    /// Optional non-Sanctuary biome atmosphere lighting/fog tint (`None` on Sanctuary & Menumap;
    /// lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub(super) biome_atmosphere: Option<crate::fast_travel_station::BiomeAtmosphereHint>,
    /// Compact Catch-A-Ride driving HUD telemetry while seated in a vehicle (`None` on foot;
    /// lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub(super) driving_vehicle_hud: Option<crate::sim::DrivingVehicleHudSnapshot>,
    /// Map name for which dual-slot map music was most recently switched (Wave 2; **UNVERIFIED**).
    pub(super) last_music_map: Option<String>,
    /// Live Big Bertha cannon shell visuals drained from Wave 2 bridge state (`UNVERIFIED`).
    pub(super) pending_cannon_shells: Vec<crate::projectiles::CannonShellVisualSample>,
    /// Active Big Bertha cannon shell `(last_pos_uu, blast_radius_uu)` tracked by shell ID so
    /// shell launches trigger `BOOM_BEWM_CANNON_FIRE_SFX` and shell detonations trigger
    /// `VfxState::spawn_boom_bewm_cannonball_burst` (`w4-sound-foley` / `w5-arms-vfx`; **UNVERIFIED**).
    pub(super) active_cannon_shells: BTreeMap<u64, ([f32; 3], f32)>,
    /// Bounded set of already-announced Big Bertha cannon shell IDs (prevents duplicate fire SFX; **UNVERIFIED**).
    pub(super) seen_cannon_shell_ids: std::collections::BTreeSet<u64>,
    /// Deduplication latch ensuring `HAMMERLOCK_EYE_FIX_SFX` fires once per eye-repair beat (**UNVERIFIED**).
    pub(super) hammerlock_eye_fix_dispatched: bool,
    /// Cooldown pacing Captain Flynt's periodic sweeping `spawn_flynt_fire_wave_burst` during attacks (**UNVERIFIED**).
    pub(super) flynt_fire_wave_cooldown_sec: f32,
    /// Recent boss Wwise event names dispatched on the latest snapshot / direct boss-event call (**UNVERIFIED**).
    pub(super) last_dispatched_boss_sfx_events: Vec<&'static str>,
    /// Live HUD warning pulse & uniform viewport layout state (`w5-hud-echo`; **UNVERIFIED**).
    pub(super) live_hud_warning_state: LiveHudWarningState,
    /// Live boss/MIRV grenade fuse warning indicators drained from Wave 2 bridge state (`UNVERIFIED`).
    pub(super) pending_grenade_warnings: Vec<crate::projectiles::GrenadeWarningIndicator>,
    /// Rich vehicle HUD state (`VehicleHudState` with health, boost, turret heat, seat/exit prompts)
    /// bridged from `PlayWorld` (`UNVERIFIED`).
    pub(super) bridged_vehicle_hud: Option<crate::hud_movie::VehicleHudState>,
    /// Most recent computed [`crate::hud_movie::ActionSkillHudCue`] (`UNVERIFIED`).
    pub(super) last_action_skill_hud_cue: Option<crate::hud_movie::ActionSkillHudCue>,
    /// Most recent computed [`crate::missions_movie::MissionTurnInBanner`] (`UNVERIFIED`).
    pub(super) last_mission_turn_in_banner: Option<crate::missions_movie::MissionTurnInBanner>,
    /// Most recent computed [`crate::vendor_movie::VendorAmmoRefillCue`] (`UNVERIFIED`).
    pub(super) last_vendor_ammo_refill_cue: Option<crate::vendor_movie::VendorAmmoRefillCue>,
    /// Most recent formatted unspent skill points badge (`UNVERIFIED`).
    pub(super) last_unspent_points_badge: Option<String>,
    /// Manufacturer-calibrated weapon firing glow impulse mirror (`FiringGlowImpulse::for_manufacturer`;
    /// synchronized with `LoadoutVisuals::glow_impulse_mut`; **UNVERIFIED**).
    pub(super) firing_glow_impulse: crate::viewmodel::FiringGlowImpulse,
    /// Last active weapon manufacturer synced into `firing_glow_impulse` (`UNVERIFIED`).
    pub(super) last_glow_manufacturer: Option<String>,
    /// True once a real `VoiceOverBus` story/ECHO dialog line has been queued or played on `self.audio`,
    /// letting `resolved_echo_and_subtitle` treat `audio.engine().active_dialog()` as authoritative
    /// without letting stale fallback timers resurrect finished ECHO banners (UNVERIFIED host sync).
    pub(super) audio_saw_story_dialog: bool,
    /// Accumulator pacing periodic elemental status-tick VFX particles on afflicted enemies (lane WAB-INT; UNVERIFIED).
    pub(super) status_vfx_accum: f32,
    /// Horizontal world field of view in degrees at 16:9 (`MIN_FOV_DEG..=MAX_FOV_DEG`, default
    /// [`PLAY_DEFAULT_FOV_DEG`]; first-person arms and 3D held weapon stay at [`DEFAULT_FOV_DEG`] = 70 deg; lane F2).
    pub(super) fov_deg: f64,
    /// The target format, for screenshots that draw the arms too.
    pub(super) format: Option<wgpu::TextureFormat>,
    /// Live screen-space `Part_VoG_Echo` Angel/Lilith hologram state synced from active dialog /
    /// ECHO calls (Wave 5 P5-01 / P5-19).
    pub(super) angel_vog_state: crate::angel_vog::AngelVogState,
    /// Optional cooked `Part_VoG_Echo` textures & material params extracted from BL2 packages.
    pub(super) angel_vog_assets: Option<ow_assets::vog_assets::VogEchoAssets>,
    /// Translucent WGSL screen-space `Part_VoG_Echo` hologram render pass encoded right after
    /// postprocess/3D scene and right before HUD/UI overlays (Wave 5 P5-01 / P5-19).
    pub(super) angel_vog_pass: Option<crate::angel_vog::AngelVogPass>,
    /// Most recent live [`HostUserOptions`] applied to `audio` (4-bus volumes) and `fov_deg`.
    pub(super) user_options: crate::pause_movie::HostUserOptions,
    /// Monotonic revision of the last [`HostUserOptions`] applied from the Wave 5 bridge channel.
    pub(super) last_applied_options_rev: u64,
    /// Live Aim Down Sights blend (`0.0..=1.0`) from `Snapshot::active_ads_blend`.
    pub(super) active_ads_blend: f32,
    /// Live player sprint state from `Snapshot::player_sprinting`.
    pub(super) player_sprinting: bool,
    /// Previous frame's `PhaselockOrb::remaining` (s) used to detect early target kills when no
    /// explicit bridge kill event arrived (**UNVERIFIED**).
    pub(super) last_phaselock_orb_remaining: f32,
    /// Opened loot container IDs already emitted through `VfxState::spawn_loot_open_fx` so each
    /// container open triggers dust/shimmer exactly once (**UNVERIFIED**).
    pub(super) opened_container_vfx_ids: std::collections::BTreeSet<u32>,
    /// Shared real BL2 Mission Turn-In / Accept modal state (`UI_Mission.MissionInterface`, Wave 6 W6-11 / W6-9).
    pub(super) mission_turn_in: Option<super::MissionTurnInHandle>,
    /// Non-blocking background `UI_Mission.MissionInterface` SWF bundle receiver (loaded after Frame 1).
    pub(super) mission_turn_in_swf_rx:
        Option<std::sync::mpsc::Receiver<Result<crate::missions_movie::MissionTurnInSwfBundle, String>>>,
    /// Cached converted `UI_Mission.MissionInterface` SWF bundle ready to mount on first open.
    pub(super) mission_turn_in_bundle: Option<crate::missions_movie::MissionTurnInSwfBundle>,
    /// Live `Bl2MissionTurnInDriver` mounted on `WindowedUiLayer`'s wgpu `RuffleMoviePlayer`.
    pub(super) mission_turn_in_driver: Option<crate::missions_movie::Bl2MissionTurnInDriver>,
    /// Dedicated premultiplied-alpha compositor for `Bl2MissionTurnInDriver`.
    pub(super) mission_turn_in_compositor: Option<crate::ui::UiCompositor>,
    /// Optional process-start `Instant` for `OPENWILLOW_PROFILE_STARTUP=1` Frame 1 `TOTAL_WALL_MS` reporting.
    pub(super) startup_wall_t0: Option<Instant>,
    /// Ensures Frame 1 `TOTAL_WALL_MS` logs at most once per session.
    pub(super) startup_profile_logged_frame1: bool,
    /// Optional real-time `--live-tune` hot-reload watcher (Wave 7 W7-5 / W7-6; **UNVERIFIED**).
    pub(super) live_tune: Option<crate::live_tune::LiveTuneSession>,
    /// Live-tune override for first-person viewmodel FOV in degrees (`None` = engine stance default).
    pub(super) live_viewmodel_hfov_deg: Option<f32>,
    /// Live-tune override for first-person `PlayerViewOffset` `[forward, right, up]` uu (`None` = default).
    pub(super) live_viewmodel_offset_xyz: Option<[f32; 3]>,
    /// Live-tune override pinning `DayNightCycle` / sky strip time-of-day (`None` = normal progression).
    pub(super) live_time_of_day: Option<f32>,
    /// Configured `capture_path` from the most recent `LiveTuneParams` (used by `F9` hotkey).
    pub(super) live_tune_capture_path: Option<PathBuf>,
    /// One-shot `F9` / `capture_now` snapshot path drained after the next frame presents.
    pub(super) pending_live_tune_snapshot: Option<PathBuf>,
    /// Most recent live-tune overrides for [`crate::angel_vog::AngelVogPass`].
    pub(super) live_angel_overrides: crate::angel_vog::AngelVogLiveOverrides,
}

impl PlayDrawer {
    pub fn new(
        plan: DrawPlan,
        lighting: Lighting,
        textures: TextureSource,
        window: Option<(u32, u32)>,
        start_shot: Option<(u64, PathBuf)>,
        end_shot: Option<PathBuf>,
        report: Rc<RefCell<PlayDrawReport>>,
    ) -> PlayDrawer {
        let base_rim_color = lighting.rim_color();
        PlayDrawer {
            plan: Some(plan),
            lighting,
            base_rim_color,
            day_night: None,
            post_process: None,
            post_process_lut: None,
            bounded_pp_lights: None,
            last_camera_post_process: None,
            dynamic_lights: Vec::new(),
            transient_lights: TransientLightPool::new(),
            last_light_upload_eye: None,
            last_light_upload_had_transient: false,
            last_light_upload_count: 0,
            perf_log: PlayPerfLogState::default(),
            terrain_meshes: Vec::new(),
            terrain_layer_normal_overrides: DetMap::new(),
            uploaded_terrain_normal_maps: 0,
            bsp_batches: Vec::new(),
            bsp_materials: DetMap::new(),
            bsp_renderer: None,
            textures: Some(textures),
            gpu_textures: None,
            adapter_device_type: None,
            gpu_profile_logged: false,
            renderer: None,
            overlay: None,
            shot: None,
            hud: None,
            view: None,
            finished: false,
            size: None,
            window,
            start_shot,
            end_shot,
            presented: 0,
            last_present: None,
            report,
            arms: None,
            weapons: None,
            vfx_state: VfxState::new(),
            ambient_vfx: None,
            vfx_renderer: None,
            vfx_sim_time: Duration::ZERO,
            arms_time: Duration::ZERO,
            feel_offset: ([0.0; 3], [0.0; 3]),
            loadout_hud: None,
            pawns: None,
            pawn_spawner: None,
            ui: None,
            audio: None,
            audio_sim_time: None,
            pending_door_updates: Vec::new(),
            pending_loot_updates: Vec::new(),
            weapon_builder: None,
            thumb_weapon_builder: None,
            gear_builder: None,
            last_loadout_revision: 0,
            pending_loadout_sync: None,
            pending_active_slot: None,
            prewarmed_weapon_slots: Vec::new(),
            vendor_ui: None,
            inventory_ui: None,
            cooked: None,
            inventory_thumbs: None,
            inventory_maya: None,
            maya_stage_config: MayaStageConfig::default(),
            action_bridge: None,
            inventory_pointer: InventoryPointerState::default(),
            map_name: String::new(),
            active_status_tab: StatusMenuTab::Inventory,
            seeded_skill_level: None,
            last_published_skill_revision: 0,
            last_cursor_physical_pos: None,
            inv_presentation: InventoryPresentationController::default(),
            inventory_prewarm_enabled: false,
            inventory_prewarm_done: false,
            prewarm_maya_rx: None,
            prewarm_startup_rx: None,
            prewarm_loadout_slots: Vec::new(),
            prewarm_primed_weapons: 0,
            prewarm_inventory_view: None,
            prewarm_ui_synced: false,
            last_inventory_open: false,
            measuring_first_open: false,
            recorded_first_open: false,
            first_open_encode_start: None,
            interact_prompt: None,
            sanctuary_mission_log_view: None,
            mission_tracker: None,
            down_phase: DownPhase::Alive,
            ffyl_remaining_ratio: None,
            second_wind_active: false,
            status_toast: None,
            injured_tip: None,
            down_post_process: DownPostProcessParams::default(),
            down_camera: DownCameraOverlay {
                eye_height_uu: crate::down::STANDING_EYE_HEIGHT,
                roll_radians: 0.0,
                pull_back_uu: 0.0,
                pull_up_uu: 0.0,
                orbit_yaw_radians: 0.0,
            },
            pause_menu: None,
            pause_options_open: false,
            pause_options_menu: None,
            level_up_count: 0,
            world_skeletal_props: WorldSkeletalPropLayer::new(),
            world_map_extras_handle: None,
            pending_ambient_sounds: None,
            dynamic_3d_props: None,
            pending_thrown_rocks: Vec::new(),
            claptrap_eye_pickup_pose: None,
            applied_story_actor_override_ids: std::collections::BTreeSet::new(),
            applied_story_actor_look_at_ids: std::collections::BTreeSet::new(),
            dynamic_actors_scene: None,
            pending_visibility_overrides: Vec::new(),
            replay_visibility_overrides: DetMap::new(),
            pending_visibility_reset: false,
            pending_soundscape: None,
            soundscape_active: false,
            pending_weather_textures: None,
            last_ambient_cam_pos: None,
            pending_archetype_look_at_controls: Vec::new(),
            last_story_cast_archetype_count: 0,
            anim_notify_foley_dispatched: 0,
            anim_notify_vo_suppressed: 0,
            anim_notify_servo_last_sec: std::collections::BTreeMap::new(),
            has_cooked_eye_rip_audio_authority: false,
            eye_rip_color_scale: None,
            hide_rotating_fan: false,
            eye_sparks_active: false,
            eye_sparks_accum: 0.0,
            played_eye_rip_cinematic_events: std::collections::BTreeSet::new(),
            active_wake_elapsed: None,
            footstep_surface: crate::audio::FootstepSurface::Concrete,
            async_weapon_worker: None,
            pending_async_loadout_slots: None,
            render_interp: RenderFrameInterpolator::new(),
            interp_story_actors_scratch: Vec::new(),
            fast_travel_menu: None,
            vendor_details: None,
            vendor_thumb_payload: None,
            rerez_visual: None,
            rerez_maya: RerezMayaRenderer::new(),
            podium_maya: RerezMayaRenderer::new(),
            story_actors: crate::story_actors::StoryActorLayer::new(),
            story_cast_handle: None,
            pending_story_actors: Vec::new(),
            loot_container_meshes: crate::loot_meshes::LootContainerMeshLayer::new(),
            loot_container_meshes_handle: None,
            pending_loot_container_updates: Vec::new(),
            world_pickups: crate::loot_meshes::WorldPickupMeshLayer::new(),
            static_pickup_catalog_handle: None,
            pending_loot_pickups_3d: Vec::new(),
            opening_fade_from_white_alpha: 0.0,
            kismet_camera_fade: None,
            live_matinee_fade_alpha: None,
            last_kismet_bridge_key: None,
            last_bridged_matinee_ak_events: Vec::new(),
            boss_intro_card: None,
            world_discovery: None,
            world_discovery_timer: None,
            echo_caller: None,
            mission_fanfare: None,
            hud_bootup: None,
            hud_booted: true,
            world_waypoint: None,
            active_respawn_notice: None,
            extracted_badass_rank_view: None,
            floating_damage: Vec::new(),
            enemy_health_bars: Vec::new(),
            dialog_subtitle: None,
            front_end_menu: None,
            front_end_options_menu: None,
            menumap_orbit_dragging: false,
            menumap_drag_last_pos: None,
            wgpu_context: None,
            menumap_elapsed_sec: 0.0,
            minimap: None,
            hitmarker: None,
            directional_damage: Vec::new(),
            xp_popups: Vec::new(),
            level_up_banner: None,
            combat_viewmodel_pose: CombatViewmodelPose::default(),
            hud_skill_class: None,
            effective_fov_deg: None,
            title_card_fov_deg: None,
            matinee_director_camera: None,
            grenade_counts: None,
            scope_overlay: None,
            hide_viewmodel_for_scope: false,
            hide_hip_crosshair: false,
            menu_podium_avatar: None,
            active_podium_class: VaultHunterClass::Siren,
            biome_atmosphere: None,
            driving_vehicle_hud: None,
            last_music_map: None,
            pending_cannon_shells: Vec::new(),
            active_cannon_shells: BTreeMap::new(),
            seen_cannon_shell_ids: std::collections::BTreeSet::new(),
            hammerlock_eye_fix_dispatched: false,
            flynt_fire_wave_cooldown_sec: 0.0,
            last_dispatched_boss_sfx_events: Vec::new(),
            live_hud_warning_state: LiveHudWarningState::default(),
            pending_grenade_warnings: Vec::new(),
            bridged_vehicle_hud: None,
            last_action_skill_hud_cue: None,
            last_mission_turn_in_banner: None,
            last_vendor_ammo_refill_cue: None,
            last_unspent_points_badge: None,
            firing_glow_impulse: crate::viewmodel::FiringGlowImpulse::default(),
            last_glow_manufacturer: None,
            audio_saw_story_dialog: false,
            status_vfx_accum: 0.0,
            fov_deg: PLAY_DEFAULT_FOV_DEG,
            format: None,
            angel_vog_state: crate::angel_vog::AngelVogState::new(),
            angel_vog_assets: None,
            angel_vog_pass: None,
            user_options: crate::pause_movie::HostUserOptions::default(),
            last_applied_options_rev: 0,
            active_ads_blend: 0.0,
            player_sprinting: false,
            last_phaselock_orb_remaining: 0.0,
            opened_container_vfx_ids: std::collections::BTreeSet::new(),
            mission_turn_in: None,
            mission_turn_in_swf_rx: None,
            mission_turn_in_bundle: None,
            mission_turn_in_driver: None,
            mission_turn_in_compositor: None,
            startup_wall_t0: None,
            startup_profile_logged_frame1: false,
            live_tune: None,
            live_viewmodel_hfov_deg: None,
            live_viewmodel_offset_xyz: None,
            live_time_of_day: None,
            live_tune_capture_path: None,
            pending_live_tune_snapshot: None,
            live_angel_overrides: crate::angel_vog::AngelVogLiveOverrides::default(),
        }
    }

    /// Enables real-time `--live-tune` hot-reload watching `path` (default `local/live_tune.json`)
    /// and prints a startup banner showing the watched path and `F9` snapshot hotkey (Wave 7 W7-6;
    /// **UNVERIFIED** host dev tooling).
    pub fn with_live_tune(mut self, path: Option<PathBuf>) -> PlayDrawer {
        if let Some(p) = path {
            let session = crate::live_tune::LiveTuneSession::open(p);
            eprintln!(
                "[live-tune] watching {} (hot-reload active; press F9 or set capture_now=true for PNG + camera telemetry)",
                session.path().display()
            );
            if let Some(err) = session.last_error() {
                eprintln!("[live-tune] startup note: {err}");
            }
            self.live_tune = Some(session);
        }
        self
    }

    /// Queues a one-shot `F9` / `capture_now` PNG + camera telemetry snapshot to run right after
    /// the next presented frame (Wave 7 W7-6; **UNVERIFIED** host dev tooling).
    pub(super) fn request_live_tune_snapshot(&mut self, explicit_path: Option<PathBuf>) {
        let target = explicit_path
            .or_else(|| self.live_tune_capture_path.clone())
            .unwrap_or_else(|| PathBuf::from(crate::live_tune::DEFAULT_LIVE_TUNE_SNAPSHOT_PATH));
        self.pending_live_tune_snapshot = Some(target);
    }

    /// Polls the attached [`crate::live_tune::LiveTuneSession`] (internally `>= 100 ms` `stat()`
    /// throttled — zero overhead when idle) and applies any changed visual overrides, viewmodel
    /// tweaks, time-of-day pins, one-shot camera teleports, WGSL shader hot-reloads, or capture
    /// triggers live (Wave 7 W7-6; **UNVERIFIED** host dev tooling).
    pub(super) fn poll_live_tune(&mut self, device: &wgpu::Device) {
        let Some(update) = self
            .live_tune
            .as_mut()
            .and_then(crate::live_tune::LiveTuneSession::poll)
        else {
            return;
        };

        // 1. Lighting, Directional Shadows, Sky & Fog (W7-1)
        let render_overrides = live_render_overrides_from_params(&update.params);
        // 2. Ink & PostProcess (W7-2)
        let pp_overrides = post_process_live_overrides_from_params(&update.params);
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_live_render_overrides(render_overrides);
            renderer.post_process_mut().set_live_overrides(pp_overrides);
        }

        // 3. Angel VoG (W7-4)
        let angel_overrides = angel_vog_live_overrides_from_params(&update.params);
        self.live_angel_overrides = angel_overrides;
        if let Some(vog_pass) = self.angel_vog_pass.as_mut() {
            vog_pass.set_live_overrides(angel_overrides);
        }

        // 4. Viewmodel FOV & offset (W6-11; restores defaults cleanly when set back to null)
        self.live_viewmodel_hfov_deg = update
            .params
            .viewmodel_hfov_deg
            .map(|v| v.clamp(10.0, 120.0));
        self.live_viewmodel_offset_xyz = update.params.viewmodel_offset_xyz;
        if let Some(arms) = self.arms.as_mut() {
            arms.set_player_view_offset(self.live_viewmodel_offset_xyz);
            arms.set_viewmodel_fov_deg(self.live_viewmodel_hfov_deg);
        }
        if let Some(weapons) = self.weapons.as_mut() {
            weapons.set_viewmodel_fov_deg(self.live_viewmodel_hfov_deg);
        }

        // 5. Time of Day override / clear
        let prev_tod = self.live_time_of_day;
        self.live_time_of_day = update.params.time_of_day;
        if prev_tod.is_some()
            && self.live_time_of_day.is_none()
            && self.day_night.is_none()
            && let Some(renderer) = self.renderer.as_mut()
        {
            renderer.set_sky_time_of_day(None);
        }

        // 6. Edge-triggered one-shot camera teleport
        if let Some(pose_deg) = update.teleport_triggered {
            if let Some(bridge) = self.action_bridge.as_ref() {
                super::push_live_tune_camera_teleport(bridge, pose_deg);
            }
            eprintln!(
                "[live-tune] teleport camera -> xyz=({}, {}, {}) rot_deg=({}, {}, {})",
                fmt_f(f64::from(pose_deg[0]), 2),
                fmt_f(f64::from(pose_deg[1]), 2),
                fmt_f(f64::from(pose_deg[2]), 2),
                fmt_f(f64::from(pose_deg[3]), 2),
                fmt_f(f64::from(pose_deg[4]), 2),
                fmt_f(f64::from(pose_deg[5]), 2),
            );
        }

        // 7. Live WGSL shader hot-reload (validation-scoped; never panics or disrupts pipeline)
        if let Some(wgsl) = update.scene_wgsl_changed.as_deref()
            && let Some(renderer) = self.renderer.as_mut()
        {
            match renderer.reload_scene_shader_wgsl(device, wgsl) {
                Ok(()) => eprintln!("[live-tune] reloaded scene WGSL ({} bytes)", wgsl.len()),
                Err(err) => eprintln!(
                    "[live-tune] scene WGSL reload failed (kept previous pipeline): {err}"
                ),
            }
        }
        if let Some(wgsl) = update.postprocess_wgsl_changed.as_deref()
            && let Some(renderer) = self.renderer.as_mut()
        {
            match renderer
                .post_process_mut()
                .reload_composite_shader_wgsl(device, wgsl)
            {
                Ok(()) => eprintln!(
                    "[live-tune] reloaded postprocess composite WGSL ({} bytes)",
                    wgsl.len()
                ),
                Err(err) => eprintln!(
                    "[live-tune] postprocess WGSL reload failed (kept previous pipeline): {err}"
                ),
            }
        }

        // 8. Remember capture_path & queue one-shot snapshot if capture_now triggered
        self.live_tune_capture_path = update.params.capture_path.as_deref().map(PathBuf::from);
        if let Some(cap_path) = update.capture_triggered {
            self.request_live_tune_snapshot(Some(cap_path));
        }
    }

    /// Attaches the shared [`super::MissionTurnInHandle`] so [`PlayDrawer`] renders Borderlands 2's
    /// real `UI_Mission.MissionInterface` (or [`crate::missions_movie::MissionTurnInFallbackOverlay`])
    /// over the 3D scene whenever a mission turn-in is active (Wave 6 W6-11 / W6-9).
    pub fn with_mission_turn_in_handle(mut self, handle: super::MissionTurnInHandle) -> PlayDrawer {
        self.mission_turn_in = Some(handle);
        self
    }

    /// Attaches the process startup `Instant` so `OPENWILLOW_PROFILE_STARTUP=1` prints exact
    /// Frame-1 end-to-end `TOTAL_WALL_MS` on first present (Wave 6 W6-9).
    pub fn with_startup_wall_t0(mut self, t0: Instant) -> PlayDrawer {
        self.startup_wall_t0 = Some(t0);
        self
    }

    /// Returns `true` when the BL2 Mission Turn-In modal is currently open.
    fn mission_turn_in_is_open(&self) -> bool {
        self.mission_turn_in
            .as_ref()
            .is_some_and(|h| h.borrow().is_open())
    }

    /// Returns the currently open secondary menu slot (if any) for `W6-3` background menu warming
    /// and immediate on-demand preparation.
    fn active_background_menu_kind(&self, scope_active: bool) -> Option<super::ui_layer::BackgroundMenuKind> {
        use super::ui_layer::BackgroundMenuKind;
        if self.front_end_menu.is_some() || self.pause_menu.is_some() {
            return Some(BackgroundMenuKind::Pause);
        }
        if self.fast_travel_menu.is_some() {
            return Some(BackgroundMenuKind::FastTravel);
        }
        if self.vendor_ui.is_some() {
            return Some(BackgroundMenuKind::Vendor);
        }
        if self.inventory_ui.is_some() {
            return Some(match self.active_status_tab {
                StatusMenuTab::Skills => BackgroundMenuKind::Skills,
                StatusMenuTab::Map => BackgroundMenuKind::Map,
                StatusMenuTab::MissionLog => BackgroundMenuKind::Missions,
                StatusMenuTab::Inventory | StatusMenuTab::BadassRank => BackgroundMenuKind::StatusMenu,
            });
        }
        if scope_active {
            return Some(BackgroundMenuKind::Scope);
        }
        None
    }

    /// Polls any background `UI_Mission.MissionInterface` SWF bundle, lazily mounts
    /// [`crate::missions_movie::Bl2MissionTurnInDriver`] onto `WindowedUiLayer`'s wgpu
    /// `RuffleMoviePlayer`, ticks/syncs `state`, and composites onto `target`. Returns `Ok(true)`
    /// when native Scaleform rendered the modal, `Ok(false)` when callers should draw the fallback
    /// overlay (`MissionTurnInFallbackOverlay`).
    #[allow(clippy::too_many_arguments)]
    fn encode_mission_turn_in_modal(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt_sec: f32,
    ) -> Result<bool, String> {
        if let Some(rx) = self.mission_turn_in_swf_rx.as_ref() {
            match rx.try_recv() {
                Ok(Ok(bundle)) => {
                    self.mission_turn_in_bundle = Some(bundle);
                    self.mission_turn_in_swf_rx = None;
                }
                Ok(Err(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.mission_turn_in_swf_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let Some(handle) = self.mission_turn_in.as_ref() else {
            return Ok(false);
        };
        let state = handle.borrow().clone();
        if !state.is_open() {
            return Ok(false);
        }
        let Some(format) = self.format else {
            return Ok(false);
        };
        if self.mission_turn_in_driver.is_none()
            && let Some(bundle) = self.mission_turn_in_bundle.take()
            && let Some(ui) = self.ui.as_mut()
            && let Some(player) = ui.player_mut()
        {
            let desc = ow_ui::movie::MovieDescriptor::new(
                crate::missions_movie::MISSION_INTERFACE_VIRTUAL_PATH,
                bundle.mission_swf,
            );
            if let Ok(movie) = player.load_with_virtual_assets(&desc, bundle.virtual_assets) {
                let mut driver = crate::missions_movie::Bl2MissionTurnInDriver::new(movie);
                if driver.boot(player).is_ok() {
                    self.mission_turn_in_driver = Some(driver);
                }
            }
        }
        let (Some(driver), Some(ui)) = (self.mission_turn_in_driver.as_mut(), self.ui.as_mut()) else {
            return Ok(false);
        };
        let Some(player) = ui.player_mut() else {
            return Ok(false);
        };
        let _ = player.resize(driver.movie(), size.0.max(1), size.1.max(1));
        if driver.tick(player, &state, dt_sec).is_err() {
            return Ok(false);
        }
        let Ok(movie_view) = player.render_to_texture_view(driver.movie()) else {
            return Ok(false);
        };
        let compositor = self
            .mission_turn_in_compositor
            .get_or_insert_with(|| crate::ui::UiCompositor::new(device, format));
        compositor.encode(device, encoder, target, &movie_view);
        Ok(true)
    }

    /// Sets or clears an active live `World` Matinee director camera override (from
    /// [`crate::world::matinee::MatineeRuntime::active_director_camera_state`]; lane L8-2; **UNVERIFIED**).
    pub fn set_matinee_director_camera(
        &mut self,
        state: Option<crate::world::matinee::DirectorCameraState>,
    ) {
        self.matinee_director_camera = state;
    }

    /// Sets or clears an active live Kismet `SeqAct_CameraFade` fullscreen overlay state
    /// (clamping alpha & RGB to finite `[0.0, 1.0]`; `Phase 4A`, **UNVERIFIED**).
    pub fn set_kismet_camera_fade(
        &mut self,
        state: Option<ow_mission::kismet::KismetCameraFadeState>,
    ) {
        self.kismet_camera_fade = state.as_ref().map(sanitize_kismet_camera_fade);
    }

    /// Minimal empty-scene `PlayDrawer` constructor for headless simulation/drawer integration
    /// tests (no GPU surface required; `Phase 4A`).
    pub fn new_headless(report: Rc<RefCell<PlayDrawReport>>) -> PlayDrawer {
        let plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: crate::draw::PlanStats::default(),
        };
        let dummy_tex: TextureSource = Box::new(|_| Err("headless drawer has no texture source".to_string()));
        PlayDrawer::new(plan, Lighting::viewer(), dummy_tex, None, None, None, report)
    }

    /// Borrows the active live Kismet `SeqAct_CameraFade` overlay state, if any (`Phase 4A`).
    pub fn kismet_camera_fade(&self) -> Option<&ow_mission::kismet::KismetCameraFadeState> {
        self.kismet_camera_fade.as_ref()
    }

    /// Borrows the one-shot live Matinee `AkEvent` names drained during the latest `snapshot` call (`Phase 4A`).
    pub fn last_bridged_matinee_ak_events(&self) -> &[String] {
        &self.last_bridged_matinee_ak_events
    }

    /// Returns the active fullscreen camera fade overlay `[r, g, b, a]` prioritizing live Kismet
    /// `SeqAct_CameraFade` over legacy white fade fallback (`None` when inactive; `Phase 4A`, **UNVERIFIED**).
    pub fn effective_camera_fade_rgba(&self) -> Option<[u8; 4]> {
        if let Some(fade) = self.kismet_camera_fade.as_ref() {
            let alpha = sanitize_unit_f32(fade.alpha);
            if alpha <= 0.001 {
                return None;
            }
            let a = (alpha * 255.0).round() as u8;
            if a == 0 {
                return None;
            }
            let r = (sanitize_unit_f32(fade.color[0]) * 255.0).round() as u8;
            let g = (sanitize_unit_f32(fade.color[1]) * 255.0).round() as u8;
            let b = (sanitize_unit_f32(fade.color[2]) * 255.0).round() as u8;
            return Some([r, g, b, a]);
        }
        let alpha = self.opening_fade_from_white_alpha;
        if alpha.is_finite() && alpha > 0.001 {
            let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
            if a > 0 {
                return Some([255, 255, 255, a]);
            }
        }
        // Apply `Snapshot::eye_rip_color_scale` (e.g. `[3.0, 3.0, 3.0]` 3x white flash during
        // Eye-Rip impact, or dim scale `< 1.0`) cleanly onto the fullscreen overlay pass.
        if let Some(cs) = self.eye_rip_color_scale
            && cs.iter().all(|c| c.is_finite())
        {
            let max_c = cs[0].max(cs[1]).max(cs[2]);
            let min_c = cs[0].min(cs[1]).min(cs[2]);
            if max_c > 1.02 {
                let flash_alpha = ((max_c - 1.0) / 2.0).clamp(0.0, 0.92);
                let a = (flash_alpha * 255.0).round() as u8;
                if a > 0 {
                    let r = ((cs[0] / max_c).clamp(0.0, 1.0) * 255.0).round() as u8;
                    let g = ((cs[1] / max_c).clamp(0.0, 1.0) * 255.0).round() as u8;
                    let b = ((cs[2] / max_c).clamp(0.0, 1.0) * 255.0).round() as u8;
                    return Some([r, g, b, a]);
                }
            } else if min_c < 0.98 {
                let dark_alpha = (1.0 - min_c.clamp(0.0, 1.0)).clamp(0.0, 0.95);
                let a = (dark_alpha * 255.0).round() as u8;
                if a > 0 {
                    return Some([0, 0, 0, a]);
                }
            }
        }
        None
    }

    /// Returns the shared first-person reverse-Z depth texture view produced by Maya's most recent
    /// arms/weapon viewmodel pass (`None` when arms are absent or not yet encoded; lane L8-2 handoff).
    pub fn viewmodel_depth_texture_view(&self) -> Option<&wgpu::TextureView> {
        self.arms
            .as_ref()
            .and_then(crate::anim::arms::ArmsLayer::depth_texture_view)
    }

    /// Configures the horizontal world field of view in degrees at 16:9 (`MIN_FOV_DEG..=MAX_FOV_DEG`, default
    /// [`PLAY_DEFAULT_FOV_DEG`]; first-person arms and 3D held weapon keep [`DEFAULT_FOV_DEG`]; lane F2).
    pub fn with_fov_deg(mut self, fov_deg: f64) -> PlayDrawer {
        if fov_deg.is_finite() {
            self.fov_deg = fov_deg.clamp(MIN_FOV_DEG, MAX_FOV_DEG);
        }
        self
    }

    /// Attaches a native BL2 `UI_Scopes.Scopes` [`ow_assets::swf_movie::ScopeSwfBundle`] to `PlayDrawer`'s
    /// [`WindowedUiLayer`] for lazy Scaleform scope compositing during magnified ADS (lane WFG-INT / WF1;
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live).
    pub fn with_scope_swf_bundle(
        mut self,
        bundle: ow_assets::swf_movie::ScopeSwfBundle,
    ) -> PlayDrawer {
        let mut layer = self.ui.take().unwrap_or_else(WindowedUiLayer::new);
        if let Some(effective) = self.adapter_device_type {
            layer.set_integrated_gpu(is_integrated_or_cpu_device(effective));
        }
        layer.queue_bl2_scope_bundle(bundle);
        self.ui = Some(layer);
        self
    }

    /// Active horizontal world field of view in degrees at 16:9.
    pub fn fov_deg(&self) -> f64 {
        self.fov_deg
    }

    /// Returns `true` when the native BL2 `UI_HUD.HUD` Scaleform movie is attached and booted,
    /// in which case native `p1.ring` and `p1.bossModule` render enemy/boss health bars instead of
    /// custom fallback 5x7-bitmap rectangles (lane UI-PARITY-A, AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn has_native_hud_movie(&self) -> bool {
        self.ui
            .as_ref()
            .is_some_and(WindowedUiLayer::is_bl2_hud_ready)
    }

    /// Provides a GPU-native texture source (BC1/BC3 compressed blocks or RGBA8) for [`SceneRenderer`] upload.
    pub fn with_gpu_textures(mut self, gpu_textures: GpuTextureSource) -> PlayDrawer {
        self.gpu_textures = Some(gpu_textures);
        self
    }

    /// Configures [`SceneRenderer`] for the active wgpu adapter's [`wgpu::DeviceType`] (honoring optional
    /// `OW_GPU_PROFILE` override). Safe to call either before or after [`Drawer::attach`] (**UNVERIFIED** host profile).
    pub fn configure_adapter(&mut self, device_type: wgpu::DeviceType) {
        let effective = resolve_effective_device_type_from_env(device_type);
        self.adapter_device_type = Some(effective);
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.configure_for_device_type(effective);
        }
        if let Some(ui) = self.ui.as_mut() {
            ui.set_integrated_gpu(is_integrated_or_cpu_device(effective));
        }
        self.emit_gpu_profile_notice_once(effective);
    }

    /// Effective adapter [`wgpu::DeviceType`] configured on this drawer, if known.
    pub fn adapter_device_type(&self) -> Option<wgpu::DeviceType> {
        self.adapter_device_type
    }

    fn emit_gpu_profile_notice_once(&mut self, effective: wgpu::DeviceType) {
        if self.gpu_profile_logged {
            return;
        }
        self.gpu_profile_logged = true;
        println!("{}", gpu_profile_startup_notice(effective));
    }

    /// Configures decoded level post-process settings and optional 256x16 colour-grading LUT (lane VP1).
    pub fn with_post_process(
        mut self,
        settings: Option<PostProcessSettings>,
        lut: Option<ow_assets::texture::TextureAsset>,
    ) -> PlayDrawer {
        if self.lighting.rim_color().is_none()
            && let Some(rim) = settings.as_ref().and_then(|pp| pp.rim_shader_color)
        {
            self.lighting = self.lighting.with_rim_color(Some(rim));
            self.base_rim_color = self.lighting.rim_color();
        }
        self.post_process = settings;
        self.post_process_lut = lut;
        self
    }

    /// Attaches decoded [`crate::lighting::SceneLights`] when bounded `PostProcessVolume` actors exist
    /// so per-camera spatial stacking (`SceneLights::post_process_for_camera`) updates
    /// `renderer.post_process_mut()` smoothly without hijacking outdoor zones (lane W3-INTEGRATION-HOST,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn with_scene_lights_post_process(
        mut self,
        lights: crate::lighting::SceneLights,
    ) -> PlayDrawer {
        if !lights.bounded_post_process_volumes.is_empty() {
            self.bounded_pp_lights = Some(Box::new(lights));
            self.last_camera_post_process = None;
        }
        self
    }

    /// Evaluates bounded per-camera `PostProcessVolume` stacking for `eye` and applies it to
    /// `renderer.post_process_mut()` only when settings actually changed (dirty-checked;
    /// lane W3-INTEGRATION-HOST, **UNVERIFIED**). Returns `true` when post-process state updated.
    pub(super) fn sync_camera_post_process(&mut self, eye: [f32; 3]) -> bool {
        let next_pp = {
            let source_lights = self
                .bounded_pp_lights
                .as_deref()
                .or_else(|| self.day_night.as_ref().map(|dn| dn.base_lights.as_ref()));
            let Some(lights) = source_lights else {
                return false;
            };
            if lights.bounded_post_process_volumes.is_empty() {
                return false;
            }
            let mut pp = lights.post_process_for_camera(eye);
            if is_front_end_menu_map(&self.map_name) {
                pp.tonemapper_scale = pp.tonemapper_scale.max(1.55);
                pp.desaturation = pp.desaturation.min(0.06);
            }
            pp
        };
        if self.last_camera_post_process.as_ref() == Some(&next_pp) {
            return false;
        }
        let prev_rim = self.lighting.rim_color();
        let target_rim = next_pp.rim_shader_color.or(self.base_rim_color);
        let next_lighting = self.lighting.with_rim_color(target_rim);
        let rim_changed = next_lighting.rim_color() != prev_rim;
        if rim_changed {
            self.lighting = next_lighting;
        }
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.post_process_mut().config_mut().settings = next_pp.clone();
            if rim_changed {
                renderer.set_lighting(self.lighting);
            }
        }
        self.last_camera_post_process = Some(next_pp);
        true
    }

    /// Returns the currently displayable `WorldDiscoveryHudState` without advancing elapsed time,
    /// suppressing a banner whose `sequence_id` has already exceeded
    /// [`crate::hud_movie::HUD_WORLD_DISCOVERY_AUTO_EXPIRE_SEC`] (~3.5 s; **UNVERIFIED** live).
    pub(super) fn active_world_discovery(&self) -> Option<crate::hud_movie::WorldDiscoveryHudState> {
        let wd = self.world_discovery.as_ref()?;
        if wd.sequence_id == 0 || wd.area_name.trim().is_empty() {
            return None;
        }
        if let Some((seq, elapsed)) = self.world_discovery_timer
            && seq == wd.sequence_id
            && elapsed >= crate::hud_movie::HUD_WORLD_DISCOVERY_AUTO_EXPIRE_SEC
        {
            return None;
        }
        Some(wd.clone())
    }

    /// Advances the per-`sequence_id` display timer for `self.world_discovery` by `dt_sec`
    /// (clamped to `0.25 s` per frame to guard against initial compile hitches) and returns
    /// `None` once [`crate::hud_movie::HUD_WORLD_DISCOVERY_AUTO_EXPIRE_SEC`] (~3.5 s) has elapsed
    /// so discovery banners never stick indefinitely while walking around (**UNVERIFIED** live).
    pub(super) fn advance_world_discovery_timer(
        &mut self,
        dt_sec: f32,
    ) -> Option<crate::hud_movie::WorldDiscoveryHudState> {
        let Some(wd) = self.world_discovery.as_ref() else {
            self.world_discovery_timer = None;
            return None;
        };
        if wd.sequence_id == 0 || wd.area_name.trim().is_empty() {
            self.world_discovery_timer = None;
            return None;
        }
        let step = if dt_sec.is_finite() && dt_sec > 0.0 {
            dt_sec.min(0.25)
        } else {
            0.0
        };
        match self.world_discovery_timer.as_mut() {
            Some((seq, elapsed)) if *seq == wd.sequence_id => {
                *elapsed += step;
                if *elapsed >= crate::hud_movie::HUD_WORLD_DISCOVERY_AUTO_EXPIRE_SEC {
                    return None;
                }
            }
            _ => {
                self.world_discovery_timer = Some((wd.sequence_id, 0.0));
            }
        }
        Some(wd.clone())
    }

    /// Attaches a decoded cooked Pandora [`crate::daynight::DayNightCycle`] for smooth real-time
    /// presentation-only lighting and fog progression inside [`Drawer::encode`] (never mutates
    /// `PlayWorld` simulation; lane PERF-WIRE, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED** live pacing).
    pub fn with_day_night(
        mut self,
        mut base_lights: crate::lighting::SceneLights,
        cycle: crate::daynight::DayNightCycle,
        initial_time_sec: f32,
    ) -> PlayDrawer {
        let dur = cycle.sanitized_duration();
        if dur > 0.0 && cycle.track_count() > 0 {
            let start = if initial_time_sec.is_finite() {
                let pos = initial_time_sec.rem_euclid(dur);
                if pos == 0.0 { 0.0 } else { pos }
            } else {
                0.0
            };
            let time_scale = dur / crate::daynight::DEFAULT_PANDORA_DAY_REAL_SECONDS;
            if base_lights.day_night.is_none() {
                base_lights.day_night = Some(cycle.clone());
            }
            self.day_night = Some(DayNightRuntime {
                base_lights: Box::new(base_lights),
                cycle,
                elapsed_sec: start,
                time_scale,
            });
        }
        self
    }

    /// Advances the presentation-only Pandora Day/Night Matinee clock by `dt_sec` (clamped to
    /// `0.25 s` per frame to avoid tab-switch jumps) and updates `self.lighting` + `SceneRenderer`.
    /// When `Sanctuary_Light` extended curves are decoded on non-Glacial maps, evaluates
    /// `sample_day_night_extended` + `apply_daynight_extended_sample` while keeping `Glacial_P`'s
    /// `0.36` twilight anchor path 100% invariant (**UNVERIFIED** live pacing).
    pub(super) fn advance_day_night(&mut self, dt_sec: f32) -> bool {
        let live_tod = self.live_time_of_day.filter(|v| v.is_finite());
        let Some(dn) = self.day_night.as_mut() else {
            if let Some(tod) = live_tod {
                let sky_strip = if tod <= 1.0 {
                    tod.clamp(0.0, 1.0) * crate::daynight::SKY_STRIP_TIME_AXIS
                } else {
                    tod.rem_euclid(crate::daynight::SKY_STRIP_TIME_AXIS)
                };
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.set_sky_time_of_day(Some(sky_strip));
                }
                return true;
            }
            return false;
        };
        let dur = dn.cycle.sanitized_duration();
        if dur <= 0.0 {
            return false;
        }
        let forced_sky_strip = if let Some(tod) = live_tod {
            let (phase_01, sky_strip) = if tod <= 1.0 {
                let p = tod.clamp(0.0, 1.0);
                (p, p * crate::daynight::SKY_STRIP_TIME_AXIS)
            } else {
                let wrapped = tod.rem_euclid(crate::daynight::SKY_STRIP_TIME_AXIS);
                (wrapped / crate::daynight::SKY_STRIP_TIME_AXIS, wrapped)
            };
            dn.elapsed_sec = (phase_01 * dur).rem_euclid(dur);
            Some(sky_strip)
        } else {
            if !dt_sec.is_finite() || dt_sec <= 0.0 {
                return false;
            }
            let effective_scale = if is_front_end_menu_map(&self.map_name) {
                // Run `Menumap`'s cooked 200-second Day/Night Matinee live in real time so Helios,
                // Elpis, clouds, and sunlight drift smoothly across the canyon vista (`MENUMAP-EXACT-1`).
                1.0
            } else {
                dn.time_scale
            };
            let next_t = (dn.elapsed_sec + dt_sec.min(0.25) * effective_scale).rem_euclid(dur);
            dn.elapsed_sec = if next_t == 0.0 { 0.0 } else { next_t };
            None
        };
        let preset = crate::daynight::PandoraSkyPreset::for_map(&self.map_name);
        let sim_elapsed = self.vfx_sim_time.as_secs_f64();
        let has_extended = dn
            .base_lights
            .day_night_extended
            .as_ref()
            .is_some_and(|ext| ext.track_count() > 0);
        let use_extended =
            has_extended && !crate::daynight::should_apply_initial_on_load(&self.map_name);
        if use_extended
            && let Some(ext) = dn.base_lights.day_night_extended.as_ref()
        {
            let (ext_sample, _atmo, celestial) = dn.cycle.sample_celestial_extended_at(
                ext,
                preset,
                dn.elapsed_sec,
                sim_elapsed,
            );
            let mut sampled_lights = (*dn.base_lights).clone();
            crate::daynight::apply_daynight_extended_sample(&mut sampled_lights, &ext_sample);
            sampled_lights.celestial_sky = Some(celestial);
            let rim = self.lighting.rim_color();
            let next_lighting = Lighting::from_scene(&sampled_lights).with_rim_color(rim);
            self.lighting = next_lighting;
            if let Some(renderer) = self.renderer.as_mut() {
                renderer.set_lighting(next_lighting);
                renderer.set_sky_time_of_day(forced_sky_strip.or(ext_sample.base.sky_time_of_day));
            }
            return true;
        }
        let sample = dn.cycle.sample_at(dn.elapsed_sec);
        let mut next_lighting = self.lighting.with_daynight_sample(&dn.base_lights, &sample);
        if is_front_end_menu_map(&self.map_name) {
            // Preserve daytime ground bounce lift scaled by current sun intensity so Menumap's
            // live 200 s Day/Night cycle stays crisp in daylight and deepens cleanly at dusk/night
            // (**UNVERIFIED** host calibration).
            let day_scale = (next_lighting.sun[0]
                .max(next_lighting.sun[1])
                .max(next_lighting.sun[2])
                / 2.0)
                .clamp(0.15, 1.0);
            if let Some((raw_u, raw_l)) = next_lighting.fog.raw_sky {
                next_lighting.fog.raw_sky = Some((
                    [
                        raw_u[0].max(0.55 * day_scale),
                        raw_u[1].max(0.62 * day_scale),
                        raw_u[2].max(0.76 * day_scale),
                    ],
                    [
                        raw_l[0].max(0.62 * day_scale),
                        raw_l[1].max(0.54 * day_scale),
                        raw_l[2].max(0.46 * day_scale),
                    ],
                ));
            }
            if next_lighting.rim_color().is_none() {
                next_lighting = next_lighting.with_rim_color(Some([0.47, 0.59, 0.83]));
            }
        }
        if has_extended
            && let Some(ext) = dn.base_lights.day_night_extended.as_ref()
        {
            let (ext_sample, _atmo, celestial) = dn.cycle.sample_celestial_extended_at(
                ext,
                preset,
                dn.elapsed_sec,
                sim_elapsed,
            );
            next_lighting = next_lighting.with_celestial_sky(&celestial);
            if let Some(sky_tod) = forced_sky_strip.or(ext_sample.base.sky_time_of_day) {
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.set_sky_time_of_day(Some(sky_tod));
                }
            }
        }
        self.lighting = next_lighting;
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_lighting(next_lighting);
            renderer.set_sky_time_of_day(forced_sky_strip.or(sample.sky_time_of_day));
        }
        true
    }

    /// Sets or clears the Front-End Options menu state directly (also used by headless GPU proof
    /// tests rendering `UI_Options.Options`; `MENUMAP-EXACT-1`).
    pub fn set_front_end_options_menu(
        &mut self,
        options: Option<crate::pause_movie::OptionsMenuState>,
    ) {
        self.front_end_options_menu = options.clone();
        if let Some(ui) = self.ui.as_mut() {
            ui.set_front_end_options_menu(options);
        }
    }

    /// Synchronously loads `Char_ClapTrap` into `self.story_actors` for deterministic headless
    /// `Menumap` captures (`MENUMAP-EXACT-1`).
    pub fn preload_menumap_claptrap_sync(&mut self) -> bool {
        if self
            .story_actors
            .has_archetype(ow_assets::story_cast::StoryActorArchetype::Claptrap)
        {
            return true;
        }
        let Some(cooked_dir) = self.cooked.as_deref() else {
            return false;
        };
        let cast = ow_assets::story_cast::load_story_cast_for_map(
            cooked_dir,
            &self.map_name,
            &[ow_assets::story_cast::StoryActorArchetype::Claptrap],
        );
        self.story_actors.ingest_loaded_cast(cast);
        self.story_actors
            .has_archetype(ow_assets::story_cast::StoryActorArchetype::Claptrap)
    }

    /// Builds the animated background Claptrap draw instance placed on `Menumap`'s ridge/shack
    /// area behind `PlayerStandIn_2` (cooked `Menumap.upk` `SkeletalMeshActor_0` `Char_ClapTrap`
    /// plus periodic waving/patrol skits; **UNVERIFIED** host patrol motion).
    pub fn menumap_background_claptrap_instance(
        elapsed_sec: f32,
    ) -> crate::story_actors::StoryActorDrawInstance {
        let t = if elapsed_sec.is_finite() && elapsed_sec >= 0.0 {
            elapsed_sec
        } else {
            0.0
        };
        // Smooth 24-second skit loop around the ridge/shack overlook behind Maya:
        // Claptrap rolls smoothly between the cooked `SkeletalMeshActor_0` shack anchor and the
        // canyon vista ridge, pausing to wave/talk in view during orbit and main-menu vistas.
        let phase = (t % 24.0) / 24.0;
        let walk_t = if phase < 0.35 {
            phase / 0.35
        } else if phase < 0.55 {
            1.0
        } else if phase < 0.90 {
            1.0 - (phase - 0.55) / 0.35
        } else {
            0.0
        };
        // Cooked `Menumap.upk` `SkeletalMeshActor_0` anchor `(25596.96, 5815.96, 24198.17)` on
        // the background shack/ridge overlook, patrolling across the ridge toward the sunlit bluff.
        let start = [26_680.0_f32, 4_120.0_f32, 24_245.0_f32];
        let end = [26_840.0_f32, 4_290.0_f32, 24_252.0_f32];
        let pos = [
            start[0] + (end[0] - start[0]) * walk_t,
            start[1] + (end[1] - start[1]) * walk_t,
            start[2] + (end[2] - start[2]) * walk_t,
        ];
        let moving = phase < 0.35 || (0.55..0.90).contains(&phase);
        let yaw_rad = if phase < 0.35 {
            0.82_f32
        } else if phase < 0.55 {
            -1.15_f32 + (ow_core::num::sin_f64(f64::from(t) * 2.0) as f32) * 0.18
        } else if phase < 0.90 {
            -2.32_f32
        } else {
            -1.05_f32 + (ow_core::num::sin_f64(f64::from(t) * 1.8) as f32) * 0.15
        };
        crate::story_actors::StoryActorDrawInstance {
            id: "menumap_claptrap".to_string(),
            archetype: ow_assets::story_cast::StoryActorArchetype::Claptrap,
            feet_pos_uu: pos,
            yaw_rad,
            scale_mul: 1.0,
            anim_role: if moving {
                ow_assets::story_cast::StoryAnimRole::Move
            } else {
                ow_assets::story_cast::StoryAnimRole::Talk
            },
            anim_time_sec: t,
            visible: true,
            emissive_tint: [0.0, 0.0, 0.0],
            matinee_driven: false,
        }
    }

    /// Builds `Menumap`'s waterfall mist & spray [`AmbientVfxState`] placed at the cooked
    /// `Prop_Water.Meshes.FallsTall` waterfall coordinates (`[27865.95, 3742.25, 23909.64]`,
    /// `[28150.05, 3757.24, 23953.78]`, `[23767.11, 6186.49, 24220.91]`; **UNVERIFIED** particle
    /// tuning).
    pub fn menumap_waterfall_ambient_vfx() -> AmbientVfxState {
        use crate::ambient_vfx::{AmbientEmitter, AmbientEmitterKind, CookedCascadeProfile};
        let template = "Menumap.FX_Water.Part_WaterfallMist";
            let placements: [([f32; 3], f32, u32); 6] = [
                // Right-foreground cliff waterfall base + rising spray crest (bottom-right of Main Menu)
                ([27_865.95, 3_742.25, 24_020.0], 2.2, 0x57A7_0001),
                ([27_895.0, 3_752.0, 24_145.0], 1.8, 0x57A7_0002),
                ([28_040.0, 3_755.0, 24_080.0], 2.1, 0x57A7_0003),
                ([28_150.05, 3_757.24, 24_040.0], 2.0, 0x57A7_0004),
                ([27_940.0, 3_760.0, 24_200.0], 1.6, 0x57A7_0006),
                // Distant canyon waterfall mist (visible during 360° orbit vista)
                ([23_767.11, 6_186.49, 24_245.0], 2.4, 0x57A7_0005),
            ];
        let emitters: Vec<AmbientEmitter> = placements
            .iter()
            .enumerate()
            .map(|(idx, &(loc, scale, seed))| AmbientEmitter {
                level: "Menumap".to_string(),
                path: format!("Menumap.PersistentLevel.WaterfallSpray_{idx}"),
                template: template.to_string(),
                kind: AmbientEmitterKind::SteamVent,
                location: loc,
                rotation: Rotator::default(),
                scale,
                seed,
            })
            .collect();
        AmbientVfxState::from_emitters(emitters, true).with_cascade_profile(
            template,
            CookedCascadeProfile {
                color_rgb: Some([0.92, 0.96, 1.0]),
                alpha: Some(0.42),
                size_uu: Some(82.0),
                lifetime_sec: Some(3.0),
                spawn_rate: Some(4.0),
            },
        )
    }

    /// Uploads dynamic point and spot lights into the scene renderer (lane V4).
    pub fn with_dynamic_lights(mut self, lights: Vec<DynamicLight>) -> PlayDrawer {
        self.dynamic_lights = lights;
        self.last_light_upload_eye = None;
        self
    }

    /// Conditionally re-sorts and uploads frame dynamic lights to the scene, terrain, and BSP GPU
    /// uniform buffers only when required by [`should_reupload_dynamic_lights`]; returns `true` when
    /// an upload ran.
    pub(super) fn sync_frame_dynamic_lights(&mut self, queue: &wgpu::Queue, eye: [f32; 3]) -> bool {
        let has_static = !self.dynamic_lights.is_empty();
        let has_transient = !self.transient_lights.is_empty();
        let skinned_needs_seed = self.last_light_upload_count > 0
            && (has_static || has_transient)
            && self
                .story_actors
                .shared_pipelines()
                .is_some_and(|shared| shared.dynamic_light_count() == 0);
        if !skinned_needs_seed
            && !should_reupload_dynamic_lights(
                has_static,
                has_transient,
                self.last_light_upload_eye,
                self.last_light_upload_had_transient,
                eye,
            )
        {
            return false;
        }
        let Some(renderer) = self.renderer.as_ref() else {
            return false;
        };
        let cap = renderer.max_dynamic_lights();
        let merged = if has_transient {
            let transient = self.transient_lights.active_lights();
            merge_frame_dynamic_lights(
                &self.dynamic_lights,
                &transient,
                eye,
                crate::lighting::MAX_DYNAMIC_LIGHTS,
            )
        } else if has_static {
            merge_frame_dynamic_lights(
                &self.dynamic_lights,
                &[],
                eye,
                crate::lighting::MAX_DYNAMIC_LIGHTS,
            )
        } else {
            Vec::new()
        };
        let uploaded = renderer.update_dynamic_lights(queue, &merged);
        if let Some(bsp) = self.bsp_renderer.as_mut() {
            let _ = bsp.set_dynamic_lights_capped(queue, &merged, cap);
        }
        if let Some(shared_skinned) = self.story_actors.shared_pipelines() {
            let _ = shared_skinned.set_dynamic_lights(queue, &merged, cap);
        }
        self.last_light_upload_eye = Some(eye);
        self.last_light_upload_had_transient = has_transient;
        self.last_light_upload_count = uploaded;
        true
    }

    /// Uploads decoded terrain meshes into a [`TerrainRenderer`] drawn in the main scene pass (lane V4).
    pub fn with_terrain(mut self, meshes: Vec<TerrainMesh>) -> PlayDrawer {
        self.terrain_meshes = meshes;
        self
    }

    /// Supplies optional explicit per-`(mesh_index, layer_slot)` cooked terrain normal-map path
    /// overrides resolved ahead of [`crate::terrain_draw::lookup_terrain_layer_normal`] during
    /// [`PlayDrawer::attach`] (`w5-visual-ink`, Wave 6 live wire-up; **UNVERIFIED**).
    pub fn with_terrain_normal_overrides(
        mut self,
        overrides: DetMap<(usize, usize), String>,
    ) -> PlayDrawer {
        self.terrain_layer_normal_overrides = overrides;
        self
    }

    /// Resolves the cooked companion normal-map path for terrain `(mesh_index, slot)`: checks
    /// explicit `overrides` first, then [`crate::terrain_draw::lookup_terrain_layer_normal`]
    /// populated by [`crate::material::MaterialLibrary::prepare_terrain_textures`] (**UNVERIFIED**).
    pub fn resolve_terrain_layer_normal_path(
        meshes: &[TerrainMesh],
        overrides: &DetMap<(usize, usize), String>,
        mesh_index: usize,
        slot: usize,
    ) -> Option<String> {
        if let Some(explicit) = overrides.get(&(mesh_index, slot)) {
            let trimmed = explicit.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        let mesh = meshes.get(mesh_index)?;
        crate::terrain_draw::lookup_terrain_layer_normal(&mesh.name, mesh.vertices.len(), slot)
    }

    /// Uploads `meshes` via [`TerrainRenderer::from_meshes_with_gpu_textures_and_normals`] using
    /// GPU-native BC1/BC3 textures (falling back to RGBA8 `rgba_textures`) and cooked companion
    /// normal maps from `overrides` + `lookup_terrain_layer_normal` (**UNVERIFIED**).
    pub fn upload_terrain_with_gpu_textures_and_normals(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene_fmt: wgpu::TextureFormat,
        meshes: &[TerrainMesh],
        mut gpu_textures: Option<&mut GpuTextureSource>,
        rgba_textures: &mut TextureSource,
        overrides: &DetMap<(usize, usize), String>,
    ) -> Result<TerrainRenderer, crate::terrain_draw::TerrainDrawError> {
        let mut tex_lookup = |path: &str| -> Result<ow_assets::texture::GpuTexture, String> {
            if let Some(gpu_src) = gpu_textures.as_deref_mut()
                && let Ok(tex) = gpu_src(path)
            {
                return Ok(tex);
            }
            rgba_textures(path).map(ow_assets::texture::GpuTexture::Rgba)
        };
        let mut normal_lookup = |mesh_index: usize, slot: usize| -> Option<String> {
            Self::resolve_terrain_layer_normal_path(meshes, overrides, mesh_index, slot)
        };
        TerrainRenderer::from_meshes_with_gpu_textures_and_normals(
            device,
            queue,
            scene_fmt,
            meshes,
            &mut tex_lookup,
            &mut normal_lookup,
        )
    }

    /// Number of cooked companion terrain normal maps uploaded during [`PlayDrawer::attach`] (**UNVERIFIED**).
    pub fn uploaded_terrain_normal_maps(&self) -> usize {
        self.uploaded_terrain_normal_maps
    }

    /// Computes live HUD warning pulses (`low_health_warning_pulse`, `shield_depleted_warning_pulse`)
    /// and uniform `1280x720` -> viewport [`crate::hud_movie::HudViewportLayout`] (**UNVERIFIED**).
    pub fn compute_hud_warning_pulses_and_layout(
        hud: Option<&HudSnapshot>,
        down_phase: DownPhase,
        time_sec: f32,
        viewport_size: (u32, u32),
    ) -> (f32, f32, crate::hud_movie::HudViewportLayout) {
        let layout = crate::hud_movie::compute_hud_viewport_layout(
            f64::from(viewport_size.0),
            f64::from(viewport_size.1),
        );
        if down_phase != DownPhase::Alive {
            return (0.0, 0.0, layout);
        }
        let Some(h) = hud else {
            return (0.0, 0.0, layout);
        };
        let hp_pulse = match (h.health, h.max_health) {
            (Some(hp), Some(max_hp)) => {
                crate::hud_movie::low_health_warning_pulse(hp, max_hp, time_sec)
            }
            _ => 0.0,
        };
        let sh_pulse = match (h.shield, h.max_shield) {
            (Some(sh), Some(max_sh)) => {
                crate::hud_movie::shield_depleted_warning_pulse(sh, max_sh, time_sec)
            }
            _ => 0.0,
        };
        (hp_pulse, sh_pulse, layout)
    }

    /// Appends viewport-safe peripheral warning overlays projected through
    /// [`crate::hud_movie::HudViewportLayout`] (**UNVERIFIED**). Emits zero rects when both pulses are `0.0`.
    pub fn append_hud_warning_pulse_overlay_rects(
        rects: &mut Vec<crate::overlay::Rect>,
        low_health_pulse: f32,
        shield_depleted_pulse: f32,
        layout: crate::hud_movie::HudViewportLayout,
        bl2_hud_ready: bool,
    ) {
        let vw = layout.viewport_width as f32;
        let vh = layout.viewport_height as f32;
        if !vw.is_finite() || !vh.is_finite() || vw <= 0.0 || vh <= 0.0 {
            return;
        }
        if low_health_pulse.is_finite() && low_health_pulse > 0.0 {
            let p = low_health_pulse.clamp(0.0, 1.0);
            let alpha = (p * 56.0).round().clamp(1.0, 64.0) as u8;
            let strip_px = (6.0 * layout.scale).clamp(2.0, 18.0) as f32;
            let edge_color = [212, 26, 30, alpha];
            let [sx0, sy0] = layout.project_stage_to_viewport(0.0, 0.0);
            let [sx1, sy1] = layout.project_stage_to_viewport(
                crate::hud_movie::HUD_STAGE_WIDTH,
                crate::hud_movie::HUD_STAGE_HEIGHT,
            );
            let x0 = (sx0 as f32).clamp(0.0, vw);
            let y0 = (sy0 as f32).clamp(0.0, vh);
            let x1 = (sx1 as f32).clamp(x0, vw);
            let y1 = (sy1 as f32).clamp(y0, vh);
            if x1 > x0 + 2.0 && y1 > y0 + 2.0 {
                rects.push(crate::overlay::Rect::new(x0, y0, x1, (y0 + strip_px).min(y1), edge_color));
                rects.push(crate::overlay::Rect::new(x0, (y1 - strip_px).max(y0), x1, y1, edge_color));
                rects.push(crate::overlay::Rect::new(x0, y0, (x0 + strip_px).min(x1), y1, edge_color));
                rects.push(crate::overlay::Rect::new((x1 - strip_px).max(x0), y0, x1, y1, edge_color));
            }
        }
        if !bl2_hud_ready && shield_depleted_pulse.is_finite() && shield_depleted_pulse > 0.0 {
            let p = shield_depleted_pulse.clamp(0.0, 1.0);
            let alpha = (p * 96.0).round().clamp(1.0, 110.0) as u8;
            let [bx0, by0] = layout.project_stage_to_viewport(36.0, 632.0);
            let [bx1, by1] = layout.project_stage_to_viewport(244.0, 638.0);
            let x0 = (bx0 as f32).clamp(0.0, vw);
            let y0 = (by0 as f32).clamp(0.0, vh);
            let x1 = (bx1 as f32).clamp(x0, vw);
            let y1 = (by1 as f32).clamp(y0, vh);
            if x1 > x0 && y1 > y0 {
                rects.push(crate::overlay::Rect::new(x0, y0, x1, y1, [68, 196, 248, alpha]));
            }
        }
    }

    /// Latest live `(low_health_pulse, shield_depleted_pulse)` evaluated by `PlayDrawer` (**UNVERIFIED**).
    pub fn live_hud_warning_pulses(&self) -> (f32, f32) {
        (
            self.live_hud_warning_state.low_health_pulse,
            self.live_hud_warning_state.shield_depleted_pulse,
        )
    }

    /// Latest live [`crate::hud_movie::HudViewportLayout`] evaluated by `PlayDrawer` (**UNVERIFIED**).
    pub fn live_hud_viewport_layout(&self) -> crate::hud_movie::HudViewportLayout {
        self.live_hud_warning_state.viewport_layout
    }

    /// Boss Wwise SFX event names dispatched during the most recent snapshot or direct boss event call (**UNVERIFIED**).
    pub fn last_dispatched_boss_sfx_events(&self) -> &[&'static str] {
        &self.last_dispatched_boss_sfx_events
    }

    fn play_boss_sfx_event(
        &mut self,
        event_name: &'static str,
        position_uu: [f32; 3],
        gain: f32,
        max_distance_uu: f32,
    ) -> bool {
        if !self.last_dispatched_boss_sfx_events.contains(&event_name) {
            self.last_dispatched_boss_sfx_events.push(event_name);
        }
        let Some(audio) = self.audio.as_mut() else {
            return false;
        };
        let played = if let Some(view) = self.view
            && position_uu.iter().all(|c| c.is_finite())
        {
            let [fwd, right, _] = rotator_axes(view.rotation);
            let listener = crate::audio::SpatialAudioListener {
                eye: [f64::from(view.eye[0]), f64::from(view.eye[1]), f64::from(view.eye[2])],
                forward: fwd,
                right,
            };
            audio.engine_mut().play_event_spatial(
                event_name,
                &[ow_assets::wwise::SWITCH_FIRST_PERSON],
                &listener,
                [f64::from(position_uu[0]), f64::from(position_uu[1]), f64::from(position_uu[2])],
                gain,
                max_distance_uu,
            ) || audio.engine_mut().play_event(event_name, gain)
        } else {
            audio.engine_mut().play_event(event_name, gain)
        };
        if played {
            self.report.borrow_mut().audio = Some(audio.stats());
        }
        played
    }

    /// Dispatches Sir Hammerlock's eye-repair cue (`HAMMERLOCK_EYE_FIX_SFX` + shock repair spark; **UNVERIFIED**).
    pub fn dispatch_hammerlock_eye_fix(&mut self, position_uu: [f32; 3]) -> bool {
        if !position_uu.iter().all(|c| c.is_finite()) {
            return false;
        }
        let _ = self.play_boss_sfx_event(
            crate::audio::cues::HAMMERLOCK_EYE_FIX_SFX,
            position_uu,
            0.95,
            2_400.0,
        );
        let _ = self
            .vfx_state
            .spawn_crit_spark(position_uu, [0.0, 0.0, 1.0], VfxElement::Shock);
        let _ = self
            .transient_lights
            .spawn_muzzle_flash(position_uu, [0.35, 0.85, 1.0], 260.0, 0.18);
        self.hammerlock_eye_fix_dispatched = true;
        true
    }

    /// Dispatches Boom & Bewm's Big Bertha cannon fire cue (`BOOM_BEWM_CANNON_FIRE_SFX` + muzzle FX; **UNVERIFIED**).
    pub fn dispatch_boom_bewm_cannon_fire(&mut self, origin_uu: [f32; 3]) -> bool {
        if !origin_uu.iter().all(|c| c.is_finite()) {
            return false;
        }
        let _ = self.play_boss_sfx_event(
            crate::audio::cues::BOOM_BEWM_CANNON_FIRE_SFX,
            origin_uu,
            1.0,
            5_500.0,
        );
        let _ = self.vfx_state.spawn_muzzle_flash(origin_uu, 28.0);
        let _ = self.vfx_state.spawn_rocket_smoke_puff(
            origin_uu,
            [0.0, 0.0, 1.0],
            [0.24, 0.20, 0.16],
        );
        let _ = self
            .transient_lights
            .spawn_muzzle_flash(origin_uu, [1.0, 0.62, 0.18], 420.0, 0.16);
        true
    }

    /// Dispatches Boom & Bewm's Big Bertha cannonball detonation burst (`spawn_boom_bewm_cannonball_burst`; **UNVERIFIED**).
    pub fn dispatch_boom_bewm_cannonball_burst(
        &mut self,
        origin_uu: [f32; 3],
        normal: [f32; 3],
        radius_uu: f32,
    ) -> bool {
        let spawned = self
            .vfx_state
            .spawn_boom_bewm_cannonball_burst(origin_uu, normal, radius_uu);
        if spawned {
            let _ = self.transient_lights.spawn_elemental_burst(
                origin_uu,
                [1.0, 0.56, 0.16],
                radius_uu.clamp(240.0, 900.0),
                6.0,
                0.42,
            );
        }
        spawned
    }

    /// Dispatches Captain Flynt's sweeping incendiary fire-wave burst (`spawn_flynt_fire_wave_burst`; **UNVERIFIED**).
    pub fn dispatch_flynt_fire_wave_burst(
        &mut self,
        origin_uu: [f32; 3],
        forward: [f32; 3],
        radius_uu: f32,
    ) -> bool {
        let spawned = self
            .vfx_state
            .spawn_flynt_fire_wave_burst(origin_uu, forward, radius_uu);
        if spawned {
            let _ = self.transient_lights.spawn_elemental_burst(
                origin_uu,
                [1.0, 0.38, 0.08],
                radius_uu.clamp(220.0, 900.0),
                5.5,
                0.38,
            );
        }
        spawned
    }

    /// Uploads decoded BSP surface batches and their pre-resolved material paths into a [`BspRenderer`] drawn in
    /// the main scene pass (lane V4).
    pub fn with_bsp(
        mut self,
        batches: Vec<BspSurfaceBatch>,
        materials: DetMap<String, BspMaterialPaths>,
    ) -> PlayDrawer {
        self.bsp_batches = batches;
        self.bsp_materials = materials;
        self
    }

    /// Draws third-person pawns too (lane H-PAWNS).
    pub fn with_pawns(mut self, pawns: Option<PawnLayer>) -> PlayDrawer {
        self.pawns = pawns;
        self
    }

    /// Draws the first-person arms too (lane H6-SKIN).
    pub fn with_arms(mut self, arms: Option<crate::anim::arms::ArmsLayer>) -> PlayDrawer {
        self.arms = arms;
        self
    }

    /// Draws the active 3D Gestalt weapon slot attached to Maya's hands in the shared first-person depth layer
    /// (lane G4).
    pub fn with_weapons(mut self, weapons: Option<LoadoutVisuals>) -> PlayDrawer {
        self.weapons = weapons;
        self
    }

    /// Installs a dynamic 3D Gestalt weapon slot builder so looted or purchased weapons rebuild live in Maya's hands
    /// without restarting the host (lane I2).
    pub fn with_weapon_builder(mut self, builder: WeaponSlotBuilder) -> PlayDrawer {
        self.weapon_builder = Some(builder);
        self
    }

    /// Installs a 256px mip-capped weapon builder used specifically for `256x112` backpack 3D thumbnails so
    /// inventory streaming skips 2048² CPU BCn texture decompression (lane T1-WIRE).
    pub fn with_thumb_weapon_builder(mut self, builder: WeaponSlotBuilder) -> PlayDrawer {
        self.thumb_weapon_builder = Some(builder);
        self
    }

    /// Installs a dynamic 3D non-weapon gear builder reusing Sanctuary's loaded packages/materials so 3D
    /// Shield/Grenade/ClassMod/Relic thumbnails and `[F]` Inspect avoid opening a second `DefStore` (lane T1-WIRE).
    pub fn with_gear_builder(mut self, builder: GearSlotBuilder) -> PlayDrawer {
        self.gear_builder = Some(builder);
        self
    }

    /// Registers a pre-assembled 3D [`crate::viewmodel::WeaponVisualSlot`] (e.g. Chapter 1 starter
    /// pistol pre-built during unarmed `Glacial_P` startup) so `loadout_slots_sync` swaps it in
    /// without synchronous UPK/texture decode (lane W5-INT; **UNVERIFIED**).
    pub fn with_prewarmed_weapon_slot(
        mut self,
        slot: crate::viewmodel::WeaponVisualSlot,
    ) -> PlayDrawer {
        self.prewarmed_weapon_slots.push(slot);
        self
    }

    /// Enables or disables opt-in zero-stall background Inventory pre-warming (Maya CPU decode + `Startup.upk`
    /// base gear decode on a background thread, followed by 1 lightweight GPU/Ruffle slice per closed idle frame;
    /// enabled for windowed `--play` in `main.rs`, disabled by default so unit tests remain strictly lazy).
    pub fn enable_inventory_prewarm(&mut self, enabled: bool) {
        self.inventory_prewarm_enabled = enabled;
        if !enabled {
            self.inventory_prewarm_done = false;
            self.prewarm_maya_rx = None;
            self.prewarm_startup_rx = None;
        }
    }

    /// Builder variant of [`Self::enable_inventory_prewarm`].
    pub fn with_inventory_prewarm(mut self, enabled: bool) -> PlayDrawer {
        self.enable_inventory_prewarm(enabled);
        self
    }

    /// Seeds initial equipped weapon [`LoadoutSlot`]s so idle pre-warm can prime all 4 equipped weapon thumbnails
    /// (`1` per closed idle frame) directly from `self.weapons` before the first Inventory open.
    pub fn with_prewarm_loadout_slots(mut self, slots: Vec<LoadoutSlot>) -> PlayDrawer {
        self.prewarm_loadout_slots = slots;
        self.prewarm_primed_weapons = 0;
        self
    }

    /// Seeds an initial [`InventoryOverlayView`] so idle pre-warm can warm `StatusMenu.swf`'s `owRows`,
    /// `ItemCard`, and `$WillowBody` GPU glyph caches before the player first opens Inventory (lane T1-WIRE).
    pub fn with_prewarm_inventory_view(mut self, view: InventoryOverlayView) -> PlayDrawer {
        self.prewarm_inventory_view = Some(view);
        self.prewarm_ui_synced = false;
        self
    }

    /// True once opt-in background Inventory pre-warm has completed every slice (0 ns closed-frame cost afterwards).
    pub fn is_inventory_prewarm_done(&self) -> bool {
        self.inventory_prewarm_done
    }

    /// Read-only access to the active smooth Inventory presentation controller (open/close tween & mouse sway).
    pub fn inventory_presentation(&self) -> &InventoryPresentationController {
        &self.inv_presentation
    }

    /// Installs a dynamic pawn spawner for `PawnLayer::sync_snapshots` (lane H-PLAY-SYNC).
    pub fn with_pawn_spawner(mut self, spawner: PawnSpawner) -> PlayDrawer {
        if self.pawns.is_none() {
            self.pawns = Some(PawnLayer::new(Vec::new()));
        }
        self.pawn_spawner = Some(spawner);
        self
    }

    /// Configures the active map display name pushed into `MapTabView` when StatusMenu is open (lane A6).
    pub fn with_map_name(mut self, map_name: impl Into<String>) -> PlayDrawer {
        self.map_name = map_name.into();
        self
    }

    /// Attaches a windowed Ruffle [`WindowedUiLayer`] (`UiCompositor` over the 3D scene; lane H-PLAY-SYNC).
    /// Shares the live host [`wgpu::Instance`] and [`wgpu::Adapter`] with `WindowedUiLayer` so
    /// secondary Scaleform stages (`LoadCharacterMovieStage`) never fabricate a second instance.
    pub fn configure_wgpu_context(&mut self, instance: wgpu::Instance, adapter: wgpu::Adapter) {
        if let Some(ui) = self.ui.as_mut() {
            ui.set_wgpu_context(instance.clone(), adapter.clone());
        }
        self.wgpu_context = Some((instance, adapter));
    }

    pub fn with_ui(mut self, mut ui: WindowedUiLayer) -> PlayDrawer {
        if let Some((ref inst, ref adapter)) = self.wgpu_context {
            ui.set_wgpu_context(inst.clone(), adapter.clone());
        }
        if let Some(view) = self.extracted_badass_rank_view.clone() {
            let _ = ui.set_badass_rank_view(view);
        }
        if let Some(effective) = self.adapter_device_type {
            ui.set_integrated_gpu(is_integrated_or_cpu_device(effective));
        }
        self.active_status_tab = ui.active_status_tab();
        self.ui = Some(ui);
        self
    }

    /// Read-only access to the attached [`WindowedUiLayer`], if any.
    pub fn ui(&self) -> Option<&WindowedUiLayer> {
        self.ui.as_ref()
    }

    /// Mutable access to the attached [`WindowedUiLayer`], if any.
    pub fn ui_mut(&mut self) -> Option<&mut WindowedUiLayer> {
        self.ui.as_mut()
    }

    /// True when the active `UI_StatusMenu` tab is `Inventory` and 3D weapon thumbnails, `[F]` Inspect,
    /// and the 3rd-person Maya backdrop are allowed to render (`false` on `Skills`, `Map`, `MissionLog`,
    /// `BadassRank`; lane A6).
    pub fn wants_inventory_3d_overlay(&self) -> bool {
        self.ui.as_ref().map_or(
            self.active_status_tab.is_inventory(),
            WindowedUiLayer::wants_inventory_3d_overlay,
        )
    }

    /// Attaches ambient level particle emitters + sunlit dust motes rendered in the HDR VFX pass (lane VP5).
    pub fn with_ambient_vfx(mut self, ambient_vfx: AmbientVfxState) -> PlayDrawer {
        self.ambient_vfx = Some(ambient_vfx);
        self
    }

    /// Attached ambient VFX state, if any (lane VP5).
    pub fn ambient_vfx(&self) -> Option<&AmbientVfxState> {
        self.ambient_vfx.as_ref()
    }

    /// Attaches a live-play [`PlayAudioBridge`] driven from [`PlayDrawer::snapshot`] (lane A3).
    pub fn with_audio(mut self, mut audio: PlayAudioBridge) -> PlayDrawer {
        if self.last_applied_options_rev > 0 {
            audio.apply_user_options(&self.user_options);
        }
        if let Some(placements) = self.pending_ambient_sounds.take() {
            audio.set_ambient_sound_placements(placements);
        }
        if let Some(soundscape) = self.pending_soundscape.take() {
            let non_empty = !soundscape.replicated_ambient_sounds.is_empty()
                || !soundscape.sound_volumes.is_empty();
            audio.set_soundscape(soundscape);
            if non_empty {
                let _ = audio.stop_ambience();
                self.soundscape_active = true;
            } else {
                self.soundscape_active = false;
            }
        }
        self.report.borrow_mut().audio = Some(audio.stats());
        self.audio = Some(audio);
        self
    }

    /// Pre-loads a cooked map soundscape (`WillowReplicatedAmbientSound` + `WwiseSoundVolume`)
    /// onto `PlayDrawer`, stopping legacy `GlacialAmbience` whenever the soundscape is non-empty
    /// so `Ak_Play_Amb_Map_Glacial_Wind_Blizzard` never doubles up (Wave A2-1; **UNVERIFIED**).
    pub fn with_soundscape(
        mut self,
        soundscape: ow_assets::sound_volumes::MapSoundscapeExtraction,
    ) -> PlayDrawer {
        self.set_soundscape(soundscape);
        self
    }

    /// Installs or replaces the cooked map soundscape (`WillowReplicatedAmbientSound` +
    /// `WwiseSoundVolume`) on `self.audio`, stopping legacy `GlacialAmbience` when non-empty
    /// (Wave A2-1; **UNVERIFIED**).
    pub fn set_soundscape(
        &mut self,
        soundscape: ow_assets::sound_volumes::MapSoundscapeExtraction,
    ) {
        let non_empty = !soundscape.replicated_ambient_sounds.is_empty()
            || !soundscape.sound_volumes.is_empty();
        self.soundscape_active = non_empty;
        if let Some(audio) = self.audio.as_mut() {
            audio.set_soundscape(soundscape);
            if non_empty {
                let _ = audio.stop_ambience();
            }
        } else {
            self.pending_soundscape = Some(soundscape);
        }
    }

    /// Returns `true` when a non-empty cooked map soundscape is active (suppressing legacy `GlacialAmbience`).
    pub fn is_soundscape_active(&self) -> bool {
        self.soundscape_active
    }

    /// Attaches a placement-bearing [`ow_assets::scene::Scene`] for dynamic actor visibility
    /// registration (`register_dynamic_actors_from_scene`) and exact UPK path lookup (Wave A2-1).
    pub fn with_dynamic_actor_scene(mut self, scene: ow_assets::scene::Scene) -> PlayDrawer {
        let _ = self.register_dynamic_actors_from_scene(scene);
        self
    }

    /// Registers dynamic actors from `scene` onto `self.renderer` (if attached) and resets them to
    /// their `initially_hidden` states, replaying any queued visibility overrides (Wave A2-1).
    pub fn register_dynamic_actors_from_scene(
        &mut self,
        scene: ow_assets::scene::Scene,
    ) -> usize {
        self.dynamic_actors_scene = Some(scene);
        let mut registered = 0usize;
        if let (Some(renderer), Some(sc)) =
            (self.renderer.as_mut(), self.dynamic_actors_scene.as_ref())
        {
            registered = renderer.register_dynamic_actors_from_scene(sc);
            renderer.reset_actor_visibility();
            for (path, visible) in &self.replay_visibility_overrides {
                let _ = resolve_and_apply_actor_visibility(renderer, Some(sc), path, *visible);
            }
        }
        registered
    }

    /// Applies `(actor_path, visible)` overrides through `scene.find_placements_for_actor` onto
    /// `self.renderer` (buffering them if the renderer is not attached yet; Wave A2-1).
    pub fn apply_visibility_overrides(&mut self, overrides: &[(String, bool)]) -> usize {
        let mut applied = 0usize;
        for (path, visible) in overrides {
            let trimmed = path.trim();
            if trimmed.is_empty() {
                continue;
            }
            if self.replay_visibility_overrides.len() < MAX_DRAWER_VISIBILITY_QUEUE
                || self.replay_visibility_overrides.contains_key(trimmed)
            {
                self.replay_visibility_overrides
                    .insert(trimmed.to_string(), *visible);
            }
            if let Some(renderer) = self.renderer.as_mut() {
                if resolve_and_apply_actor_visibility(
                    renderer,
                    self.dynamic_actors_scene.as_ref(),
                    trimmed,
                    *visible,
                ) {
                    applied += 1;
                }
            } else {
                if self.pending_visibility_overrides.len() >= MAX_DRAWER_VISIBILITY_QUEUE {
                    self.pending_visibility_overrides.remove(0);
                }
                self.pending_visibility_overrides
                    .push((trimmed.to_string(), *visible));
            }
        }
        applied
    }

    /// Resets all registered dynamic actors back to their `initially_hidden` visibility state
    /// and clears queued/replayed visibility overrides (Wave A2-1).
    pub fn reset_actor_visibility(&mut self) {
        self.pending_visibility_overrides.clear();
        self.replay_visibility_overrides.clear();
        self.pending_visibility_reset = false;
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.reset_actor_visibility();
        }
    }

    /// Pre-loads decoded cooked `Glacial_P.upk` Cascade SubUV weather textures for upload into
    /// `VfxRenderer` during [`Self::attach`] (Wave A2-1).
    pub fn with_cooked_weather_textures(
        mut self,
        textures: crate::ambient_vfx::CookedGlacialWeatherTextures,
    ) -> PlayDrawer {
        self.pending_weather_textures = Some(textures);
        self
    }

    /// Mutable access to [`StoryActorLayer`] (for tests or LookAt control registration).
    pub fn story_actors_mut(&mut self) -> &mut crate::story_actors::StoryActorLayer {
        &mut self.story_actors
    }

    /// Registers cooked `WillowSkelControl_LookAtActor` specs on `archetype` (also retained so
    /// asynchronous story-cast loads apply them automatically on completion; Wave A2-1).
    pub fn register_archetype_look_at_controls(
        &mut self,
        archetype: ow_assets::story_cast::StoryActorArchetype,
        controls: Vec<crate::anim::tree::data::SkelControlLookAtSpec>,
    ) -> bool {
        if controls.is_empty() {
            return false;
        }
        let applied = self
            .story_actors
            .set_archetype_look_at_controls(archetype, controls.clone());
        if let Some((_, existing)) = self
            .pending_archetype_look_at_controls
            .iter_mut()
            .find(|(arch, _)| *arch == archetype)
        {
            *existing = controls;
        } else {
            self.pending_archetype_look_at_controls
                .push((archetype, controls));
        }
        applied
    }

    fn apply_pending_archetype_look_at_controls(&mut self) {
        for (archetype, controls) in &self.pending_archetype_look_at_controls {
            let _ = self
                .story_actors
                .set_archetype_look_at_controls(*archetype, controls.clone());
        }
        self.last_story_cast_archetype_count = self.story_actors.loaded_archetype_count();
    }

    /// Drains edge-triggered cooked `AnimNotify_AkEvent` foley events from [`StoryActorLayer`]
    /// (bounded per frame) and dispatches them spatially onto `AudioBus::Sfx`, skipping VO-prefixed
    /// events (`ak_play_vo*` / `vo_*` / `play_vo*`), suppressing Claptrap's repeating
    /// `Ak_Play_Claptrap_Run_Short_*` notifies (case-insensitive), and enforcing a minimum per-actor
    /// cooldown on rapid servo/pneumatic notifies across looping idle/wave wraps
    /// (Wave A2-1 / Wave 4B; **UNVERIFIED**).
    pub fn drain_and_dispatch_story_anim_notifies(&mut self) -> usize {
        let events = self.story_actors.take_anim_notify_audio_events();
        if events.is_empty() {
            return 0;
        }
        let listener = self.view.map(|view| {
            let [fwd, right, _] = rotator_axes(view.rotation);
            crate::audio::SpatialAudioListener {
                eye: [
                    f64::from(view.eye[0]),
                    f64::from(view.eye[1]),
                    f64::from(view.eye[2]),
                ],
                forward: fwd,
                right,
            }
        });
        let now_sec = self.vfx_sim_time.as_secs_f32();
        let mut dispatched = 0usize;
        for ev in events.into_iter().take(MAX_ANIM_NOTIFY_DISPATCH_PER_FRAME) {
            let event_name = ev.event_name.trim();
            if event_name.is_empty() {
                continue;
            }
            if crate::audio::is_vo_event_name(event_name) {
                self.anim_notify_vo_suppressed = self.anim_notify_vo_suppressed.saturating_add(1);
                continue;
            }
            let event_lower = event_name.to_ascii_lowercase();
            // Suppress Claptrap repeating `Ak_Play_Claptrap_Run_Short_*` notifies (e.g.
            // `Run_Short_point5`) that cause rhythmic noise bursts on looping clips (`UNVERIFIED`).
            if event_lower.contains("claptrap_run_short") {
                continue;
            }
            let is_servo_notify = event_lower.contains("ct_servo")
                || event_lower.contains("claptrap_pneumatic")
                || event_lower.contains("claptrap_flaps")
                || event_lower.contains("ct_shoulder");
            if is_servo_notify {
                let key = (ev.actor_id.trim().to_ascii_lowercase(), event_lower);
                if let Some(&last_sec) = self.anim_notify_servo_last_sec.get(&key)
                    && now_sec >= last_sec
                    && (now_sec - last_sec) < ANIM_NOTIFY_SERVO_COOLDOWN_SEC
                {
                    continue;
                }
                if self.anim_notify_servo_last_sec.len() >= MAX_ANIM_NOTIFY_COOLDOWN_KEYS
                    && !self.anim_notify_servo_last_sec.contains_key(&key)
                {
                    self.anim_notify_servo_last_sec.clear();
                }
                self.anim_notify_servo_last_sec.insert(key, now_sec);
            }
            if !ev.position_uu.iter().all(|c| c.is_finite()) {
                continue;
            }
            let Some(audio) = self.audio.as_mut() else {
                continue;
            };
            let (gain, pan) = if crate::audio::is_cinematic_2d_event_name(event_name) {
                (ANIM_NOTIFY_FOLEY_GAIN, 0.0)
            } else if let Some(ref l) = listener {
                let ref_dist =
                    crate::audio::DEFAULT_SPATIAL_REF_DISTANCE_UU.min(ANIM_NOTIFY_FOLEY_MAX_DIST_UU * 0.25);
                crate::audio::compute_spatial_gain_pan(
                    l,
                    [
                        f64::from(ev.position_uu[0]),
                        f64::from(ev.position_uu[1]),
                        f64::from(ev.position_uu[2]),
                    ],
                    ANIM_NOTIFY_FOLEY_GAIN,
                    ref_dist,
                    ANIM_NOTIFY_FOLEY_MAX_DIST_UU,
                )
            } else {
                (ANIM_NOTIFY_FOLEY_GAIN, 0.0)
            };
            if gain <= 1e-4 {
                continue;
            }
            let played = audio.engine_mut().play_event_panned_on_bus_with_switches(
                event_name,
                &[ow_assets::wwise::SWITCH_FIRST_PERSON],
                gain,
                pan,
                crate::audio::AudioBus::Sfx,
            );
            if played || audio.engine().store().is_none() {
                dispatched += 1;
                self.anim_notify_foley_dispatched =
                    self.anim_notify_foley_dispatched.saturating_add(1);
            }
        }
        dispatched
    }

    /// Returns `(foley_dispatched, vo_suppressed)` diagnostic counts from `AnimNotify_AkEvent` dispatch.
    pub fn anim_notify_dispatch_counts(&self) -> (u64, u64) {
        (self.anim_notify_foley_dispatched, self.anim_notify_vo_suppressed)
    }

    /// Returns the most recently resolved render [`ViewPose`] after wake-up / Matinee camera
    /// offsets (diagnostic helper for headless tests; **UNVERIFIED**).
    pub fn last_view(&self) -> Option<ViewPose> {
        self.view
    }

    /// Read-only access to the attached [`SceneRenderer`], if any.
    pub fn renderer(&self) -> Option<&SceneRenderer> {
        self.renderer.as_ref()
    }

    /// Read-only access to the attached [`VfxRenderer`], if any.
    pub fn vfx_renderer(&self) -> Option<&VfxRenderer> {
        self.vfx_renderer.as_ref()
    }

    /// Pre-loads 3D `AkAmbientSound` placements into `PlayAudioBridge`'s spatial ambient loop manager.
    pub fn with_ambient_sound_placements(
        mut self,
        placements: Vec<ow_assets::scene::AmbientSoundPlacement>,
    ) -> PlayDrawer {
        if let Some(audio) = self.audio.as_mut() {
            audio.set_ambient_sound_placements(placements);
        } else {
            self.pending_ambient_sounds = Some(placements);
        }
        self
    }

    /// Attaches a custom background [`AsyncWeaponVisualWorker`] (used by tests or custom loaders).
    pub fn with_async_weapon_worker(mut self, worker: AsyncWeaponVisualWorker) -> PlayDrawer {
        self.async_weapon_worker = Some(worker);
        self
    }

    /// Read-only access to the attached [`WorldSkeletalPropLayer`].
    pub fn world_skeletal_props(&self) -> &WorldSkeletalPropLayer {
        &self.world_skeletal_props
    }

    /// Number of cooked 3D story actor archetypes currently loaded into [`StoryActorLayer`].
    pub fn story_cast_loaded_count(&self) -> usize {
        self.story_actors.loaded_archetype_count()
    }

    /// Read-only access to the latest 3D `ClaptrapEye` pickup pose synced from `Snapshot`.
    pub fn claptrap_eye_pickup_pose(&self) -> Option<([f32; 3], f32)> {
        self.claptrap_eye_pickup_pose
    }

    /// Read-only access to the latest active `ThrownRockVisualSample` boulders queued for 3D rendering.
    pub fn pending_thrown_rocks(&self) -> &[crate::projectiles::ThrownRockVisualSample] {
        &self.pending_thrown_rocks
    }

    /// Read-only access to the active [`PlayAudioBridge`], if attached.
    pub fn audio(&self) -> Option<&PlayAudioBridge> {
        self.audio.as_ref()
    }

    /// Mutable access to the active [`PlayAudioBridge`], if attached.
    pub fn audio_mut(&mut self) -> Option<&mut PlayAudioBridge> {
        self.audio.as_mut()
    }

    /// Stops all map-scoped music and ambient bed loops cleanly via [`AudioEngine::stop_map_audio`]
    /// so transitioning out of a map never leaves overlapping beds playing (Wave 2; **UNVERIFIED**).
    pub fn stop_map_audio(&mut self) {
        self.last_music_map = None;
        self.soundscape_active = false;
        self.pending_soundscape = None;
        if let Some(audio) = self.audio.as_mut() {
            audio.engine_mut().stop_map_audio();
        }
    }

    /// Clears transient per-map boss, cannon-shell, menu-hover/options, and VFX tracking state so
    /// switching maps or returning to `Menumap` never leaves stale overlays, boss shells, or stuck
    /// menu sub-tabs behind (`w5-menus-gear-visuals`, Wave 6 live wire-up; **UNVERIFIED**).
    fn clear_transient_map_presentation_state(&mut self, entering_front_end: bool) {
        self.pause_options_open = false;
        self.pause_options_menu = None;
        self.front_end_options_menu = None;
        self.menumap_orbit_dragging = false;
        self.menumap_drag_last_pos = None;
        self.last_cursor_physical_pos = None;
        self.inventory_pointer.reset();
        self.active_cannon_shells.clear();
        self.seen_cannon_shell_ids.clear();
        self.pending_cannon_shells.clear();
        self.pending_grenade_warnings.clear();
        self.pending_thrown_rocks.clear();
        self.hammerlock_eye_fix_dispatched = false;
        self.flynt_fire_wave_cooldown_sec = 0.0;
        self.last_dispatched_boss_sfx_events.clear();
        self.played_eye_rip_cinematic_events.clear();
        self.opened_container_vfx_ids.clear();
        self.anim_notify_servo_last_sec.clear();
        self.world_discovery_timer = None;
        self.last_ambient_cam_pos = None;
        self.live_hud_warning_state = LiveHudWarningState::default();
        if entering_front_end {
            if let Some(ref mut fe) = self.front_end_menu {
                fe.reset_for_main_menu(fe.has_saved_session);
            }
        } else {
            self.front_end_menu = None;
        }
    }

    /// Cleanly resets `PlayDrawer`, optional [`crate::pause_movie::PauseMovieState`], optional
    /// [`crate::char_select_movie::CharacterSelectStage`], and [`FrontEndMenuState`] across a map
    /// transition (e.g. `Glacial_P` -> `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P` or back to
    /// `Menumap`), clearing stale transient VFX/boss/menu/visibility state while preserving
    /// persistent user options (`w5-menus-gear-visuals`, Wave 6 live wire-up; **UNVERIFIED**).
    pub fn reset_for_map_transition(
        &mut self,
        target_map_name: &str,
        pause_movie: Option<&mut crate::pause_movie::PauseMovieState>,
        char_select: Option<&mut crate::char_select_movie::CharacterSelectStage>,
        has_saved_session: bool,
    ) -> (bool, bool) {
        let clean = target_map_name.trim();
        let effective_map = if clean.is_empty() {
            self.map_name.clone()
        } else {
            clean.to_string()
        };
        let entering_front_end = is_front_end_menu_map(&effective_map);
        if let Some(pm) = pause_movie {
            pm.reset_for_map_transition(effective_map.as_str());
        }
        if let Some(cs) = char_select {
            cs.reset_for_new_game();
        }
        self.pause_menu = None;
        self.fast_travel_menu = None;
        self.vendor_ui = None;
        self.inventory_ui = None;
        self.boss_intro_card = None;
        self.world_discovery = None;
        self.echo_caller = None;
        self.mission_fanfare = None;
        self.dialog_subtitle = None;
        self.audio_saw_story_dialog = false;
        self.vfx_state = VfxState::new();
        self.transient_lights = TransientLightPool::new();
        self.render_interp = RenderFrameInterpolator::new();
        self.clear_transient_map_presentation_state(entering_front_end);
        if entering_front_end {
            match self.front_end_menu.as_mut() {
                Some(fe) => fe.reset_for_main_menu(has_saved_session),
                None => {
                    let mut fe = FrontEndMenuState::new(has_saved_session);
                    fe.reset_for_main_menu(has_saved_session);
                    self.front_end_menu = Some(fe);
                }
            }
        }
        self.reset_actor_visibility();
        if clean.is_empty() {
            self.stop_map_audio();
            (false, false)
        } else {
            self.switch_map_audio(clean)
        }
    }

    /// Cleanly resets `PlayDrawer` and Front-End / Pause / Character Select menu states when
    /// returning to the Main Menu (`Menumap`) from gameplay or cancelling Character Select
    /// (`w5-menus-gear-visuals`, Wave 6 live wire-up; **UNVERIFIED**).
    pub fn reset_for_front_end_return(
        &mut self,
        pause_movie: Option<&mut crate::pause_movie::PauseMovieState>,
        char_select: Option<&mut crate::char_select_movie::CharacterSelectStage>,
        has_saved_session: bool,
    ) {
        let _ = self.reset_for_map_transition(
            crate::pause_movie::DEFAULT_LIVE_PLAY_MAP_NAME,
            pause_movie,
            char_select,
            has_saved_session,
        );
    }

    /// Switches map audio (`stop_map_audio` + `switch_map_music`), camera-local weather preset, and
    /// transient per-map presentation state cleanly across `Glacial_P` -> `SouthernShelf_P` ->
    /// `Ice_P` -> `Sanctuary_P` (or back to `Menumap`) with zero overlapping music beds or stale
    /// boss/menu state (Wave 2 / Wave 6; **UNVERIFIED** host tuning).
    pub fn switch_map_audio(&mut self, map_name: &str) -> (bool, bool) {
        let clean = map_name.trim();
        if clean.is_empty() {
            return (false, false);
        }
        self.map_name = clean.to_string();
        self.soundscape_active = false;
        self.pending_soundscape = None;
        self.pending_ambient_sounds = None;
        self.clear_transient_map_presentation_state(is_front_end_menu_map(clean));
        let preset = crate::ambient_vfx::AmbientWeatherPreset::for_map(clean);
        let palette = crate::ambient_vfx::AmbientBiomePalette::for_map(clean);
        if let Some(ambient) = self.ambient_vfx.take() {
            self.ambient_vfx = Some(
                ambient
                    .with_weather_preset(preset)
                    .with_biome_palette(palette),
            );
        }
        let Some(audio) = self.audio.as_mut() else {
            self.last_music_map = Some(clean.to_string());
            return (false, false);
        };
        if is_front_end_menu_map(clean) {
            audio.engine_mut().stop_map_audio();
            self.last_music_map = Some(clean.to_string());
            return (false, false);
        }
        let started = audio.engine_mut().switch_map_music(clean, 0.35, 0.45);
        self.last_music_map = Some(clean.to_string());
        self.report.borrow_mut().audio = Some(audio.stats());
        started
    }

    /// Builds the live [`crate::hud_movie::VehicleHudState`] when seated in a vehicle, preferring
    /// rich bridged state (turret heat, seat role) and falling back to `driving_vehicle_hud`
    /// (`UNVERIFIED`).
    pub fn build_live_vehicle_hud_state(&self) -> Option<crate::hud_movie::VehicleHudState> {
        resolve_live_vehicle_hud_state(
            self.bridged_vehicle_hud.as_ref(),
            self.driving_vehicle_hud.as_ref(),
        )
    }

    /// Builds the live [`crate::hud_movie::Bl2HudState`] from the most recent snapshot including
    /// [`crate::hud_movie::Bl2HudState::with_vehicle`] when driving an Outrunner (`UNVERIFIED`).
    pub fn build_live_bl2_hud_state(&self) -> crate::hud_movie::Bl2HudState {
        let mut st = build_bl2_hud_state_from_snapshot(
            self.hud.as_ref(),
            self.loadout_hud.as_ref(),
            self.mission_tracker.as_ref(),
            self.down_phase,
            self.ffyl_remaining_ratio,
            self.second_wind_active,
            self.status_toast.as_deref(),
            self.injured_tip.as_deref(),
            self.interact_prompt.as_deref(),
        )
        .with_vehicle(self.build_live_vehicle_hud_state());
        if let Some((cur, max)) = self.grenade_counts {
            st.grenades = cur.min(max);
            st.grenades_max = max;
        }
        st.level_up_count = self.level_up_count;
        st.hud_booted = self.hud_booted;
        st
    }

    /// Read-only access to the drawer's manufacturer-tuned [`crate::viewmodel::FiringGlowImpulse`].
    pub fn firing_glow_impulse(&self) -> &crate::viewmodel::FiringGlowImpulse {
        &self.firing_glow_impulse
    }

    /// Active Big Bertha cannon shell visuals drained on the most recent snapshot (`UNVERIFIED`).
    pub fn pending_cannon_shells(&self) -> &[crate::projectiles::CannonShellVisualSample] {
        &self.pending_cannon_shells
    }

    /// Active incoming boss/MIRV grenade fuse warning indicators drained on the most recent snapshot (`UNVERIFIED`).
    pub fn pending_grenade_warnings(&self) -> &[crate::projectiles::GrenadeWarningIndicator] {
        &self.pending_grenade_warnings
    }

    /// Most recent live [`crate::hud_movie::ActionSkillHudCue`] synced on this drawer (`UNVERIFIED`).
    pub fn last_action_skill_hud_cue(&self) -> Option<&crate::hud_movie::ActionSkillHudCue> {
        self.last_action_skill_hud_cue.as_ref()
    }

    /// Most recent live [`crate::missions_movie::MissionTurnInBanner`] synced on this drawer (`UNVERIFIED`).
    pub fn last_mission_turn_in_banner(&self) -> Option<&crate::missions_movie::MissionTurnInBanner> {
        self.last_mission_turn_in_banner.as_ref()
    }

    /// Most recent live [`crate::vendor_movie::VendorAmmoRefillCue`] synced on this drawer (`UNVERIFIED`).
    pub fn last_vendor_ammo_refill_cue(&self) -> Option<&crate::vendor_movie::VendorAmmoRefillCue> {
        self.last_vendor_ammo_refill_cue.as_ref()
    }

    /// Most recent formatted unspent skill points badge synced on this drawer (`UNVERIFIED`).
    pub fn last_unspent_points_badge(&self) -> Option<&str> {
        self.last_unspent_points_badge.as_deref()
    }

    /// Read-only access to the active [`StoryActorLayer`].
    pub fn story_actors(&self) -> &crate::story_actors::StoryActorLayer {
        &self.story_actors
    }

    /// Read-only access to the latest Pause -> `UI_Options` open flag synced from `Snapshot`.
    pub fn is_pause_options_open(&self) -> bool {
        self.pause_options_open
    }

    /// Read-only access to the latest applied [`crate::pause_movie::HostUserOptions`].
    pub fn user_options(&self) -> &crate::pause_movie::HostUserOptions {
        &self.user_options
    }

    /// Non-blocking loadout visual sync helper used by both `encode()` and `shoot()`:
    /// - When `self.async_weapon_worker` (or `self.cooked`) is present, dispatches missing weapon
    ///   slots onto the background worker thread and keeps the previous weapon mesh visible until
    ///   the decoded `WeaponVisualSlot` arrives (zero render-thread `DefStore::open`/BCn hitch!).
    /// - When `self.cooked` is `None` and no async worker is attached (synthetic unit tests),
    ///   falls back directly to `self.weapon_builder`.
    fn poll_and_sync_loadout_visuals(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene_fmt: wgpu::TextureFormat,
    ) {
        let mut drained_any = false;
        if let Some(worker) = self.async_weapon_worker.as_mut() {
            let drained = worker.drain_ready(&mut self.prewarmed_weapon_slots);
            drained_any = drained > 0;
        }
        if let Some(updated_slots) = self.pending_loadout_sync.take() {
            if self.async_weapon_worker.is_none()
                && let Some(cooked_dir) = self.cooked.clone()
            {
                self.async_weapon_worker = AsyncWeaponVisualWorker::spawn(cooked_dir);
            }
            if let Some(worker) = self.async_weapon_worker.as_mut() {
                let mut missing = false;
                for (idx, slot) in updated_slots.iter().enumerate() {
                    let wanted = crate::viewmodel::WeaponVisualKey::from_slot(slot);
                    let already_loaded = self.weapons.as_ref().is_some_and(|w| {
                        (0..w.slot_count()).any(|i| {
                            w.slot(i).and_then(|s| s.key.as_ref()).is_some_and(|k| k == &wanted)
                        })
                    });
                    let already_prewarmed = self
                        .prewarmed_weapon_slots
                        .iter()
                        .any(|v| v.key.as_ref() == Some(&wanted));
                    if !already_loaded && !already_prewarmed && !worker.is_failed(&wanted) {
                        if worker.enqueue(idx, slot) {
                            missing = true;
                        }
                    }
                }
                if missing {
                    // Hold pending slots and keep previous weapon mesh visible until worker completes!
                    self.pending_async_loadout_slots = Some(updated_slots);
                    return;
                }
            }
            self.pending_async_loadout_slots = Some(updated_slots);
            drained_any = true;
        }
        if !drained_any {
            return;
        }
        let Some(updated_slots) = self.pending_async_loadout_slots.clone() else {
            return;
        };
        if let Some(worker) = self.async_weapon_worker.as_ref()
            && !worker.is_disconnected()
        {
            let still_waiting = updated_slots.iter().any(|slot| {
                let wanted = crate::viewmodel::WeaponVisualKey::from_slot(slot);
                let already_loaded = self.weapons.as_ref().is_some_and(|w| {
                    (0..w.slot_count()).any(|i| {
                        w.slot(i).and_then(|s| s.key.as_ref()).is_some_and(|k| k == &wanted)
                    })
                });
                let already_prewarmed = self
                    .prewarmed_weapon_slots
                    .iter()
                    .any(|v| v.key.as_ref() == Some(&wanted));
                !already_loaded && !already_prewarmed && !worker.is_failed(&wanted)
            });
            if still_waiting {
                return;
            }
        }
        self.pending_async_loadout_slots = None;
        if self.weapons.is_none() && !updated_slots.is_empty() {
            self.weapons = Some(LoadoutVisuals::new(Vec::new()));
        }
        let use_async_only = self.async_weapon_worker.is_some();
        if let Some(weapons) = &mut self.weapons
            && (self.weapon_builder.is_some()
                || !self.prewarmed_weapon_slots.is_empty()
                || use_async_only)
        {
            let prewarmed = &mut self.prewarmed_weapon_slots;
            let builder = &mut self.weapon_builder;
            weapons.sync_slots(&updated_slots, device, queue, scene_fmt, &mut |idx, slot| {
                let wanted = crate::viewmodel::WeaponVisualKey::from_slot(slot);
                if let Some(pos) = prewarmed
                    .iter()
                    .position(|v| v.key.as_ref() == Some(&wanted))
                {
                    return Ok(prewarmed.remove(pos));
                }
                if !use_async_only && let Some(b) = builder.as_mut() {
                    b(idx, slot)
                } else {
                    Err("weapon visual slot still decoding or unavailable".to_string())
                }
            });
            if weapons.slot_count() == 0 {
                if let Some(arms) = &mut self.arms
                    && self.pending_active_slot.is_none()
                {
                    arms.set_unarmed(true);
                }
            } else {
                if let Some(slot_idx) = self.pending_active_slot {
                    weapons.set_active(slot_idx);
                }
                if let Some(arms) = &mut self.arms {
                    arms.set_unarmed(false);
                    arms.set_weapon_family(weapons.active_family());
                }
            }
        }
    }

    /// Attaches pre-extracted cooked `Part_VoG_Echo` assets for [`AngelVogPass`] (Wave 5 P5-01 / P5-19).
    pub fn with_angel_vog_assets(
        mut self,
        assets: Option<ow_assets::vog_assets::VogEchoAssets>,
    ) -> PlayDrawer {
        if let Some(ref a) = assets {
            self.angel_vog_state.apply_assets(a);
        }
        self.angel_vog_assets = assets;
        self
    }

    /// Configures the Borderlands 2 install root (or `WillowGame/Movies` folder) on
    /// [`AngelVogState`] so VoG calls automatically stream Bink 1 (`BIK*`) or Bink 2 (`KB2*` via
    /// `ow-bink2-bridge.exe` + installed `bink2w32.dll`) videos when present, falling back cleanly
    /// to the RMS-animated `Tex_StaticAngelMonitor` flipbook when unavailable.
    pub fn with_angel_vog_movies_root(mut self, install_root: &Path) -> PlayDrawer {
        self.angel_vog_state.set_movies_root(install_root);
        self
    }

    /// Read-only view of the live screen-space `Part_VoG_Echo` Angel/Lilith hologram state.
    pub fn angel_vog_state(&self) -> &crate::angel_vog::AngelVogState {
        &self.angel_vog_state
    }

    /// Mutable access to the live screen-space `Part_VoG_Echo` Angel/Lilith hologram state.
    pub fn angel_vog_state_mut(&mut self) -> &mut crate::angel_vog::AngelVogState {
        &mut self.angel_vog_state
    }

    /// Read-only view of the attached `AngelVogPass` GPU renderer, if attached.
    pub fn angel_vog_pass(&self) -> Option<&crate::angel_vog::AngelVogPass> {
        self.angel_vog_pass.as_ref()
    }

    /// Attaches initial [`HostUserOptions`] and applies them live to FOV and 4-bus audio volumes
    /// (Wave 5 P5-04 / P5-13 / P5-19).
    pub fn with_user_options(mut self, options: crate::pause_movie::HostUserOptions) -> PlayDrawer {
        self.apply_user_options(&options);
        self
    }

    /// Applies sanitized [`HostUserOptions`] live onto 4-bus audio volumes (`audio.apply_user_options`),
    /// horizontal FOV (`self.fov_deg`), and `ActionBridge::set_user_options` (Wave 5 P5-04 / P5-13 / P5-19).
    pub fn apply_user_options(&mut self, options: &crate::pause_movie::HostUserOptions) {
        let sanitized = options.sanitized();
        self.user_options = sanitized;
        self.fov_deg = f64::from(sanitized.fov_deg).clamp(MIN_FOV_DEG, MAX_FOV_DEG);
        if let Some(audio) = self.audio.as_mut() {
            audio.apply_user_options(&sanitized);
        }
        if let Some(bridge) = self.action_bridge.as_ref() {
            bridge.set_user_options(&sanitized);
        }
        if self.last_applied_options_rev == 0 {
            self.last_applied_options_rev = 1;
        }
    }

    /// Resolves authoritative scoped-vs-reflex ADS handoff using
    /// [`LoadoutVisuals::active_scoped_ads_handoff`] when 3D weapon slots are assembled so reflex
    /// optics (`bScoped = false`, e.g. `Pistol_Scope_Dahl`, `SG_Scope_Torgue`) keep the 3D weapon
    /// viewmodel visible at full ADS with no sniper scope overlay, while magnifying scopes
    /// (`bScoped = true`) fade across `0.72..=0.92` and hide the viewmodel at `0.827`
    /// (Wave 5A P5-03 / P5-19).
    pub(super) fn resolve_scoped_ads_handoff(&self) -> (Option<ScopeOverlayState>, bool) {
        let modal_open = self.front_end_menu.is_some()
            || self.inventory_ui.is_some()
            || self.vendor_ui.is_some()
            || self.pause_menu.is_some()
            || self.fast_travel_menu.is_some()
            || self.boss_intro_card.is_some()
            || self.matinee_director_camera.is_some()
            || self.driving_vehicle_hud.is_some();
        if modal_open {
            return (None, self.hide_viewmodel_for_scope);
        }
        let Some(weapons) = self.weapons.as_ref().filter(|w| w.slot_count() > 0) else {
            return (self.scope_overlay, self.hide_viewmodel_for_scope);
        };
        let handoff = weapons.active_scoped_ads_handoff();
        if !handoff.is_scoped {
            // Iron sights or reflex optics (`bScoped = false`): never trigger magnifying sniper
            // scope overlay and never hide the 3D weapon viewmodel for scope zoom!
            return (None, false);
        }
        let blend = if self.active_ads_blend.is_finite() {
            self.active_ads_blend.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let alpha = handoff.scope_overlay_alpha(blend);
        let hide_vm = handoff.should_hide_viewmodel(blend);
        let scope_overlay = (alpha > 0.01).then(|| {
            if let Some(mut existing) = self.scope_overlay {
                existing.alpha = alpha;
                existing
            } else {
                let mfr = self
                    .loadout_hud
                    .as_ref()
                    .map(|h| h.manufacturer.as_str())
                    .unwrap_or("");
                let base_fov = self.fov_deg.clamp(MIN_FOV_DEG, MAX_FOV_DEG) as f32;
                let end_fov = handoff.zoomed_end_fov_deg.clamp(5.0, base_fov);
                ScopeOverlayState {
                    alpha,
                    zoom_magnification: (base_fov / end_fov).clamp(1.0, 16.0),
                    style: crate::overlay::ScopeReticleStyle::from_manufacturer(mfr),
                    element_rgb: None,
                    ammo_ratio: 1.0,
                }
            }
        });
        (scope_overlay, hide_vm)
    }

    /// Attaches a pre-spawned background [`crate::story_actors::StoryCastLoadHandle`] so cooked 3D
    /// opening-campaign story characters load concurrently with `Scene::load` and upload as soon as
    /// ready (lane STORY-C3, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn with_story_cast_handle(
        mut self,
        handle: crate::story_actors::StoryCastLoadHandle,
    ) -> PlayDrawer {
        self.story_cast_handle = Some(handle);
        self
    }

    /// Attaches a pre-spawned background [`crate::loot_meshes::LootContainerMeshLoadHandle`] so
    /// cooked 3D skeletal loot containers (Bullymong piles, boxes, ammo chests, lockers) upload
    /// and render as soon as their templates finish decoding (**UNVERIFIED**).
    pub fn with_loot_container_meshes_handle(
        mut self,
        handle: crate::loot_meshes::LootContainerMeshLoadHandle,
    ) -> PlayDrawer {
        self.loot_container_meshes_handle = Some(handle);
        self
    }

    /// Attaches a pre-spawned background [`crate::loot_meshes::StaticPickupCatalogLoadHandle`]
    /// decoded from the map's already-open packages so ammo, cash, health, and eridium drops
    /// render in 3D with zero synchronous `DefStore::open` stalls on chest open (**UNVERIFIED**).
    pub fn with_static_pickup_catalog_handle(
        mut self,
        handle: crate::loot_meshes::StaticPickupCatalogLoadHandle,
    ) -> PlayDrawer {
        self.static_pickup_catalog_handle = Some(handle);
        self
    }

    /// Attaches an externally managed background pickup mesh decode channel pair `(req_tx, res_rx)`
    /// to [`WorldPickupMeshLayer`] so `!Send` decoders (`DefStore` + `ObjectSpace`) can live inside
    /// a dedicated worker thread without ever blocking the render thread (**UNVERIFIED**).
    pub fn with_async_pickup_channel(
        mut self,
        req_tx: mpsc::Sender<crate::loot_meshes::PickupDecodeRequest>,
        res_rx: mpsc::Receiver<crate::loot_meshes::PickupDecodeResponse>,
    ) -> PlayDrawer {
        self.world_pickups.attach_async_channel(req_tx, res_rx);
        self
    }

    /// Attaches a persistent background pickup mesh decode worker to [`WorldPickupMeshLayer`] so
    /// newly dropped weapons/gear never block the render thread on cache misses (**UNVERIFIED**).
    pub fn with_async_pickup_decoder<F>(mut self, decoder: F) -> PlayDrawer
    where
        F: FnMut(crate::loot_meshes::PickupDecodeRequest) -> Option<crate::viewmodel::WeaponVisualSlot>
            + Send
            + 'static,
    {
        self.world_pickups.attach_async_decoder(decoder);
        self
    }

    /// Configures the installed cooked package directory for lazy 3D inventory weapon thumbnail rendering
    /// (`None` in headless/synthetic tests; lane VP-INV3).
    pub fn with_cooked(mut self, cooked: Option<PathBuf>) -> PlayDrawer {
        self.cooked = cooked;
        self
    }

    /// Connects the shared [`ActionBridge`] so [`PlayDrawer::window_event`] routes Inventory mouse hover,
    /// clicks, drag-and-drop, wheel scroll, and Inspect orbit/zoom back to [`PlayWorld`] (lane P5).
    pub fn with_action_bridge(mut self, bridge: ActionBridge) -> PlayDrawer {
        self.kismet_camera_fade = None;
        self.live_matinee_fade_alpha = None;
        self.last_bridged_matinee_ak_events.clear();
        self.last_kismet_bridge_key = Some(wave5_bridge_key(&bridge));
        self.action_bridge = Some(bridge);
        self
    }

    /// Overrides the default 3rd-person Maya ECHO stage framing preset (lane P5).
    pub fn with_maya_stage_config(mut self, config: MayaStageConfig) -> PlayDrawer {
        self.maya_stage_config = config.sanitized();
        if let Some(maya) = self.inventory_maya.as_mut() {
            *maya.config_mut() = self.maya_stage_config;
        }
        self
    }

    /// True once [`InventoryMayaStage`] has been lazily initialized on the first visible Inventory frame.
    pub fn has_inventory_maya(&self) -> bool {
        self.inventory_maya.is_some()
    }

    /// Publishes [`LiveMayaSkillModifiers`] from `WindowedUiLayer::skill_tree()` into `ActionBridge` ONLY when
    /// `MayaSkillTreeState::revision()` advances (0 idle work per frame; lane SM2-SKILLS-LIVE-AND-POLISH).
    pub(super) fn publish_skill_modifiers_if_changed(&mut self) {
        let Some(bridge) = self.action_bridge.as_ref() else {
            return;
        };
        let Some(ui) = self.ui.as_ref() else {
            return;
        };
        let rev = ui.skill_tree().revision();
        if rev != self.last_published_skill_revision {
            let tree = ui.skill_tree();
            let mods = LiveMayaSkillModifiers::from_skill_tree(tree);
            bridge.push_skill_modifiers(mods);
            let mut allocs = Vec::new();
            let action = tree.action_skill();
            if action.rank > 0 {
                allocs.push(SaveSkillAllocation::new(action.id.clone(), action.rank));
            }
            for branch in tree.branches() {
                for node in &branch.nodes {
                    if node.rank > 0 {
                        allocs.push(SaveSkillAllocation::new(node.id.clone(), node.rank));
                    }
                }
            }
            bridge.set_skill_allocations_from_ui(tree.available_points(), allocs);
            self.last_published_skill_revision = rev;
        }
    }

    /// True once [`InventoryThumbLayer`] has been lazily initialized on the first open native inventory frame.
    pub fn has_inventory_thumbs(&self) -> bool {
        self.inventory_thumbs.is_some()
    }

    /// Routes pointer events through `WindowedUiLayer::handle_status_tab_click` first (top-bar tabs and
    /// Maya Skills Tree nodes), then through [`InventoryPointerState`] ONLY while on `StatusMenuTab::Inventory`
    /// (`wants_inventory_3d_overlay() == true`).
    pub(super) fn handle_inventory_window_event(&mut self, event: &winit::event::WindowEvent) {
        use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
        let Some(inv_view) = self.inventory_ui.as_deref() else {
            return;
        };
        let viewport = self.size.or(self.window).unwrap_or((1280, 720));

        let prev_cursor_pos = self.last_cursor_physical_pos;
        let mut pointer_moved = false;
        if let WindowEvent::CursorMoved { position, .. } = event {
            if position.x.is_finite() && position.y.is_finite() {
                let next = (position.x as f32, position.y as f32);
                pointer_moved = prev_cursor_pos.is_some_and(|prev| prev != next);
                self.last_cursor_physical_pos = Some(next);
            }
        } else if matches!(event, WindowEvent::Focused(false)) {
            self.last_cursor_physical_pos = None;
        }

        // Route left-clicks FIRST through `WindowedUiLayer::handle_status_tab_click_outcome` (top-bar tabs
        // `Mission|Map|Inventory|Skills|Badass`, native Skills `getBounds` cells/arrows/close, and fallback nodes).
        if let WindowEvent::MouseInput {
            state: ElementState::Pressed,
            button: MouseButton::Left,
            ..
        } = event
            && let Some((px, py)) = self.last_cursor_physical_pos
            && let Some(ui) = self.ui.as_mut()
        {
            let prev_tab = ui.active_status_tab();
            match ui.handle_status_tab_click_outcome(px, py, viewport) {
                ui_layer::StatusTabClickOutcome::CloseMenu => {
                    if let Some(bridge) = self.action_bridge.as_ref() {
                        bridge.push_inventory_mouse(InventoryMouseCommand::Close);
                    }
                    return;
                }
                ui_layer::StatusTabClickOutcome::Consumed => {
                    let next_tab = ui.active_status_tab();
                    self.active_status_tab = next_tab;
                    if next_tab != prev_tab {
                        self.inventory_pointer.reset_interaction();
                        if !next_tab.is_inventory() {
                            let _ = ui.set_inventory_hover(None, None);
                        }
                        let _ = ui.clear_non_inventory_hover();
                        if next_tab == StatusMenuTab::Map {
                            sync_map_live_pose(ui, &self.map_name, self.view);
                        }
                        if let Some(bridge) = self.action_bridge.as_ref() {
                            bridge.push_inventory_mouse(InventoryMouseCommand::SelectStatusTab(next_tab));
                        }
                    }
                    self.publish_skill_modifiers_if_changed();
                    return;
                }
                ui_layer::StatusTabClickOutcome::Ignored => {}
            }
        }

        // Skip Inventory cell hit-testing/hover whenever on a non-Inventory tab (`!wants_inventory_3d_overlay()`).
        if !self.wants_inventory_3d_overlay() {
            match event {
                WindowEvent::CursorMoved { position, .. } => {
                    if let Some(stage_pos) = normalize_pointer_to_stage((position.x, position.y), viewport) {
                        self.inventory_pointer.set_last_pos_stage(stage_pos);
                    }
                    if let (Some((px, py)), Some(ui)) =
                        (self.last_cursor_physical_pos, self.ui.as_mut())
                    {
                        if ui.is_active_native_non_inventory_ready() {
                            if pointer_moved {
                                let _ = ui.handle_status_tab_hover(px, py, viewport);
                            }
                        } else {
                            let nav_tab = ui
                                .hit_test_status_tab(px, py, viewport)
                                .map(StatusMenuTab::index);
                            ui.set_inventory_hover(None, nav_tab);
                        }
                    }
                }
                WindowEvent::MouseWheel { delta, .. } => {
                    let y = match delta {
                        MouseScrollDelta::LineDelta(_, y) => f64::from(*y),
                        MouseScrollDelta::PixelDelta(pos) => pos.y,
                    };
                    if let Some(ui) = self.ui.as_mut() {
                        let _ = ui.handle_status_tab_wheel(y);
                    }
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
                    let native_tab_active = self
                        .ui
                        .as_ref()
                        .is_some_and(WindowedUiLayer::is_active_native_non_inventory_ready);
                    let close_hit = !native_tab_active
                        && self.inventory_pointer.last_pos_stage().is_some_and(|(sx, sy)| {
                            self.ui
                                .as_ref()
                                .and_then(WindowedUiLayer::inventory_visual_layout)
                                .and_then(|l| l.close_button_rect)
                                .is_some_and(|r| point_in_rect(sx, sy, r))
                        });
                    if close_hit
                        && let Some(bridge) = self.action_bridge.as_ref()
                    {
                        bridge.push_inventory_mouse(InventoryMouseCommand::Close);
                    }
                }
                WindowEvent::Focused(false) => {
                    self.inventory_pointer.reset();
                    if let Some(ui) = self.ui.as_mut() {
                        ui.set_inventory_hover(None, None);
                        let _ = ui.clear_non_inventory_hover();
                    }
                }
                _ => {}
            }
            return;
        }

        let layout = self
            .ui
            .as_ref()
            .and_then(WindowedUiLayer::inventory_visual_layout);
        let output = match event {
            WindowEvent::CursorMoved { position, .. } => {
                let Some(stage_pos) = normalize_pointer_to_stage((position.x, position.y), viewport) else {
                    return;
                };
                self.inventory_pointer
                    .on_cursor_moved(stage_pos, layout, inv_view)
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => self.inventory_pointer.on_left_button(
                *state == ElementState::Pressed,
                Instant::now(),
                layout,
                inv_view,
            ),
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Right,
                ..
            } => self
                .inventory_pointer
                .on_right_button(*state == ElementState::Pressed, inv_view),
            WindowEvent::MouseWheel { delta, .. } => {
                let y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(*y),
                    MouseScrollDelta::PixelDelta(pos) => pos.y,
                };
                self.inventory_pointer.on_wheel(y, inv_view)
            }
            WindowEvent::Focused(false) => {
                self.inventory_pointer.reset();
                InventoryPointerOutput {
                    commands: Vec::new(),
                    hover_update: Some((None, None)),
                }
            }
            _ => return,
        };

        if let Some((hover_target, nav_tab)) = output.hover_update
            && let Some(ui) = self.ui.as_mut()
        {
            let cell_path = match hover_target {
                Some(InventoryHoverTarget::EquippedCell(slot)) => {
                    Bl2InventoryDriver::equipped_cell_path(slot)
                }
                Some(InventoryHoverTarget::BackpackVisible(vis_idx)) => ui
                    .inventory_backpack_cell_path(vis_idx)
                    .map(str::to_string),
                None => None,
            };
            ui.set_inventory_hover(cell_path.as_deref(), nav_tab);
        }

        if let Some(bridge) = self.action_bridge.as_ref() {
            for cmd in output.commands {
                bridge.push_inventory_mouse(cmd);
            }
        }
    }

    /// Polls non-blocking background pre-warm receivers and installs any already-completed off-thread results
    /// immediately (used on early Inventory open so background work is never duplicated).
    pub(super) fn poll_ready_prewarm_receivers(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) {
        if let Some(rx) = self.prewarm_maya_rx.as_ref() {
            match rx.try_recv() {
                Ok(res) => {
                    self.prewarm_maya_rx = None;
                    if let Ok(prepared) = res
                        && self.inventory_maya.as_ref().is_none_or(|m| !m.is_initialized())
                    {
                        let shared = self
                            .inventory_thumbs
                            .as_ref()
                            .map(InventoryThumbLayer::shared_skinned_pipelines);
                        let maya = self.inventory_maya.get_or_insert_with(|| {
                            InventoryMayaStage::new(self.cooked.clone(), format)
                                .with_config(self.maya_stage_config)
                        });
                        maya.install_prepared(device, queue, shared, prepared);
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.prewarm_maya_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = self.prewarm_startup_rx.as_ref() {
            match rx.try_recv() {
                Ok(res) => {
                    self.prewarm_startup_rx = None;
                    if let Ok(ctx) = res {
                        let thumbs = self.inventory_thumbs.get_or_insert_with(|| {
                            InventoryThumbLayer::new(device, format, self.cooked.clone())
                        });
                        thumbs.install_prewarmed_startup(ctx);
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.prewarm_startup_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }

    /// Executes AT MOST ONE lightweight Inventory pre-warm slice on a closed gameplay idle frame so closed FPS
    /// stays smooth while eliminating the first-open hitch (`1,330 ms -> < 16 ms`; lane T1-WIRE).
    pub(super) fn step_inventory_prewarm_slice(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        viewport_size: (u32, u32),
    ) {
        // Slice A: Construct `InventoryThumbLayer` (compiles ONE shared `Arc<SkinnedSharedPipelines>`).
        if self.inventory_thumbs.is_none() {
            self.inventory_thumbs = Some(InventoryThumbLayer::new(device, format, self.cooked.clone()));
            return;
        }

        // Slice B: Once off-thread `PreparedMayaAssets` arrives, upload onto GPU with shared pipelines (~3.8 ms).
        if let Some(rx) = self.prewarm_maya_rx.as_ref() {
            match rx.try_recv() {
                Ok(res) => {
                    self.prewarm_maya_rx = None;
                    if let Ok(prepared) = res
                        && self.inventory_maya.as_ref().is_none_or(|m| !m.is_initialized())
                    {
                        let shared = self
                            .inventory_thumbs
                            .as_ref()
                            .map(InventoryThumbLayer::shared_skinned_pipelines);
                        let maya = self.inventory_maya.get_or_insert_with(|| {
                            InventoryMayaStage::new(self.cooked.clone(), format)
                                .with_config(self.maya_stage_config)
                        });
                        maya.install_prepared(device, queue, shared, prepared);
                    }
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.prewarm_maya_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        // Slice C: Once off-thread `PrewarmedStartupContext` arrives, seed base gear meshes + `Startup.upk`.
        if let Some(rx) = self.prewarm_startup_rx.as_ref() {
            match rx.try_recv() {
                Ok(res) => {
                    self.prewarm_startup_rx = None;
                    if let Ok(ctx) = res
                        && let Some(thumbs) = self.inventory_thumbs.as_mut()
                    {
                        thumbs.install_prewarmed_startup(ctx);
                    }
                    return;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.prewarm_startup_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        // Slices D..K: Incrementally load & boot `StatusMenu.swf` at 2 ticks/frame until booted.
        if let Some(ui) = self.ui.as_mut()
            && ui.has_bl2_inventory()
            && !ui.is_bl2_inventory_ready()
            && !ui.is_inventory_boot_failed()
        {
            let _ = ui.prewarm_inventory_step(viewport_size, 2);
            return;
        }

        // Slice K+: Once `StatusMenu.swf` is booted, warm `owRows` + `ItemCard` glyphs + Vulkan texture once
        // (skipped if the player already opened Inventory early so stale startup state is never re-synced).
        if !self.prewarm_ui_synced
            && !self.recorded_first_open
            && let (Some(ui), Some(view)) = (self.ui.as_mut(), self.prewarm_inventory_view.as_ref())
            && ui.is_bl2_inventory_ready()
        {
            if ui.prewarm_inventory_sync_step(device, view) {
                self.prewarm_ui_synced = true;
            }
            return;
        }

        // Slices L..L+3: Prime 1 equipped weapon thumbnail per idle frame directly from `self.weapons`.
        let max_slots = self.prewarm_loadout_slots.len().min(MAX_LOADOUT_SLOTS);
        while self.prewarm_primed_weapons < max_slots {
            let idx = self.prewarm_primed_weapons;
            self.prewarm_primed_weapons += 1;
            if let (Some(thumbs), Some(weapons)) = (self.inventory_thumbs.as_mut(), self.weapons.as_ref())
                && let Some(visual) = weapons.slot(idx)
                && let Some(slot) = self.prewarm_loadout_slots.get(idx)
                && thumbs
                    .prime_from_visual_slot(device, queue, (idx + 1) as u64, slot, visual)
                    .is_ok_and(|inserted| inserted)
            {
                return;
            }
        }

        // Mark pre-warm complete only once both background receivers have drained and all slices finished.
        let ui_ready = self.ui.as_ref().is_none_or(|u| {
            !u.has_bl2_inventory() || u.is_inventory_prewarmed() || u.is_inventory_boot_failed()
        });
        let ui_sync_ready = self.prewarm_inventory_view.is_none()
            || self.prewarm_ui_synced
            || self.ui.as_ref().is_none_or(|u| !u.has_bl2_inventory() || u.is_inventory_boot_failed());
        if self.prewarm_maya_rx.is_none()
            && self.prewarm_startup_rx.is_none()
            && ui_ready
            && ui_sync_ready
            && self.prewarm_primed_weapons >= max_slots
        {
            self.inventory_prewarm_done = true;
            self.report.borrow_mut().inventory_prewarm_done_frame = Some(self.presented);
        }
    }

    pub(super) fn shoot(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, path: &PathBuf) -> Result<PathBuf, String> {
        let (view, size) = (self.view.ok_or("no view yet")?, self.size.ok_or("no frame yet")?);
        let active_fov_deg = self
            .title_card_fov_deg
            .filter(|f| f.is_finite())
            .map(|f| f.clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG))
            .unwrap_or_else(|| {
                self.effective_fov_deg
                    .filter(|f| f.is_finite())
                    .map_or(self.fov_deg, |f| f64::from(f).clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG))
            });
        let vp = view_projection_fov_render(&view, size.0, size.1, NEAR, active_fov_deg)
            .ok_or("the view's matrices are not finite")?;
        let _ = self.sync_frame_dynamic_lights(queue, view.eye);
        let _ = self.sync_camera_post_process(view.eye);
        if let Some(ambient) = self.ambient_vfx.as_mut() {
            ambient.set_screen_splat_viewport_aspect(size.0 as f32 / size.1.max(1) as f32);
        }
        let active_world_discovery = self.active_world_discovery();
        let scene_fmt = self
            .renderer
            .as_ref()
            .ok_or("the scene is not attached")?
            .scene_color_format();
        {
            let renderer = self.renderer.as_mut().ok_or("the scene is not attached")?;
            if !self.pending_door_updates.is_empty() {
                for u in self.pending_door_updates.drain(..) {
                    renderer.update_placement_transform(queue, &u.key, u.world_matrix);
                }
            }
            if !self.pending_loot_updates.is_empty() {
                for u in self.pending_loot_updates.drain(..) {
                    renderer.update_placement_transform(queue, &u.key, u.world_matrix);
                }
            }
            if self.pending_visibility_reset {
                renderer.reset_actor_visibility();
                self.pending_visibility_reset = false;
            }
            if !self.pending_visibility_overrides.is_empty() {
                for (path, visible) in self.pending_visibility_overrides.drain(..) {
                    let _ = resolve_and_apply_actor_visibility(
                        renderer,
                        self.dynamic_actors_scene.as_ref(),
                        &path,
                        visible,
                    );
                }
            }
        }
        self.poll_and_sync_loadout_visuals(device, queue, scene_fmt);
        let lighting = apply_biome_atmosphere_to_lighting(self.lighting, self.biome_atmosphere);
        let feel_offset = self.feel_offset;
        let combat_viewmodel_pose = self.combat_viewmodel_pose;
        let has_3d_viewmodel =
            self.arms.is_some() || self.weapons.as_ref().is_some_and(|w| w.slot_count() > 0);
        let (resolved_scope_overlay, resolved_scope_hide_vm) = self.resolve_scoped_ads_handoff();
        let boss_intro_active_for_shot = self.boss_intro_card.is_some();
        let renderer = self.renderer.as_mut().ok_or("the scene is not attached")?;
        let maya_elapsed_secs = self.vfx_sim_time.as_secs_f32();
        let maya_stage_config = self.maya_stage_config;
        let live_viewmodel_hfov_deg = self.live_viewmodel_hfov_deg;
        let mission_tracker_unlocked =
            mission_tracker_unlocked_for_hud(self.hud_booted, self.hud_bootup);
        let (
            arms,
            weapons,
            vfx_renderer,
            vfx_state,
            ambient_vfx,
            pawns,
            ui,
            hud,
            loadout_hud,
            inventory_ui,
            cooked,
            inventory_thumbs,
            inventory_maya,
            weapon_builder,
            thumb_weapon_builder,
            gear_builder,
            angel_vog_pass,
            angel_vog_state,
        ) = (
            &mut self.arms,
            &mut self.weapons,
            &mut self.vfx_renderer,
            &self.vfx_state,
            self.ambient_vfx.as_ref(),
            &mut self.pawns,
            &mut self.ui,
            self.hud.as_ref(),
            self.loadout_hud.as_ref(),
            self.inventory_ui.as_deref(),
            &self.cooked,
            &mut self.inventory_thumbs,
            &mut self.inventory_maya,
            &mut self.weapon_builder,
            &mut self.thumb_weapon_builder,
            &mut self.gear_builder,
            &mut self.angel_vog_pass,
            &self.angel_vog_state,
        );
        let has_ui = ui.as_ref().is_some_and(WindowedUiLayer::has_active_movies);
        let has_hud_ui = ui.as_ref().is_some_and(WindowedUiLayer::has_active_hud_movies);
        let wants_inv_3d = ui.as_ref().map_or(
            self.active_status_tab.is_inventory(),
            WindowedUiLayer::wants_inventory_3d_overlay,
        );
        let bl2_state = ui
            .as_ref()
            .is_some_and(WindowedUiLayer::has_bl2_hud)
            .then(|| {
                let mut st = build_bl2_hud_state_from_snapshot(
                    hud,
                    loadout_hud,
                    self.mission_tracker.as_ref(),
                    self.down_phase,
                    self.ffyl_remaining_ratio,
                    self.second_wind_active,
                    self.status_toast.as_deref(),
                    self.injured_tip.as_deref(),
                    self.interact_prompt.as_deref(),
                )
                .with_vehicle(resolve_live_vehicle_hud_state(
                    self.bridged_vehicle_hud.as_ref(),
                    self.driving_vehicle_hud.as_ref(),
                ));
                if let Some((cur, max)) = self.grenade_counts {
                    st.grenades = cur.min(max);
                    st.grenades_max = max;
                }
                st.level_up_count = self.level_up_count;
                // Decouple crosshair/ammo HUD from 3D weapon mesh readiness: authoritative
                // equipped state comes from `loadout_hud` / `pending_active_slot`, not GPU meshes.
                if loadout_hud.is_none() && self.pending_active_slot.is_none() {
                    st.weapon_out = false;
                }
                let boss_card_active = self.boss_intro_card.is_some();
                let (live_echo, live_subtitle, live_subtitle_dur) = if boss_card_active {
                    (None, None, None)
                } else {
                    resolve_live_echo_and_subtitle(
                        self.audio.is_some(),
                        self.audio_saw_story_dialog,
                        self.audio.as_ref().and_then(|a| a.engine().active_dialog()),
                        self.audio.as_ref().is_some_and(|a| {
                            a.engine().has_pending_dialog_audio()
                                || a.engine().dialog_queue().pending_count() > 0
                        }),
                        self.echo_caller.as_ref(),
                        self.dialog_subtitle
                            .as_ref()
                            .map(|sub| (sub.speaker.clone(), sub.line.clone())),
                    )
                };
                st.hud_booted = self.hud_booted;
                st.boss_intro_card = self.boss_intro_card.clone();
                st.world_discovery = (!boss_card_active).then(|| active_world_discovery.clone()).flatten();
                st.echo_caller = live_echo;
                st.mission_fanfare = (!boss_card_active).then(|| self.mission_fanfare.clone()).flatten();
                st.hud_bootup = (!boss_card_active).then_some(self.hud_bootup).flatten();
                st.world_waypoint = (!boss_card_active).then_some(self.world_waypoint).flatten();
                st.dialog_subtitle = live_subtitle;
                st.dialog_subtitle_duration_sec = live_subtitle_dur;
                if !boss_card_active && !self.xp_popups.is_empty() {
                    st.xp_popups = self
                        .xp_popups
                        .iter()
                        .take(crate::hud_movie::HUD_MAX_XP_POPUPS)
                        .map(|p| {
                            let max_age = if p.max_age_s.is_finite() && p.max_age_s > 1e-4 {
                                p.max_age_s
                            } else {
                                1.6
                            };
                            let age = if p.age_s.is_finite() { p.age_s } else { 0.0 };
                            (p.xp_amount, (age / max_age).clamp(0.0, 1.0))
                        })
                        .collect();
                }
                if ui
                    .as_ref()
                    .is_some_and(WindowedUiLayer::is_bl2_minimap_ready)
                    && let Some(ref mm) = self.minimap
                    && mm.visible
                {
                    st.show_minimap = true;
                    st.minimap = Some(hud_minimap_state_from_overlay(mm));
                }
                st
            });
        let vendor_ui = self.vendor_ui.as_ref();
        let front_end_menu = self.front_end_menu.as_ref();
        let pause_menu = self.pause_menu.as_ref();
        let fast_travel_menu = self.fast_travel_menu.as_ref();
        let vendor_details = self.vendor_details.clone();
        let vendor_thumb_payload = self.vendor_thumb_payload.as_ref();
        let rerez_visual = self.rerez_visual;
        let menu_podium_avatar = self.menu_podium_avatar;
        let active_podium_class = self.active_podium_class;
        let scope_overlay = resolved_scope_overlay;
        let scope_family = self
            .loadout_hud
            .as_ref()
            .map(|h| h.weapon_family)
            .or_else(|| weapons.as_ref().map(LoadoutVisuals::active_family))
            .unwrap_or(WeaponFamily::Pistol);
        let scope_mfr = self
            .loadout_hud
            .as_ref()
            .map(|h| h.manufacturer.clone());
        let rerez_maya = &mut self.rerez_maya;
        let podium_maya = &mut self.podium_maya;
        if let Some(handle) = self.story_cast_handle.as_mut() {
            if let Some(cast) = handle.try_take() {
                self.story_actors.ingest_loaded_cast(cast);
                self.story_cast_handle = None;
                for (archetype, controls) in &self.pending_archetype_look_at_controls {
                    let _ = self
                        .story_actors
                        .set_archetype_look_at_controls(*archetype, controls.clone());
                }
                self.last_story_cast_archetype_count = self.story_actors.loaded_archetype_count();
            } else if !handle.is_pending() {
                self.story_cast_handle = None;
            }
        }
        if let Some(handle) = self.loot_container_meshes_handle.as_mut() {
            if let Some(loaded) = handle.try_take() {
                self.loot_container_meshes.ingest_loaded(loaded);
                self.loot_container_meshes_handle = None;
            } else if !handle.is_pending() {
                self.loot_container_meshes_handle = None;
            }
        }
        if let Some(handle) = self.static_pickup_catalog_handle.as_mut() {
            if let Some(catalog) = handle.try_take() {
                let _ = self.world_pickups.ingest_prewarmed_catalog(catalog);
                self.static_pickup_catalog_handle = None;
            } else if !handle.is_pending() {
                self.static_pickup_catalog_handle = None;
            }
        }
        let story_actors = &mut self.story_actors;
        let pending_story_actors = &self.pending_story_actors;
        let loot_container_meshes = &mut self.loot_container_meshes;
        let pending_loot_container_updates = &self.pending_loot_container_updates;
        let world_pickups = &mut self.world_pickups;
        let pending_loot_pickups_3d = &self.pending_loot_pickups_3d;
        let opening_fade_from_white_alpha = self.opening_fade_from_white_alpha;
        let kismet_camera_fade = self.kismet_camera_fade.clone();
        let matinee_fade_alpha = self
            .matinee_director_camera
            .as_ref()
            .and_then(|c| c.fade_alpha)
            .or(self.live_matinee_fade_alpha);
        let bsp_renderer = &mut self.bsp_renderer;
        let active_respawn_notice = self.active_respawn_notice.as_ref();
        let in_respawn_cinematic = self.down_phase == DownPhase::Respawning
            || rerez_visual.is_some()
            || self.down_post_process.new_u_tunnel_alpha > 0.05;
        let mut bl2_hud_ready = false;
        let mut bl2_inv_ready = false;
        let mut bl2_vendor_ready = false;
        let mut bl2_front_end_ready = false;
        let mut bl2_pause_ready = false;
        let mut bl2_fast_travel_ready = false;
        let mut bl2_scope_ready = false;
        let has_vfx = vfx_renderer.is_some()
            && (!vfx_state.is_empty() || ambient_vfx.is_some_and(|a| !a.is_empty()));
        let shot_transition_t = if inventory_ui.is_some() && self.inv_presentation.transition_t() <= 0.001 {
            1.0
        } else {
            self.inv_presentation.transition_t()
        };
        let backdrop = if let Some(inv_view) = inventory_ui {
            inventory_backdrop_for_tab(Some(inv_view), wants_inv_3d).with_transition(shot_transition_t)
        } else if front_end_menu.is_some() {
            if is_front_end_menu_map(&self.map_name) {
                // Live 3D Menumap home screen renders at natural Pandora daylight without the
                // 0.58x world_gain / 0.28 desaturation / 0.44 vignette dimming backdrop.
                InventoryBackdropParams::disabled()
            } else {
                front_end_menu_backdrop()
            }
        } else if pause_menu.is_some() {
            pause_menu_backdrop()
        } else if vendor_ui.is_some() || fast_travel_menu.is_some() {
            InventoryBackdropParams::inventory()
        } else {
            self.inv_presentation.backdrop_for_tab(None, true)
        };
        let hide_viewmodel = resolved_scope_hide_vm
            || self.boss_intro_card.is_some()
            || self.matinee_director_camera.is_some()
            || front_end_menu.is_some()
            || inventory_ui.is_some()
            || vendor_ui.is_some()
            || pause_menu.is_some()
            || fast_travel_menu.is_some()
            || in_respawn_cinematic
            || matches!(self.down_phase, DownPhase::BleedingOut | DownPhase::Respawning);
        let shot_sway_yaw = self.inv_presentation.sway_yaw_deg();
        let shot_sway_pitch = self.inv_presentation.sway_pitch_deg();
        renderer
            .post_process_mut()
            .set_down_post_process(self.down_post_process);
        let mut rgba = match self.format {
            Some(format)
                if arms.is_some()
                    || weapons.is_some()
                    || pawns.is_some()
                    || has_vfx
                    || has_ui
                    || front_end_menu.is_some()
                    || inventory_ui.is_some()
                    || vendor_ui.is_some()
                    || pause_menu.is_some()
                    || fast_travel_menu.is_some()
                    || rerez_visual.is_some()
                    || menu_podium_avatar.is_some()
                    || !pending_story_actors.is_empty()
                    || !pending_loot_container_updates.is_empty()
                    || !pending_loot_pickups_3d.is_empty()
                    || angel_vog_state.is_visible()
                    || bsp_renderer.is_some() =>
            {
                let prewarmed_startup = inventory_thumbs
                    .as_ref()
                    .and_then(|t| t.prewarmed_startup_package().cloned());
                crate::anim::arms::capture_with(device, queue, format, size, &mut |encoder, target| {
                    draw_world(
                        device,
                        queue,
                        encoder,
                        target,
                        size,
                        &vp,
                        &view,
                        &lighting,
                        feel_offset,
                        combat_viewmodel_pose,
                        backdrop,
                        hide_viewmodel,
                        live_viewmodel_hfov_deg,
                        self.active_wake_elapsed,
                        renderer,
                        bsp_renderer,
                        arms,
                        weapons,
                        vfx_renderer,
                        vfx_state,
                        ambient_vfx,
                        pawns,
                        rerez_maya,
                        podium_maya,
                        story_actors,
                        pending_story_actors,
                        loot_container_meshes,
                        pending_loot_container_updates,
                        world_pickups,
                        pending_loot_pickups_3d,
                        &mut self.world_skeletal_props,
                        &mut self.dynamic_3d_props,
                        &self.pending_thrown_rocks,
                        self.claptrap_eye_pickup_pose,
                        maya_elapsed_secs,
                        gear_builder.as_mut(),
                        weapon_builder.as_mut(),
                        prewarmed_startup.as_deref(),
                        rerez_visual,
                        menu_podium_avatar,
                        active_podium_class,
                        cooked.as_deref(),
                    )?;
                    // Real BL2 `Part_VoG_Echo` screen-space Angel/Lilith hologram pass right after
                    // postprocess/3D scene and right before HUD/UI overlays (Wave 5 P5-01 / P5-19).
                    if front_end_menu.is_none()
                        && !in_respawn_cinematic
                        && !boss_intro_active_for_shot
                        && let Some(vog_pass) = angel_vog_pass.as_mut()
                    {
                        let _ = vog_pass.encode(
                            device,
                            queue,
                            encoder,
                            target,
                            size,
                            angel_vog_state,
                        );
                    }
                    if wants_inv_3d && let Some(inv_view) = inventory_ui {
                        if inv_view.inspect_open {
                            render_inspect_weapon_layer(
                                device,
                                queue,
                                encoder,
                                target,
                                format,
                                size,
                                inv_view,
                                cooked,
                                inventory_thumbs,
                                weapons.as_ref(),
                                weapon_builder.as_deref_mut(),
                                gear_builder.as_deref_mut(),
                            );
                        } else if !inv_view.compare_active && inv_view.pending_swap_label.is_none() {
                            let maya = inventory_maya.get_or_insert_with(|| {
                                InventoryMayaStage::new(cooked.clone(), format)
                                    .with_config(maya_stage_config)
                            });
                            *maya.config_mut() = maya_stage_config;
                            if !maya.is_initialized() {
                                let shared = inventory_thumbs
                                    .as_ref()
                                    .map(InventoryThumbLayer::shared_skinned_pipelines);
                                maya.ensure_loaded_with_pipelines(device, queue, shared);
                            }
                            maya.encode_into_with_lighting(
                                device,
                                queue,
                                encoder,
                                target,
                                size.0,
                                size.1,
                                maya_elapsed_secs,
                                true,
                                Some(&lighting),
                            );
                        }
                    } else if (vendor_ui.is_some() || fast_travel_menu.is_some()) && pause_menu.is_none() {
                        let profile_cfg = profile_maya_stage_config();
                        let maya = inventory_maya.get_or_insert_with(|| {
                            InventoryMayaStage::new(cooked.clone(), format)
                                .with_config(profile_cfg)
                        });
                        *maya.config_mut() = profile_cfg;
                        if !maya.is_initialized() {
                            let shared = inventory_thumbs
                                .as_ref()
                                .map(InventoryThumbLayer::shared_skinned_pipelines);
                            maya.ensure_loaded_with_pipelines(device, queue, shared);
                        }
                        maya.encode_into_with_lighting(
                            device,
                            queue,
                            encoder,
                            target,
                            size.0,
                            size.1,
                            maya_elapsed_secs,
                            true,
                            Some(&lighting),
                        );
                    }
                    if let Some(ui_layer) = ui.as_mut() {
                        ui_layer.set_mission_tracker_unlocked(mission_tracker_unlocked);
                        if let Some(effective) = self.adapter_device_type {
                            ui_layer.set_integrated_gpu(is_integrated_or_cpu_device(effective));
                        }
                        if let Some(fe_state) = front_end_menu {
                            bl2_front_end_ready = ui_layer.encode_front_end(
                                device,
                                queue,
                                encoder,
                                target,
                                size,
                                fe_state,
                            )?;
                        } else if let Some(pause_state) = pause_menu {
                            bl2_pause_ready = ui_layer.encode_pause_or_options(
                                device,
                                queue,
                                encoder,
                                target,
                                size,
                                pause_state,
                                self.pause_options_open,
                                self.pause_options_menu.as_ref(),
                            )?;
                        } else if let Some(ft_state) = fast_travel_menu {
                            bl2_fast_travel_ready = ui_layer.encode_fast_travel(
                                device,
                                queue,
                                encoder,
                                target,
                                size,
                                ft_state,
                            )?;
                        } else if let Some(v_view) = vendor_ui {
                            let tab_override = vendor_thumb_payload.and_then(|p| p.tab_override);
                            ui_layer.set_vendor_details(vendor_details.clone());
                            if tab_override.is_some() && ui_layer.bl2_vendor_driver().is_none() {
                                let _ = ui_layer.render_vendor(device, queue, size, v_view);
                            }
                            ui_layer.set_vendor_tab_override(tab_override);
                            bl2_vendor_ready = ui_layer.encode_vendor(
                                device,
                                queue,
                                encoder,
                                target,
                                size,
                                v_view,
                            )?;
                        } else if !in_respawn_cinematic {
                            if inventory_ui.is_none()
                                && let Some(ref scope) = scope_overlay
                                && scope.alpha > 0.01
                            {
                                bl2_scope_ready = ui_layer.encode_scope(
                                    device,
                                    encoder,
                                    target,
                                    size,
                                    scope,
                                    scope_family,
                                    scope_mfr.as_deref(),
                                )?;
                            }
                            if inventory_ui.is_some() {
                                ui_layer.set_inventory_presentation(
                                    shot_sway_yaw,
                                    shot_sway_pitch,
                                    shot_transition_t,
                                );
                            }
                            if let Some(ui_snap) = ui_layer.encode_with_bl2_ui(
                                device,
                                encoder,
                                target,
                                size,
                                0.0,
                                hud,
                                bl2_state.as_ref(),
                                inventory_ui,
                            )? {
                                bl2_hud_ready = !ui_snap.movies.is_empty()
                                    && ui_snap.backend_wgpu
                                    && ui_layer.is_bl2_hud_ready();
                                bl2_inv_ready = !ui_snap.movies.is_empty()
                                    && ui_snap.backend_wgpu
                                    && (ui_layer.is_bl2_inventory_ready()
                                        || ui_layer.is_active_native_non_inventory_ready());
                            }
                            if inventory_ui.is_none() && shot_transition_t > 0.001 {
                                ui_layer.encode_inventory_closing_fade(
                                    encoder,
                                    target,
                                    size.0,
                                    size.1,
                                    shot_transition_t,
                                );
                            }
                        }
                    }
                    if bl2_vendor_ready
                        && vendor_ui.is_some()
                        && let Some(payload) = vendor_thumb_payload
                        && let Some(v_layout) = ui.as_ref().and_then(WindowedUiLayer::vendor_visual_layout)
                    {
                        encode_vendor_3d_thumbs(
                            device,
                            queue,
                            encoder,
                            target,
                            format,
                            size,
                            v_layout,
                            payload,
                            cooked,
                            inventory_thumbs,
                            thumb_weapon_builder
                                .as_deref_mut()
                                .or_else(|| weapon_builder.as_deref_mut()),
                            gear_builder.as_deref_mut(),
                        );
                    }
                    if wants_inv_3d
                        && bl2_inv_ready
                        && let Some(inv_view) = inventory_ui
                        && !inv_view.inspect_open
                        && let Some(layout) = ui.as_ref().and_then(WindowedUiLayer::inventory_visual_layout)
                    {
                        let active_tilt = ui.as_ref().and_then(WindowedUiLayer::active_inventory_tilt);
                        let thumbs = inventory_thumbs
                            .get_or_insert_with(|| InventoryThumbLayer::new(device, format, cooked.clone()));
                        prime_equipped_weapon_thumbs(device, queue, thumbs, inv_view, weapons.as_ref());
                        thumbs.encode_with_tilt(
                            device,
                            queue,
                            encoder,
                            target,
                            format,
                            size,
                            inv_view,
                            layout,
                            active_tilt,
                            DEFAULT_MAX_THUMBS_PER_FRAME,
                            thumb_weapon_builder
                                .as_deref_mut()
                                .or_else(|| weapon_builder.as_deref_mut()),
                            gear_builder.as_deref_mut(),
                        );
                    }
                    Ok(())
                })?
            }
            _ => renderer.capture(device, queue, size, &vp, view.eye)?,
        };
        // The capture draws the scene (with pawns, VFX, arms, 3D weapon, and Ruffle UI): paint fallback overlays
        // only where the corresponding native Scaleform movie is not active.
        let mut rects = if let Some(fe_state) = self.front_end_menu.as_ref() {
            if bl2_front_end_ready {
                Vec::new()
            } else {
                let heading = fe_state.header_title();
                crate::overlay::rects_interact_prompt(size.0, size.1, heading)
            }
        } else if let Some(pause_state) = self.pause_menu.as_ref() {
            if bl2_pause_ready {
                Vec::new()
            } else {
                crate::overlay::rects_pause_menu_overlay(size.0, size.1, pause_state)
            }
        } else if fast_travel_menu.is_some() {
            if bl2_fast_travel_ready {
                Vec::new()
            } else {
                crate::overlay::rects_interact_prompt(size.0, size.1, "FAST TRAVEL")
            }
        } else if let Some(inv_view) = self.inventory_ui.as_deref() {
            crate::overlay::rects_inventory_overlay(size.0, size.1, inv_view, bl2_inv_ready)
        } else if let Some(vendor_view) = self.vendor_ui.as_ref() {
            if bl2_vendor_ready {
                Vec::new()
            } else {
                crate::overlay::rects_vendor_overlay(size.0, size.1, vendor_view)
            }
        } else if in_respawn_cinematic {
            Vec::new()
        } else {
            let mut r = crate::overlay::rects_first_person_gated(
                size.0,
                size.1,
                self.shot.as_ref(),
                self.hud.as_ref(),
                self.loadout_hud.as_ref(),
                has_3d_viewmodel,
                !has_hud_ui,
                !bl2_hud_ready,
                &vp,
            );
            if self.hide_hip_crosshair {
                strip_center_hip_crosshair_rects(&mut r, size.0, size.1);
            }
            if !bl2_hud_ready && !self.has_native_hud_movie() && !self.enemy_health_bars.is_empty() {
                r.extend(crate::overlay::rects_enemy_health_bars(
                    size.0,
                    size.1,
                    &vp,
                    &self.enemy_health_bars,
                ));
            }
            if !self.floating_damage.is_empty() {
                r.extend(crate::overlay::rects_floating_damage_numbers(
                    size.0,
                    size.1,
                    &vp,
                    &self.floating_damage,
                ));
            }
            let boss_card_active = self.boss_intro_card.is_some();
            let mut subtitle_top_y: Option<f32> = None;
            let live_audio_sub_active = self
                .audio
                .as_ref()
                .and_then(|a| a.engine().active_dialog())
                .is_some_and(|line| !line.subtitle_text.trim().is_empty());
            let live_audio_pending = self.audio.as_ref().is_some_and(|a| {
                a.engine().has_pending_dialog_audio()
                    || a.engine().dialog_queue().pending_count() > 0
            });
            let subtitle_active = if self.audio.is_some() {
                if live_audio_sub_active {
                    true
                } else if live_audio_pending || self.audio_saw_story_dialog {
                    false
                } else {
                    self.dialog_subtitle
                        .as_ref()
                        .is_some_and(|s| !s.line.trim().is_empty() && s.remaining_sec > 0.0)
                }
            } else {
                self.dialog_subtitle
                    .as_ref()
                    .is_some_and(|s| !s.line.trim().is_empty() && s.remaining_sec > 0.0)
            };
            if !boss_card_active && subtitle_active && bl2_hud_ready {
                // Single calibrated subtitle path inside `hud_movie.rs` (`$WillowBody`); reserve
                // its exported ceiling so `+XP` / level-up banners clear wide subtitles.
                subtitle_top_y = Some(
                    size.1 as f32
                        * (crate::hud_movie::SUBTITLE_MIN_TOP_Y as f32
                            / crate::hud_movie::HUD_STAGE_HEIGHT as f32),
                );
            }
            let mut wd3 = OverlayRenderer::new();
            if !bl2_scope_ready
                && let Some(ref scope) = resolved_scope_overlay
            {
                wd3.push_scope_overlay(size, scope);
            }
            let bl2_minimap_ready = self
                .ui
                .as_ref()
                .is_some_and(WindowedUiLayer::is_bl2_minimap_ready);
            if !bl2_minimap_ready
                && let Some(ref mm) = self.minimap
            {
                wd3.push_minimap(size, mm);
            }
            if !bl2_hud_ready
                && !boss_card_active
                && let Some(ref hm) = self.hitmarker
            {
                wd3.push_hitmarker(size, hm);
            }
            if !bl2_hud_ready && !boss_card_active && !self.directional_damage.is_empty() {
                wd3.push_directional_damage(size, &self.directional_damage);
            }
            let suppress_fallback_xp =
                bl2_hud_ready || self.ui.as_ref().is_some_and(WindowedUiLayer::has_bl2_hud);
            if !suppress_fallback_xp
                && !boss_card_active
                && (!self.xp_popups.is_empty() || self.level_up_banner.is_some())
            {
                let xp_above_y = xp_banner_clearance_top_y(
                    size.1,
                    subtitle_top_y,
                    self.hud_bootup.is_some_and(|b| b.active),
                );
                wd3.push_xp_and_level_up_above(
                    size,
                    &self.xp_popups,
                    self.level_up_banner.as_ref(),
                    xp_above_y,
                );
            }
            if !bl2_hud_ready
                && let Some(ref card) = self.boss_intro_card
            {
                wd3.push_boss_intro_card(size, card);
            }
            r.extend(wd3.into_rects());
            if !bl2_hud_ready
                && let Some(prompt) = self.interact_prompt.as_deref()
            {
                r.extend(crate::overlay::rects_interact_prompt(size.0, size.1, prompt));
            }
            append_down_and_toast_overlay_rects(
                &mut r,
                size.0,
                size.1,
                self.down_phase,
                self.ffyl_remaining_ratio,
                self.second_wind_active,
                self.status_toast.as_deref(),
                bl2_hud_ready,
            );
            if !bl2_hud_ready
                && let Some((notice, _)) = active_respawn_notice
            {
                r.extend(crate::overlay::rects_reconstruction_notice_overlay(
                    size.0,
                    size.1,
                    &notice.title,
                    &notice.body,
                    notice.fee,
                    notice.remaining_cash,
                    bl2_hud_ready,
                ));
            }
            r
        };
        append_kismet_or_opening_fade_rect(
            &mut rects,
            size,
            kismet_camera_fade.as_ref(),
            opening_fade_from_white_alpha,
        );
        append_matinee_director_fade_rect(&mut rects, size, matinee_fade_alpha);
        if !rects.is_empty() {
            crate::overlay::paint(&mut rgba, size.0, size.1, &rects);
        }
        let png = ow_assets::png::encode(size.0, size.1, &rgba).map_err(|e| e.to_string())?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(path, png).map_err(|e| e.to_string())?;
        Ok(path.clone())
    }
}

/// Appends down-state fallback banners and non-redundant status toasts for interactive `--play`
/// (shared by live draw and PNG capture; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**
/// host presentation gating).
///
/// When native Scaleform `HUDMovie` (`bl2_hud_ready`) is active, `p1.dying1` renders BL2's authentic
/// Fight For Your Life skull + bleed-out bar across `Downed | BleedingOut`, `p1.secondwind` renders
/// BL2's animated Second Wind banner, and real BL2 (`docs/verification/NATIVE_HUD_RING_AND_NOTIFICATIONS.md`)
/// has **no** top-center host status-toast bar (mission/discovery/ECHO notifications use native
/// Scaleform clips). We therefore restrict the fallback overlay banner to `DownPhase::Respawning`
/// ("NEW-U RECONSTRUCTION...", where `p1.dying1` is `"off"`) and suppress `rects_status_toast`
/// completely while `bl2_hud_ready == true`, keeping toasts strictly as a `!bl2_hud_ready` fallback.
pub(super) fn append_down_and_toast_overlay_rects(
    rects: &mut Vec<crate::overlay::Rect>,
    width: u32,
    height: u32,
    down_phase: DownPhase,
    ffyl_remaining_ratio: Option<f32>,
    second_wind_active: bool,
    status_toast: Option<&str>,
    bl2_hud_ready: bool,
) {
    let draw_down_fallback = if bl2_hud_ready {
        down_phase == DownPhase::Respawning
    } else {
        down_phase != DownPhase::Alive || second_wind_active
    };
    if draw_down_fallback {
        rects.extend(crate::overlay::rects_down_state_overlay(
            width,
            height,
            down_phase,
            ffyl_remaining_ratio,
            second_wind_active,
        ));
    }
    if !bl2_hud_ready
        && let Some(toast) = status_toast.map(str::trim).filter(|s| !s.is_empty())
    {
        // Always suppress the plain `"SECOND WIND!"` toast box (the dedicated Second Wind banner
        // owns it and outlasts/precedes the 3.5 s toast timer without a stray 1 s pop-in).
        let is_redundant_down_toast = toast.eq_ignore_ascii_case("SECOND WIND!")
            || (matches!(down_phase, DownPhase::Downed | DownPhase::BleedingOut)
                && toast.eq_ignore_ascii_case("FIGHT FOR YOUR LIFE!"))
            || (matches!(down_phase, DownPhase::BleedingOut | DownPhase::Respawning)
                && toast.eq_ignore_ascii_case("NEW-U RECONSTRUCTION..."));
        if !is_redundant_down_toast {
            rects.extend(crate::overlay::rects_status_toast(width, height, toast));
        }
    }
}

/// Maps a [`crate::projectiles::ProjectileVisualStyle`] onto [`crate::vfx::ProjectileVfxKind`]
/// so Torgue gyrojets, rockets, thrown Tediore guns, E-Tech/elemental plasma, and standard tracers
/// all route through `W6-12`'s unified visible projectile FX pipeline (**UNVERIFIED**).
const fn projectile_visual_style_to_vfx_kind(
    style: crate::projectiles::ProjectileVisualStyle,
) -> crate::vfx::ProjectileVfxKind {
    use crate::projectiles::ProjectileVisualStyle;
    use crate::vfx::ProjectileVfxKind;
    match style {
        ProjectileVisualStyle::TorgueGyrojet => ProjectileVfxKind::TorgueGyrojet,
        ProjectileVisualStyle::Rocket => ProjectileVfxKind::Rocket,
        ProjectileVisualStyle::TedioreThrow => ProjectileVfxKind::TedioreThrow,
        ProjectileVisualStyle::ElementalPlasma => ProjectileVfxKind::EtechPlasma,
        ProjectileVisualStyle::BulletTracer => ProjectileVfxKind::BulletTracer,
    }
}

/// Feeds live [`ProjectileWorld`] render samples (Torgue gyrojets, rockets, spinning Tediore
/// throws, elemental plasma, and normal bullets) and [`ExplosionVfxEvent`] detonations into
/// [`VfxState`]'s `W6-12` visible 3D projectile trail & explosion VFX pipeline (zero overhead
/// when empty; clean-room host visual approximation, **UNVERIFIED**).
pub fn render_projectile_visual_frame(vfx: &mut VfxState, frame: &ProjectileVisualFrame) {
    render_projectile_visual_frame_with_surface(
        vfx,
        frame,
        crate::vfx::ImpactSurfaceKind::Metal,
        crate::vfx::ImpactDecalKind::BulletHole,
    );
}

/// Surface-aware variant of [`render_projectile_visual_frame`] that classifies impact particles
/// and decals from `impact_surface` / `impact_decal`, suppresses elemental sparks for
/// [`DamageElement::Normal`] impacts (preventing orange sparks inside snow puffs), and emits
/// clean dust trail puffs for 3D tumbling boulders (rendered as solid 3D meshes by
/// [`Dynamic3dPropRenderer`]; **UNVERIFIED**).
pub fn render_projectile_visual_frame_with_surface(
    vfx: &mut VfxState,
    frame: &ProjectileVisualFrame,
    impact_surface: crate::vfx::ImpactSurfaceKind,
    impact_decal: crate::vfx::ImpactDecalKind,
) {
    if frame.is_empty() {
        return;
    }
    for sample in &frame.samples {
        if sample.kind == crate::projectiles::ProjectileKind::ThrownRock {
            continue;
        }
        let pos = [sample.pos[0] as f32, sample.pos[1] as f32, sample.pos[2] as f32];
        let prev_pos = [
            sample.prev_pos[0] as f32,
            sample.prev_pos[1] as f32,
            sample.prev_pos[2] as f32,
        ];
        if !pos.iter().all(|c| c.is_finite()) || !prev_pos.iter().all(|c| c.is_finite()) {
            continue;
        }
        let vel_dir = [sample.vel[0] as f32, sample.vel[1] as f32, sample.vel[2] as f32];
        let vfx_kind = projectile_visual_style_to_vfx_kind(sample.visual_style());
        let vfx_elem = damage_element_to_vfx(sample.element);
        let _ = vfx.spawn_projectile_trail_fx(pos, prev_pos, vel_dir, vfx_kind, vfx_elem);
    }
    for rock in &frame.thrown_rocks {
        let pos = [rock.pos[0] as f32, rock.pos[1] as f32, rock.pos[2] as f32];
        let vel_dir = [rock.vel[0] as f32, rock.vel[1] as f32, rock.vel[2] as f32];
        if !pos.iter().all(|c| c.is_finite()) || !vel_dir.iter().all(|c| c.is_finite()) {
            continue;
        }
        // Solid 3D tumbling boulder mesh is rendered in `Dynamic3dPropRenderer`; emit clean
        // snow/rock dust trail puffs behind it instead of a glowing Tediore-throw ribbon.
        let dust_rgb = if rock.is_ice_rock {
            [0.72, 0.88, 1.0]
        } else {
            [0.64, 0.58, 0.50]
        };
        for &dust in &rock.dust_trail_points {
            if dust.iter().all(|c| c.is_finite()) {
                let _ = vfx.spawn_rocket_smoke_puff(dust, vel_dir, dust_rgb);
            }
        }
    }
    for exp in &frame.explosions {
        let origin = [exp.origin[0] as f32, exp.origin[1] as f32, exp.origin[2] as f32];
        let normal = [exp.normal[0] as f32, exp.normal[1] as f32, exp.normal[2] as f32];
        if !origin.iter().all(|c| c.is_finite()) {
            continue;
        }
        let radius_uu = if exp.radius.is_finite() && exp.radius > 0.0 {
            exp.radius as f32
        } else {
            96.0
        };
        let vfx_elem = damage_element_to_vfx(exp.element);
        if exp.element == DamageElement::Explosive && radius_uu >= 280.0 {
            let _ = vfx.spawn_boom_bewm_cannonball_burst(origin, normal, radius_uu);
        } else {
            let _ = vfx.spawn_projectile_explosion_fx(origin, normal, radius_uu, vfx_elem);
        }
    }
    for &(pos, normal, elem) in &frame.impacts {
        let is_normal = matches!(elem, DamageElement::Normal);
        if !is_normal {
            let vfx_elem = damage_element_to_vfx(elem);
            let _ = vfx.spawn_elemental_impact(pos, normal, vfx_elem);
        }
        let elem_rgb = if is_normal {
            None
        } else {
            Some(element_vfx_color(elem))
        };
        let _ = vfx.spawn_surface_impact(pos, normal, impact_surface, elem_rgb);
        let _ = vfx.spawn_impact_decal(pos, normal, 8.5, impact_decal);
    }
    for &(start, end, elem) in &frame.elemental_tracers {
        vfx.spawn_tracer(start, end, element_vfx_color(elem));
    }
    for &(pos, normal, elem) in &frame.shield_hits {
        let _ = vfx.spawn_shield_hit_ripple(pos, normal, damage_element_to_vfx(elem));
    }
    for &(center, radius, elem) in &frame.shield_breaks {
        let _ = vfx.spawn_shield_break_burst(center, radius, elem.map(damage_element_to_vfx));
    }
    for &(pos, normal, elem) in &frame.crit_sparks {
        let _ = vfx.spawn_crit_spark(pos, normal, damage_element_to_vfx(elem));
    }
    for &(pos, rarity_rgb) in &frame.loot_opens {
        let _ = vfx.spawn_loot_open_fx(pos, rarity_rgb);
    }
    for &next_target in &frame.phaselock_kills {
        let _ = vfx.interrupt_phaselock_timeline_for_kill(next_target);
    }
}

/// Duration (seconds) over which newly launched physical projectiles (e.g. Torgue gyrojets)
/// visually blend smoothly from the 3D weapon `Muzzle` socket onto their eye-aimed simulation
/// trajectory (`W6-12` / `W6-9`; **UNVERIFIED** host presentation polish).
const PROJECTILE_MUZZLE_BLEND_SEC: f64 = 0.08;

#[allow(dead_code)]
pub(super) fn render_projectile_visual_frame_with_muzzle(
    vfx: &mut VfxState,
    frame: &ProjectileVisualFrame,
    muzzle: Option<[f32; 3]>,
) {
    render_projectile_visual_frame_with_muzzle_and_surface(
        vfx,
        frame,
        muzzle,
        crate::vfx::ImpactSurfaceKind::Metal,
        crate::vfx::ImpactDecalKind::BulletHole,
    );
}

pub(super) fn render_projectile_visual_frame_with_muzzle_and_surface(
    vfx: &mut VfxState,
    frame: &ProjectileVisualFrame,
    muzzle: Option<[f32; 3]>,
    impact_surface: crate::vfx::ImpactSurfaceKind,
    impact_decal: crate::vfx::ImpactDecalKind,
) {
    if frame.is_empty() {
        return;
    }
    if !frame.elemental_tracers.is_empty()
        && let Some(m) = muzzle
    {
        vfx.spawn_muzzle_flash(m, 10.5);
    }
    let mut adjusted = frame.clone();
    if let Some(m) = muzzle
        && m.iter().all(|c| c.is_finite())
    {
        let m64 = [f64::from(m[0]), f64::from(m[1]), f64::from(m[2])];
        for (start, _, _) in &mut adjusted.elemental_tracers {
            *start = m;
        }
        for sample in &mut adjusted.samples {
            if sample.age_s.is_finite()
                && sample.age_s >= 0.0
                && sample.age_s < PROJECTILE_MUZZLE_BLEND_SEC
            {
                let t = (sample.age_s / PROJECTILE_MUZZLE_BLEND_SEC).clamp(0.0, 1.0);
                let prev_t = ((sample.age_s - 0.016).max(0.0) / PROJECTILE_MUZZLE_BLEND_SEC)
                    .clamp(0.0, 1.0);
                for axis in 0..3 {
                    sample.pos[axis] = m64[axis] + (sample.pos[axis] - m64[axis]) * t;
                    sample.prev_pos[axis] =
                        m64[axis] + (sample.prev_pos[axis] - m64[axis]) * prev_t;
                }
            }
        }
    }
    render_projectile_visual_frame_with_surface(vfx, &adjusted, impact_surface, impact_decal);
}

/// Primes equipped 3D weapon thumbnails directly from already-loaded [`LoadoutVisuals`] (zero `.upk` re-decode).
pub(super) fn prime_equipped_weapon_thumbs(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    thumbs: &mut InventoryThumbLayer,
    view: &InventoryOverlayView,
    weapons: Option<&LoadoutVisuals>,
) {
    let Some(weapons) = weapons else {
        return;
    };
    let refs: [Option<&WeaponVisualSlot>; MAX_LOADOUT_SLOTS] =
        std::array::from_fn(|idx| weapons.slot(idx));
    thumbs.prime_from_loadout_visuals(device, queue, view, &refs);
}

/// Builds [`InspectViewParams`] for a weapon or non-weapon gear item in Inspect mode, preserving user
/// `inspect_zoom` scaling on top of the calibrated base zoom and card-clearing NDC center offset (`UNVERIFIED`).
pub(super) fn inspect_view_params_for_item(
    yaw_deg: f32,
    pitch_deg: f32,
    inspect_zoom: f32,
    is_weapon: bool,
) -> InspectViewParams {
    let base_zoom = if is_weapon {
        INSPECT_WEAPON_BASE_ZOOM
    } else {
        INSPECT_GEAR_BASE_ZOOM
    };
    InspectViewParams::new(yaw_deg, pitch_deg, inspect_zoom * base_zoom)
        .with_center_offset_ndc(INSPECT_WEAPON_CENTER_OFFSET_NDC)
}

/// Renders the inspected 3D weapon or 3D gear item (`Shield`, `GrenadeMod`, `ClassMod`, `Relic`) large &
/// centered over the procedural BL2 Vault Arch SDF backdrop before `WindowedUiLayer` overlays the plain blue
/// `mainCard` and Inspect tooltip strip.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_inspect_weapon_layer(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    view: &InventoryOverlayView,
    cooked: &Option<PathBuf>,
    inventory_thumbs: &mut Option<InventoryThumbLayer>,
    weapons: Option<&LoadoutVisuals>,
    weapon_builder: Option<&mut crate::inventory_thumbs::ThumbWeaponAssembler<'_>>,
    gear_builder: Option<&mut ThumbGearAssembler<'_>>,
) {
    let Some(card) = view.selected_card.as_ref() else {
        return;
    };
    let params = inspect_view_params_for_item(
        view.inspect_yaw_deg,
        view.inspect_pitch_deg,
        view.inspect_zoom,
        card.is_weapon,
    );

    if !card.is_weapon {
        let (Some(gear_kind), Some(spec)) = (card.gear_slot, view.gear_visual(card.id)) else {
            return;
        };
        if !spec.has_3d_asset() {
            return;
        }
        let thumbs = inventory_thumbs
            .get_or_insert_with(|| InventoryThumbLayer::new(device, format, cooked.clone()));
        let _ = thumbs.render_inspect_gear_with_assembler(
            device,
            queue,
            encoder,
            target,
            format,
            size,
            card.id,
            gear_kind,
            spec,
            card.rarity_color,
            params,
            gear_builder,
        );
        return;
    }

    let Some(slot) = view.weapon_slot(card.id) else {
        return;
    };
    let thumbs = inventory_thumbs
        .get_or_insert_with(|| InventoryThumbLayer::new(device, format, cooked.clone()));

    // Zero-decode fast path: if the inspected weapon is currently in Maya's equipped 4-slot loadout,
    // reuse its already-assembled `WeaponVisualSlot` directly!
    if let Some(weapons) = weapons
        && let Some(eq_idx) = view
            .equipped_weapons
            .iter()
            .position(|c| c.as_ref().is_some_and(|w| w.id == card.id))
        && let Some(visual) = weapons.slot(eq_idx)
    {
        let _ = thumbs.render_inspect_weapon_from_visual(
            device, queue, encoder, target, format, size, card.id, slot, visual, params,
        );
        return;
    }

    let _ = thumbs.render_inspect_weapon(
        device,
        queue,
        encoder,
        target,
        format,
        size,
        card.id,
        slot,
        params,
        weapon_builder,
    );
}

/// Strips the 4 fallback 2D hip-fire crosshair ticks centered on the viewport when aiming down
/// sights or looking through a magnifying scope (`hide_hip_crosshair = true`), while keeping any
/// fallback status bars or ammo readout panels intact (lane WE-INT; **UNVERIFIED**).
pub(super) fn strip_center_hip_crosshair_rects(rects: &mut Vec<crate::overlay::Rect>, width: u32, height: u32) {
    if width == 0 || height == 0 {
        return;
    }
    let cx = width as f32 * 0.5;
    let cy = height as f32 * 0.5;
    rects.retain(|rc| {
        let inside_center = rc.x0 >= cx - 12.0
            && rc.x1 <= cx + 12.0
            && rc.y0 >= cy - 12.0
            && rc.y1 <= cy + 12.0;
        !inside_center
    });
}

/// Encodes Maya's first-person arms and attached 3D Gestalt weapon onto `hdr_target`, returning
/// the shared first-person reverse-Z depth texture view (`arms.depth_texture_view()`) for
/// viewmodel-aware post-process / comic-ink passes (lane L8-2 handoff for L8-1).
#[allow(clippy::too_many_arguments)]
fn encode_viewmodel_pass<'a>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    enc: &mut wgpu::CommandEncoder,
    hdr_target: &wgpu::TextureView,
    size: (u32, u32),
    view: &ViewPose,
    lighting: &crate::render::Lighting,
    feel_offset: ([f32; 3], [f32; 3]),
    combat_viewmodel_pose: CombatViewmodelPose,
    hide_viewmodel: bool,
    live_viewmodel_hfov_deg: Option<f32>,
    active_wake_elapsed: Option<f32>,
    arms: &'a mut Option<crate::anim::arms::ArmsLayer>,
    weapons: &mut Option<LoadoutVisuals>,
) -> Result<Option<&'a wgpu::TextureView>, String> {
    if hide_viewmodel {
        return Ok(None);
    }
    let weapon_family = weapons
        .as_ref()
        .map(LoadoutVisuals::active_family)
        .unwrap_or(WeaponFamily::Pistol);
    let arms_unarmed_pre = arms
        .as_ref()
        .is_some_and(crate::anim::arms::ArmsLayer::is_unarmed);
    let pose = combat_viewmodel_pose.sanitized();
    // Keep hipfire/sprint foreground FirstPersonMeshFOV locked (`45°` Pistol/Shotgun/AR/Sniper/Launcher,
    // `50°` SMG, `60°` Unarmed) while smoothly narrowing foreground viewmodel FOV during ADS (`0.78x`
    // base, e.g. `45° -> 35.1°`; `UNVERIFIED` host ADS feel polish) unless `--live-tune` overrides it.
    let locked_vm_vfov = live_viewmodel_hfov_deg
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(10.0, 120.0))
        .unwrap_or_else(|| {
            let base = crate::anim::arms::foreground_fov_for_stance(weapon_family, arms_unarmed_pre);
            let ads_narrow_fov = (!arms_unarmed_pre).then(|| (base * 0.78).max(28.0));
            crate::anim::arms::foreground_viewmodel_vfov_deg_for_stance(
                weapon_family,
                arms_unarmed_pre,
                pose.ads_blend,
                ads_narrow_fov,
            )
        });
    if let Some(arms) = arms.as_mut() {
        // Keep wake-up intro hands strictly on a single 1x clock across arbitrary render frame rates
        // (60/144/240+ FPS) so `ArmsLayer::encode` never double-advances `native_action_elapsed`.
        if let Some(elapsed) = active_wake_elapsed {
            arms.sync_unarmed_intro_time(elapsed);
        }
        arms.set_viewmodel_fov_deg(Some(locked_vm_vfov));
        let locked_arms_feel = if pose.is_neutral() {
            feel_offset
        } else {
            let eye_socket_cam = arms
                .ads_reference_weapon_in_camera_space()
                .and_then(|aff| {
                    weapons
                        .as_ref()
                        .and_then(LoadoutVisuals::active_slot)
                        .and_then(|slot| crate::viewmodel::compute_eye_socket_camera_pos_uu(&aff, slot))
                });
            let (dpos, drot) = crate::viewmodel::ads_rig_camera_offset_for_arms(
                weapon_family,
                pose,
                arms.native_sight_idle_weapon_delta(),
                eye_socket_cam,
            );
            let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
            (
                [
                    clean(feel_offset.0[0]) + dpos[0],
                    clean(feel_offset.0[1]) + dpos[1],
                    clean(feel_offset.0[2]) + dpos[2],
                ],
                [
                    clean(feel_offset.1[0]) + drot[0],
                    clean(feel_offset.1[1]) + drot[1],
                    clean(feel_offset.1[2]) + drot[2],
                ],
            )
        };
        arms.set_feel_offset(locked_arms_feel);
        arms.encode(device, queue, enc, hdr_target, size, lighting)?;
    }
    let arms_unarmed = arms
        .as_ref()
        .is_some_and(crate::anim::arms::ArmsLayer::is_unarmed);
    let vm_depth = arms
        .as_ref()
        .and_then(crate::anim::arms::ArmsLayer::depth_texture_view);
    if !arms_unarmed
        && let Some(weapons) = weapons.as_mut()
        && weapons.slot_count() > 0
    {
        let bone = arms
            .as_ref()
            .and_then(crate::anim::arms::ArmsLayer::weapon_attachment);
        let native_arms = arms
            .as_ref()
            .is_some_and(crate::anim::arms::ArmsLayer::has_native_clips);
        if bone.is_none() {
            weapons.set_combat_pose(
                combat_viewmodel_pose.ads_blend,
                combat_viewmodel_pose.melee_t,
                combat_viewmodel_pose.grenade_t,
            );
        } else {
            weapons.set_combat_pose(0.0, 0.0, 0.0);
        }
        if let Some((action, elapsed, duration)) = arms
            .as_ref()
            .map(crate::anim::arms::ArmsLayer::active_action_anim_state)
        {
            weapons.sync_action_animation(action, elapsed, duration);
        }
        weapons.set_viewmodel_fov_deg(Some(locked_vm_vfov));
        weapons.encode_with_arms_mode(
            device,
            queue,
            enc,
            hdr_target,
            size,
            view,
            lighting,
            bone.as_ref(),
            native_arms,
            vm_depth,
            feel_offset,
        )?;
    }
    Ok(vm_depth)
}

/// The scene with pawns and glowing 3D VFX drawn inside its reverse-Z pass, followed by Maya's first-person arms and
/// attached 3D Gestalt weapon sharing Maya's cleared first-person reverse-Z depth buffer (lanes H6-SKIN, H-PAWNS, G4).
/// When `hide_viewmodel` is true (e.g. Inventory open, Front-End menu, or magnifying scope zoom), first-person arms
/// and weapon are suppressed cleanly.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_world(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    size: (u32, u32),
    vp: &Mat4,
    view: &ViewPose,
    lighting: &crate::render::Lighting,
    feel_offset: ([f32; 3], [f32; 3]),
    combat_viewmodel_pose: CombatViewmodelPose,
    backdrop: InventoryBackdropParams,
    hide_viewmodel: bool,
    live_viewmodel_hfov_deg: Option<f32>,
    active_wake_elapsed: Option<f32>,
    renderer: &mut SceneRenderer,
    bsp_renderer: &mut Option<BspRenderer>,
    arms: &mut Option<crate::anim::arms::ArmsLayer>,
    weapons: &mut Option<LoadoutVisuals>,
    vfx_renderer: &mut Option<VfxRenderer>,
    vfx_state: &VfxState,
    ambient_vfx: Option<&AmbientVfxState>,
    pawns: &mut Option<PawnLayer>,
    rerez_maya: &mut RerezMayaRenderer,
    podium_maya: &mut RerezMayaRenderer,
    story_actors: &mut crate::story_actors::StoryActorLayer,
    story_actor_instances: &[crate::story_actors::StoryActorDrawInstance],
    loot_container_meshes: &mut crate::loot_meshes::LootContainerMeshLayer,
    loot_container_updates: &[crate::interact::LootContainerTransformUpdate],
    world_pickups: &mut crate::loot_meshes::WorldPickupMeshLayer,
    loot_pickups_3d: &[crate::loot::LootPickup3dVisual],
    world_skeletal_props: &mut WorldSkeletalPropLayer,
    dynamic_3d_props: &mut Option<Dynamic3dPropRenderer>,
    thrown_rocks: &[crate::projectiles::ThrownRockVisualSample],
    claptrap_eye_pickup_pose: Option<([f32; 3], f32)>,
    world_elapsed_secs: f32,
    gear_builder: Option<&mut GearSlotBuilder>,
    weapon_builder: Option<&mut WeaponSlotBuilder>,
    prewarmed_startup: Option<&ow_package::package::Package>,
    rerez_visual: Option<RerezMayaVisual>,
    menu_podium_avatar: Option<([f32; 3], Rotator)>,
    active_podium_class: VaultHunterClass,
    cooked: Option<&Path>,
) -> Result<(), String> {
    let scene_fmt = renderer.scene_color_format();
    let twilight_weight = lighting.fog.sky_twilight_weight.clamp(0.0, 1.0);
    let draw_bsp = if let Some(bsp) = bsp_renderer.as_ref()
        && bsp.batch_count() > 0
    {
        let cam = crate::bsp_draw::BspCameraUniform::new(*vp, view.eye);
        let mut light = lighting.to_bsp_uniform();
        light.fog = light.fog.with_twilight_weight(twilight_weight);
        let _ = bsp.write_uniforms(&cam, &light);
        true
    } else {
        false
    };
    story_actors.prepare(
        device,
        queue,
        encoder,
        scene_fmt,
        vp,
        lighting,
        story_actor_instances,
    );
    let prop_lighting = renderer.world_prop_lighting();
    let (shadow_vp, shadow_params) = renderer.frame_directional_shadow(vp, view.eye, size);
    let prop_shadow = Some((
        renderer.directional_shadow_view(),
        renderer.directional_shadow_sampler(),
        shadow_vp,
        shadow_params,
    ));
    // Route up to `MAX_SM3_BULLYMONG_PILES` finite `Skel_BullymongPile` containers to
    // `WorldSkeletalPropLayer`'s `Sm3SkinnedRuntime` whenever ALL sections bound cleanly;
    // any overflow or non-finite piles stay in `fallback_containers_owned` (zero dropped piles!).
    let use_sm3_piles = world_skeletal_props.has_active_sm3_bullymong_pile();
    let (sm3_piles, fallback_containers_owned) =
        split_bullymong_piles_for_sm3(loot_container_updates, use_sm3_piles);
    let fallback_containers_slice: &[crate::interact::LootContainerTransformUpdate] =
        &fallback_containers_owned;
    world_skeletal_props.prepare(
        device,
        queue,
        encoder,
        renderer,
        vp,
        lighting,
        &sm3_piles,
    );
    if let Some(dyn_props) = dynamic_3d_props.as_mut() {
        dyn_props.prepare(
            queue,
            vp,
            lighting,
            thrown_rocks,
            claptrap_eye_pickup_pose,
            world_elapsed_secs,
        );
    }
    loot_container_meshes.prepare_with_shadow(
        device,
        queue,
        encoder,
        scene_fmt,
        story_actors.shared_pipelines(),
        vp,
        view.eye,
        &prop_lighting,
        prop_shadow,
        fallback_containers_slice,
    );
    world_pickups.prepare_with_shadow(
        device,
        queue,
        encoder,
        scene_fmt,
        story_actors.shared_pipelines(),
        vp,
        view.eye,
        &prop_lighting,
        prop_shadow,
        loot_pickups_3d,
        gear_builder,
        weapon_builder,
        prewarmed_startup,
    );
    let mut draw_vfx = false;
    if let Some(vfx) = vfx_renderer.as_mut() {
        let [_, right_d, up_d] = rotator_axes(view.rotation);
        let right = [right_d[0] as f32, right_d[1] as f32, right_d[2] as f32];
        let up = [up_d[0] as f32, up_d[1] as f32, up_d[2] as f32];
        if let Ok(quads) = vfx.update_with_ambient_and_actor_fx(
            queue,
            vp,
            view.eye,
            right,
            up,
            vfx_state,
            ambient_vfx,
            story_actors.active_glow_flares(),
            story_actors.active_ground_shadows(),
        ) {
            draw_vfx = quads > 0;
        }
    }
    if let Some(pawns) = pawns.as_mut() {
        pawns.prepare_with_device(device, queue, encoder, vp, lighting)?;
    }
    if rerez_visual.is_some() {
        rerez_maya.prepare(device, queue, encoder, scene_fmt, vp, lighting, cooked, rerez_visual);
        podium_maya.ready_to_draw = false;
    } else if let Some((feet_pos, podium_rot)) = menu_podium_avatar {
        rerez_maya.ready_to_draw = false;
        podium_maya.set_active_vault_hunter(active_podium_class);
        // Match `SceneRenderer`'s Wave 8 HDR BasePass scale (`exposure = 1.0`) when drawing into
        // `Rgba16Float` HDR scene color so Maya's podium mesh is never triple-darkened by legacy
        // SDR `1 / peak` exposure (`~0.327` on `Menumap`).
        let mut podium_lighting = *lighting;
        if scene_fmt == wgpu::TextureFormat::Rgba16Float
            && let Some((raw_u, raw_l)) = podium_lighting.fog.raw_sky
        {
            podium_lighting.exposure = 1.0;
            // Warm Pandora rim-lit cel skin shading on `PlayerStandIn_2` matching `Menumap.upk`'s
            // `PostProcessVolume_0` (`RimShader_Color = (0.47, 0.59, 0.83)`) + sunlit golden bounce
            // so Maya's face & skin read warm instead of flat cold gray-white (**UNVERIFIED**).
            podium_lighting.sky_upper = [
                (raw_u[0] * 0.96).max(0.46),
                (raw_u[1] * 0.98).max(0.50),
                (raw_u[2] * 1.02).max(0.56),
            ];
            podium_lighting.sky_lower = [
                (raw_l[0] * 1.24).max(0.76),
                (raw_l[1] * 1.04).max(0.56),
                (raw_l[2] * 0.78).max(0.36),
            ];
            podium_lighting.sun = [
                podium_lighting.sun[0] * 1.20,
                podium_lighting.sun[1] * 1.03,
                podium_lighting.sun[2] * 0.84,
            ];
            if podium_lighting.rim_color().is_none() {
                podium_lighting = podium_lighting.with_rim_color(Some([0.47, 0.59, 0.83]));
            }
        }
        podium_maya.prepare_at_feet(
            device,
            queue,
            encoder,
            scene_fmt,
            vp,
            &podium_lighting,
            cooked,
            feet_pos,
            podium_rot,
            false,
        );
    } else {
        rerez_maya.ready_to_draw = false;
        podium_maya.ready_to_draw = false;
    }
    let draw_rerez = rerez_maya.ready_to_draw;
    let draw_podium = podium_maya.ready_to_draw;
    let draw_story_actors = story_actors.has_ready_draws();
    let draw_loot_containers = loot_container_meshes.has_ready_draws();
    let draw_world_pickups =
        world_pickups.has_ready_draws() || world_pickups.last_beam_fx_vertex_count() > 0;
    let draw_world_skeletal_props = world_skeletal_props.has_ready_draws();
    let draw_dynamic_3d_props = dynamic_3d_props
        .as_ref()
        .is_some_and(Dynamic3dPropRenderer::has_ready_draws);
    let has_world_extras = draw_bsp
        || pawns.is_some()
        || draw_vfx
        || draw_rerez
        || draw_podium
        || draw_story_actors
        || draw_loot_containers
        || draw_world_pickups
        || draw_world_skeletal_props
        || draw_dynamic_3d_props;
    let bsp_ref = bsp_renderer.as_ref();
    let vfx_ref = vfx_renderer.as_ref();
    let rerez_ref: &RerezMayaRenderer = rerez_maya;
    let podium_ref: &RerezMayaRenderer = podium_maya;
    let story_actors_ref: &crate::story_actors::StoryActorLayer = story_actors;
    let loot_containers_ref: &crate::loot_meshes::LootContainerMeshLayer = loot_container_meshes;
    let world_pickups_ref: &crate::loot_meshes::WorldPickupMeshLayer = world_pickups;
    let world_skeletal_ref: &WorldSkeletalPropLayer = world_skeletal_props;
    let dynamic_3d_ref = dynamic_3d_props.as_ref();
    let sm3_globals_group = renderer.globals_bind_group().clone();
    let sm3_sun_active = lighting.sun.iter().any(|&c| c.is_finite() && c > 1e-4);
    let mut vm_err: Option<String> = None;
    // `hdr_target` is allocated at the post-process scaled resolution (e.g. `0.75x` on integrated GPUs
    // or `OW_RENDER_SCALE < 1.0`), so `encode_viewmodel_pass` MUST draw arms/weapons and allocate
    // their shared `Depth32Float` attachment at `vm_size`, not the unscaled swapchain `size`.
    let vm_size = crate::postprocess::scaled_size(
        size.0,
        size.1,
        renderer.post_process().render_scale(),
    );
    let encode_vm = |enc: &mut wgpu::CommandEncoder, hdr_target: &wgpu::TextureView| {
        // Forward `arms.depth_texture_view()` into L8-1's post-process viewmodel-depth ink pass so
        // world ink/SSAO never bleed onto the viewmodel and foreground edges render cleanly.
        match encode_viewmodel_pass(
            device,
            queue,
            enc,
            hdr_target,
            vm_size,
            view,
            lighting,
            feel_offset,
            combat_viewmodel_pose,
            hide_viewmodel,
            live_viewmodel_hfov_deg,
            active_wake_elapsed,
            arms,
            weapons,
        ) {
            Ok(depth) => depth.cloned(),
            Err(err) => {
                vm_err = Some(err);
                None
            }
        }
    };
    renderer.encode_with_backdrop_and_viewmodel_depth(
        device,
        queue,
        encoder,
        target,
        size,
        vp,
        view.eye,
        backdrop,
        &mut |pass| {
            if !has_world_extras {
                return;
            }
            if draw_bsp && let Some(bsp) = bsp_ref {
                bsp.draw_bound(pass);
            }
            if let Some(p) = pawns.as_ref() {
                p.draw(pass);
            }
            if draw_rerez {
                rerez_ref.draw(pass);
            }
            if draw_podium {
                podium_ref.draw(pass);
            }
            if draw_story_actors {
                story_actors_ref.draw(pass);
            }
            if draw_world_skeletal_props {
                world_skeletal_ref.draw(pass, &sm3_globals_group, sm3_sun_active);
            }
            if draw_loot_containers {
                loot_containers_ref.draw(pass);
            }
            if draw_world_pickups {
                world_pickups_ref.draw(pass);
            }
            if draw_dynamic_3d_props && let Some(dyn_props) = dynamic_3d_ref {
                dyn_props.draw(pass);
            }
            if draw_vfx && let Some(vfx) = vfx_ref {
                vfx.draw(pass);
            }
        },
        encode_vm,
    );
    if let Some(err) = vm_err {
        return Err(err);
    }
    Ok(())
}

/// Subtle hero-left azimuth orbit (degrees) around the boss so the title card frames a heroic
/// three-quarter angle clear of the left-side banner (**UNVERIFIED** host calibration).
const TITLE_CARD_AZIMUTH_OFFSET_DEG: f64 = 12.0;
/// Screen-right NDC offset placing the boss cleanly in the right half of the viewport
/// (`x_norm = 0.62`, `x_ctr ~ 794 px` at `1280x720`, keeping left shoulder/arm `x_min >= 610 px`
/// clear of the left-side titlecard art and grunge fade; **UNVERIFIED** host calibration).
const TITLE_CARD_HERO_RIGHT_NDC: f64 = 0.24;
/// Multiplier over `capsule_height_uu()` for the reared roar silhouette height (for Knuckle
/// Dragger, `180.0 * 2.65 = 477.0 uu`, accounting for outstretched overhead claws at `~460-480 uu`
/// above feet; **UNVERIFIED** host calibration).
const TITLE_CARD_REARED_HEIGHT_MUL: f64 = 2.65;
/// Vertical framing margin above/below the boss silhouette inside the letterbox bars
/// (`frame_fraction = 1.0 - 2.0 * (BOSS_BAR_FRACTION + 0.085) = 0.60`, placing the camera at
/// `~852-960 uu` across `50° -> 45°` VFOV instead of `1,313 uu` telephoto fog pullback while
/// keeping raised overhead claws well clear of the top letterbox bar; **UNVERIFIED** host
/// calibration).
const TITLE_CARD_FRAME_PADDING: f64 = 0.085;
/// Camera eye height as a fraction of the estimated reared silhouette (`0.56 * height`), keeping
/// foreground raised claws well below the top letterbox bar (`y_min >= 115`) while keeping feet
/// cleanly above the bottom bar (`y ~ 606-633`; **UNVERIFIED** host calibration).
const TITLE_CARD_EYE_HEIGHT_FRACTION: f64 = 0.56;
/// Cooked `Glacial_Dynamic.upk` `InterpData_1` `Camera2` (`CameraActor_4`) vertical FOV across the
/// boss title-card hold (`50° -> 45°` vertical FOV, corresponding to `~79.3° -> ~72.7°` horizontal
/// FOV at 16:9 so the fitted camera sits crisp at `~852-960 uu`, cutting HeightFog optical depth
/// relative to the earlier `30°` pullback while maintaining `>= 30 px` top letterbox clearance;
/// **UNVERIFIED** host calibration).
const TITLE_CARD_VFOV_START_DEG: f64 = 50.0;
const TITLE_CARD_VFOV_END_DEG: f64 = 45.0;

/// Smoothly tightens camera vertical FOV from `50°` down to `45°` during the boss title-card
/// lead-in (`0.0..=BOSS_INTRO_TITLE_IN_END`) and returns the corresponding 16:9 horizontal FOV
/// (`~79.3° -> ~72.7°`) for [`view_projection_fov_render`] (**UNVERIFIED** host calibration).
fn title_card_fov_deg(progress: f32) -> f64 {
    let vfov_deg = if !progress.is_finite() {
        TITLE_CARD_VFOV_END_DEG
    } else {
        let span = f64::from(crate::overlay::BOSS_INTRO_TITLE_IN_END).max(1e-4);
        let u = (f64::from(progress) / span).clamp(0.0, 1.0);
        let smooth = u * u * (3.0 - 2.0 * u);
        TITLE_CARD_VFOV_START_DEG + (TITLE_CARD_VFOV_END_DEG - TITLE_CARD_VFOV_START_DEG) * smooth
    };
    let half_v = vfov_deg.to_radians() * 0.5;
    (2.0 * ow_core::num::atan_f64(tan_f64(half_v) * (16.0 / 9.0)))
        .to_degrees()
        .clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG)
}

/// Converts a live [`crate::world::matinee::DirectorCameraState`] into a finite-guarded
/// `(ViewPose, Option<f64>)` (where the optional FOV is clamped to `MIN_RENDER_FOV_DEG..=MAX_FOV_DEG`;
/// **UNVERIFIED** host handoff).
fn view_from_director_camera(
    base: ViewPose,
    state: &crate::world::matinee::DirectorCameraState,
) -> Option<(ViewPose, Option<f64>)> {
    if !state.location.iter().all(|c| c.is_finite()) {
        return None;
    }
    let fov_deg = state
        .fov_angle_deg
        .filter(|f| f.is_finite() && *f > 0.0)
        .map(|f| f64::from(f).clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG));
    Some((
        ViewPose {
            eye: state.location,
            rotation: state.rotation,
            fly: base.fly,
        },
        fov_deg,
    ))
}

/// Appends a full-screen white fade-in quad (`SeqAct_CameraFade_2`, `5.0 s`) when
/// `alpha > 0.001` (lane W5-INT / W5-4; **UNVERIFIED**).
fn append_opening_fade_from_white_rect(
    rects: &mut Vec<crate::overlay::Rect>,
    size: (u32, u32),
    alpha: f32,
) {
    if !(alpha.is_finite() && alpha > 0.001) || size.0 == 0 || size.1 == 0 {
        return;
    }
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    if a == 0 {
        return;
    }
    rects.push(crate::overlay::Rect {
        x0: 0.0,
        y0: 0.0,
        x1: size.0 as f32,
        y1: size.1 as f32,
        srgb: [255, 255, 255, a],
    });
}

/// Appends a full-screen camera fade quad driven by live VM-native `SeqAct_CameraFade`
/// (`kismet_fade`, honoring sanitized `[0.0, 1.0]` RGB & alpha), falling back to
/// [`append_opening_fade_from_white_rect`] ONLY when no live Kismet fade state is attached
/// (`Phase 4A`; **UNVERIFIED**).
fn append_kismet_or_opening_fade_rect(
    rects: &mut Vec<crate::overlay::Rect>,
    size: (u32, u32),
    kismet_fade: Option<&ow_mission::kismet::KismetCameraFadeState>,
    opening_fade_from_white_alpha: f32,
) {
    if size.0 == 0 || size.1 == 0 {
        return;
    }
    if let Some(fade) = kismet_fade {
        let alpha = sanitize_unit_f32(fade.alpha);
        if alpha <= 0.001 {
            return;
        }
        let a = (alpha * 255.0).round() as u8;
        if a == 0 {
            return;
        }
        let r = (sanitize_unit_f32(fade.color[0]) * 255.0).round() as u8;
        let g = (sanitize_unit_f32(fade.color[1]) * 255.0).round() as u8;
        let b = (sanitize_unit_f32(fade.color[2]) * 255.0).round() as u8;
        rects.push(crate::overlay::Rect {
            x0: 0.0,
            y0: 0.0,
            x1: size.0 as f32,
            y1: size.1 as f32,
            srgb: [r, g, b, a],
        });
        return;
    }
    append_opening_fade_from_white_rect(rects, size, opening_fade_from_white_alpha);
}

/// Appends a full-screen black Matinee `InterpTrackFade` quad when `fade_alpha > 0.001`
/// (lane W6B-INT-WIRE-ALL; **UNVERIFIED**).
fn append_matinee_director_fade_rect(
    rects: &mut Vec<crate::overlay::Rect>,
    size: (u32, u32),
    fade_alpha: Option<f32>,
) {
    let Some(alpha) = fade_alpha else {
        return;
    };
    if !(alpha.is_finite() && alpha > 0.001) || size.0 == 0 || size.1 == 0 {
        return;
    }
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    if a == 0 {
        return;
    }
    rects.push(crate::overlay::Rect {
        x0: 0.0,
        y0: 0.0,
        x1: size.0 as f32,
        y1: size.1 as f32,
        srgb: [0, 0, 0, a],
    });
}

/// Standing player collision capsule half-height (uu above feet; Maya's `CollisionHeight = 80.0`).
const PLAYER_CAPSULE_HALF_HEIGHT_UU: f64 = 80.0;
use crate::anim::arms::INTRO_CAMERA_MIN_FEET_CLEARANCE_UU;
/// Host horizontal sanity bound (`|dX|, |dY| <= 60 uu`) for cooked intro `Camera` bone displacement
/// (all 902 frames of `ClaptrapIntro` stay within `dX in [-0.01, +41.9]`, `dY in [-8.5, +7.2]`; **UNVERIFIED**).
const INTRO_CAMERA_MAX_HORIZ_OFFSET_UU: f64 = 60.0;

/// Resolves opening wake-up camera full 6-DOF `(world_pos_offset_uu, rot_offset)` from the cooked
/// `Camera` bone displacement (`ArmsLayer::active_intro_camera_delta_6dof`) across the full
/// `30.0667 s` `Act1SnowWake` duration with smooth `1.0 s` (`UNARMED_INTRO_BLEND_OUT_SECS`) tail
/// blend-out for position, early `rot_offset` blend-out completing cleanly by
/// [`crate::early_campaign::OPENING_ACT1_LOOK_UNLOCK_SEC`] (`27.40 s`) so player mouse look never
/// fights `Camera` bone rotation during `27.40..30.07 s`, yaw rotation of `[dX, dY, dZ]`,
/// eye-height scaling (capped at `1.0` so standing `STANDING_EYE_HEIGHT = 70.0` does not over-scale
/// cooked `Camera` bone motion), horizontal sanity bounds (`±60 uu`), and a snow-surface
/// ground-clearance floor (`>= 18 uu` above spawn feet via [`INTRO_CAMERA_MIN_FEET_CLEARANCE_UU`];
/// **UNVERIFIED**).
///
/// Falls back to [`crate::early_campaign::wake_camera_offset`] ONLY when no native arms intro clip
/// delta is available (headless / synthetic tests; lane W5-INT / W5-2 / W5-4 / W6-3 / W4B; **UNVERIFIED**).
pub(crate) fn resolve_wake_camera_offset(
    elapsed: f32,
    clip_duration_secs: Option<f32>,
    intro_delta_6dof: Option<([f32; 3], Rotator)>,
    base_yaw: i32,
    eye_height_uu: f32,
) -> ([f32; 3], Rotator) {
    if !elapsed.is_finite() || elapsed < 0.0 {
        return ([0.0; 3], Rotator::new(0, 0, 0));
    }
    if let Some((dpos, drot)) = intro_delta_6dof
        && dpos.iter().all(|c| c.is_finite())
        && (dpos[0].abs() > 1e-2
            || dpos[1].abs() > 1e-2
            || dpos[2].abs() > 1e-2
            || drot.pitch != 0
            || drot.yaw != 0
            || drot.roll != 0)
    {
        let dur = clip_duration_secs
            .filter(|d| d.is_finite() && *d > 0.0)
            .unwrap_or(crate::early_campaign::OPENING_ACT1_DURATION_SEC);
        if elapsed >= dur {
            return ([0.0; 3], Rotator::new(0, 0, 0));
        }
        let blend_out = (crate::anim::arms::UNARMED_INTRO_BLEND_OUT_SECS as f32)
            .min(dur)
            .max(1e-4);
        let tail_weight = if elapsed > dur - blend_out {
            f64::from(((dur - elapsed) / blend_out).clamp(0.0, 1.0))
        } else {
            1.0
        };
        // Smoothly blend out `Camera` bone rotation offset to `0.0` before/by `27.40 s`
        // (`OPENING_ACT1_LOOK_UNLOCK_SEC`) so mouse turning never fights `rot_off` during
        // `27.40..30.0667 s` (`UNVERIFIED` host blend).
        let rot_end = crate::early_campaign::OPENING_ACT1_LOOK_UNLOCK_SEC.min(dur);
        let rot_blend = blend_out.min(rot_end).max(1e-4);
        let rot_weight = if elapsed >= rot_end {
            0.0
        } else if elapsed > rot_end - rot_blend {
            f64::from(((rot_end - elapsed) / rot_blend).clamp(0.0, 1.0))
        } else {
            1.0
        };
        let effective_eye_height = if eye_height_uu.is_finite() && eye_height_uu > 0.0 {
            f64::from(eye_height_uu)
        } else {
            64.0
        };
        // Cap eye_scale at 1.0 so Maya's 70 uu STANDING_EYE_HEIGHT does not amplify already-1:1
        // cooked `Hands_Siren` Camera bone drops by 70/64 (1.09375x), while still scaling down for
        // shorter/crouched eye heights.
        let eye_scale = (effective_eye_height / 64.0).clamp(0.5, 1.0);
        // Host snow-surface ground-clearance safety bound (UNVERIFIED): keep camera eye at least
        // `INTRO_CAMERA_MIN_FEET_CLEARANCE_UU` (18 uu) above spawn feet (`feet_z = eye_z - (80 + eye_height)`).
        let max_safe_drop_z = (PLAYER_CAPSULE_HALF_HEIGHT_UU + effective_eye_height
            - INTRO_CAMERA_MIN_FEET_CLEARANCE_UU)
            .max(0.0);
        let dx_local = (f64::from(dpos[0]) * eye_scale)
            .clamp(-INTRO_CAMERA_MAX_HORIZ_OFFSET_UU, INTRO_CAMERA_MAX_HORIZ_OFFSET_UU);
        let dy_local = (f64::from(dpos[1]) * eye_scale)
            .clamp(-INTRO_CAMERA_MAX_HORIZ_OFFSET_UU, INTRO_CAMERA_MAX_HORIZ_OFFSET_UU);
        let dz_local = (f64::from(dpos[2]) * eye_scale).max(-max_safe_drop_z);
        let [yaw_fwd, yaw_right, _] = rotator_axes(Rotator::new(0, base_yaw, 0));
        let world_offset = [
            ((yaw_fwd[0] * dx_local + yaw_right[0] * dy_local) * tail_weight) as f32,
            ((yaw_fwd[1] * dx_local + yaw_right[1] * dy_local) * tail_weight) as f32,
            (dz_local * tail_weight) as f32,
        ];
        if world_offset.iter().all(|c| c.is_finite()) {
            let rot_offset = Rotator::new(
                trunc_i32_f64(f64::from(drot.pitch) * rot_weight),
                trunc_i32_f64(f64::from(drot.yaw) * rot_weight),
                trunc_i32_f64(f64::from(drot.roll) * rot_weight),
            );
            return (world_offset, rot_offset);
        }
    }
    let (fb_dz, fb_pitch) = crate::early_campaign::wake_camera_offset(elapsed);
    let pitch_units = trunc_i32_f64(f64::from(fb_pitch) * ow_core::units::ROTATOR_UNITS_PER_DEGREE);
    ([0.0, 0.0, fb_dz], Rotator::new(pitch_units, 0, 0))
}

/// Fit an estimated reared silhouette between the fully extended letterbox bars, using the same
/// vertical projection as the scene. Cuts directly to `fit` (`~852-960 uu` at `50° -> 45°` VFOV,
/// matching `InterpData_1` `Camera2`) so bosses triggered from across the arena never stay washed
/// out in distant `HeightFog`. The padding (`0.085`), reared height multiplier (`2.65x`),
/// `+12°` hero-left azimuth orbit, right NDC offset (`0.24`), and eye height (`0.56 * height`) are
/// UNVERIFIED host estimates. This changes neither the actor transform nor the pawn's aim.
fn title_view(mut view: ViewPose, actor: &StoryActorDrawInstance, fov: f64) -> ViewPose {
    let [x, y, z] = actor.feet_pos_uu;
    let dx = f64::from(x) - f64::from(view.eye[0]);
    let dy = f64::from(y) - f64::from(view.eye[1]);
    let distance = sqrt_f64(dx * dx + dy * dy);
    if !distance.is_finite() || distance < 0.01 || !z.is_finite() {
        return view;
    }
    let scale_mul = if actor.scale_mul.is_finite() {
        f64::from(actor.scale_mul.max(1.0))
    } else {
        1.0
    };
    let height = f64::from(actor.archetype.capsule_height_uu()) * scale_mul * TITLE_CARD_REARED_HEIGHT_MUL;
    let frame_fraction =
        1.0 - 2.0 * (f64::from(crate::overlay::BOSS_BAR_FRACTION) + TITLE_CARD_FRAME_PADDING);
    let tan_half = tan_f64(vertical_fov_deg_for_render(fov).to_radians() * 0.5);
    if !tan_half.is_finite() || tan_half <= 1e-6 || !frame_fraction.is_finite() || frame_fraction <= 0.0 {
        return view;
    }
    let fit = height / (2.0 * frame_fraction * tan_half);
    if !fit.is_finite() {
        return view;
    }
    let back_dist = fit;
    let ux = dx / distance;
    let uy = dy / distance;
    let az = TITLE_CARD_AZIMUTH_OFFSET_DEG.to_radians();
    let (sa, ca) = (ow_core::num::sin_f64(az), ow_core::num::cos_f64(az));
    let rx = ux * ca - uy * sa;
    let ry = ux * sa + uy * ca;
    let next_eye = [
        (f64::from(x) - rx * back_dist) as f32,
        (f64::from(y) - ry * back_dist) as f32,
        z + (height * TITLE_CARD_EYE_HEIGHT_FRACTION) as f32,
    ];
    if !next_eye.iter().all(|c| c.is_finite()) {
        return view;
    }
    let horiz_fov = if fov.is_finite() {
        fov.clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG)
    } else {
        PLAY_DEFAULT_FOV_DEG
    };
    let aim_left = ow_core::num::atan_f64(
        TITLE_CARD_HERO_RIGHT_NDC * tan_f64(horiz_fov.to_radians() * 0.5),
    );
    let (sl, cl) = (ow_core::num::sin_f64(-aim_left), ow_core::num::cos_f64(-aim_left));
    let look_x = rx * cl - ry * sl;
    let look_y = rx * sl + ry * cl;
    view.eye = next_eye;
    view.rotation = frame::direction_to_rotator([look_x as f32, look_y as f32, 0.0]);
    view
}

impl Drawer for PlayDrawer {
    fn window_size(&self) -> Option<(u32, u32)> {
        self.window
    }

    fn attach(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Result<(), String> {
        let started = Instant::now();
        let plan = self.plan.take().ok_or("the scene is attached already")?;
        let mut textures = self.textures.take().ok_or("the scene is attached already")?;
        let mut gpu_textures = self.gpu_textures.take();
        let post_process_lut = self.post_process_lut.take();
        let owtx_cache = crate::render::GpuTextureDiskCache::default_dir().and_then(|dir| {
            let stamps = self
                .cooked
                .as_deref()
                .map(collect_cooked_tfc_source_stamps)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(crate::render::GpuTextureDiskCache::discover_install_source_stamps);
            (!stamps.is_empty()).then(|| (crate::render::GpuTextureDiskCache::at_dir(dir), stamps))
        });
        let used_owtx_cache = owtx_cache.is_some();
        // Calibrate `Menumap`'s shadowed canyon indirect bounce and daylight tonemapping so the
        // home screen opens in bright, crisp Pandora daylight (lifting Menumap's near-black
        // `lower_brightness = 0.1` ground bounce and `tonemap_scale = 1.0 / desat = 0.20`
        // bounded volume without clipping the sky; **UNVERIFIED** host calibration).
        if is_front_end_menu_map(&self.map_name) {
            if let Some((raw_u, raw_l)) = self.lighting.fog.raw_sky {
                let lifted_u = [
                    raw_u[0].max(0.55),
                    raw_u[1].max(0.62),
                    raw_u[2].max(0.76),
                ];
                let lifted_l = [
                    raw_l[0].max(0.62),
                    raw_l[1].max(0.54),
                    raw_l[2].max(0.46),
                ];
                self.lighting.fog.raw_sky = Some((lifted_u, lifted_l));
            }
            if let Some(pp) = self.post_process.as_mut() {
                pp.tonemapper_scale = pp.tonemapper_scale.max(1.55);
                pp.desaturation = pp.desaturation.min(0.06);
                if pp.rim_shader_color.is_none() {
                    pp.rim_shader_color = Some([0.47, 0.59, 0.83]);
                }
            }
            if self.lighting.rim_color().is_none() {
                self.lighting = self.lighting.with_rim_color(Some([0.47, 0.59, 0.83]));
            }
            if self.ambient_vfx.is_none() {
                let mut vfx = Self::menumap_waterfall_ambient_vfx();
                vfx.step(1.25);
                self.ambient_vfx = Some(vfx);
            }
        }
        let mut renderer = if let Some(gpu_textures) = &mut gpu_textures {
            if let Some((ref cache, ref stamps)) = owtx_cache {
                SceneRenderer::new_with_gpu_textures_with_cache(
                    device,
                    queue,
                    format,
                    &plan,
                    self.lighting,
                    gpu_textures,
                    cache,
                    stamps,
                    None,
                )?
            } else {
                SceneRenderer::new_with_gpu_textures(
                    device,
                    queue,
                    format,
                    &plan,
                    self.lighting,
                    gpu_textures,
                )?
            }
        } else {
            SceneRenderer::new(device, queue, format, &plan, self.lighting, &mut textures)?
        };
        // Spawn background `UI_Mission.MissionInterface` SWF extraction off-thread so interactive
        // mission turn-ins display real BL2 Scaleform with zero Frame 1 cost (Wave 6 W6-11 / W6-9).
        if self.mission_turn_in.is_some()
            && self.mission_turn_in_swf_rx.is_none()
            && self.mission_turn_in_bundle.is_none()
            && self.ui.is_some()
            && let Some(cooked_dir) = self.cooked.clone()
        {
            let (tx, rx) = std::sync::mpsc::channel();
            if std::thread::Builder::new()
                .name("ow-mission-turnin-swf".into())
                .spawn(move || {
                    let res = crate::missions_movie::prepare_mission_turnin_swf_bundle(&cooked_dir)
                        .map_err(|e| e.to_string());
                    let _ = tx.send(res);
                })
                .is_ok()
            {
                self.mission_turn_in_swf_rx = Some(rx);
            }
        }
        let profile_startup = std::env::var_os("OPENWILLOW_PROFILE_STARTUP")
            .is_some_and(|v| !v.is_empty() && v != "0");
        if profile_startup {
            eprintln!(
                "[STARTUP_PROFILE] STAGE gpu_scene_upload_ms={} (owtx_cache={})",
                ow_core::fmt::fmt_f(started.elapsed().as_secs_f64() * 1000.0, 2),
                used_owtx_cache,
            );
        }
        // Release CPU DrawPlan buffers immediately after static mesh upload; keep `gpu_textures`
        // alive across terrain upload so `TerrainRenderer::from_meshes_with_gpu_textures_and_normals`
        // uploads native BC1/BC3 terrain diffuse + cooked companion normal maps, then drop immediately!
        drop(plan);
        let t_pp = Instant::now();
        // Auto-wire real GPU DeviceType (honoring OW_GPU_PROFILE) before initial dynamic-light upload.
        if self.adapter_device_type.is_none()
            && let Some(detected) = crate::app::attaching_adapter_device_type()
        {
            self.adapter_device_type = Some(resolve_effective_device_type_from_env(detected));
        }
        if let Some(effective) = self.adapter_device_type {
            renderer.configure_for_device_type(effective);
            self.emit_gpu_profile_notice_once(effective);
        }
        let pp = self.post_process.clone().unwrap_or_default();
        if self.lighting.rim_color().is_none()
            && let Some(rim) = pp.rim_shader_color
        {
            self.lighting = self.lighting.with_rim_color(Some(rim));
            if self.base_rim_color.is_none() {
                self.base_rim_color = self.lighting.rim_color();
            }
        }
        renderer.set_post_process(device, queue, pp, post_process_lut.as_ref());
        drop(post_process_lut);
        if !self.dynamic_lights.is_empty() {
            renderer.set_dynamic_lights(queue, &self.dynamic_lights);
        }
        let pp_ms = t_pp.elapsed().as_secs_f64() * 1000.0;
        let t_terrain = Instant::now();
        let scene_fmt = renderer.scene_color_format();
        let initial_light_cap = renderer.max_dynamic_lights();
        let initial_twilight = self.lighting.fog.sky_twilight_weight.clamp(0.0, 1.0);
        let terrain_meshes = std::mem::take(&mut self.terrain_meshes);
        let (uploaded_terrain_meshes, uploaded_terrain_tris, uploaded_terrain_normals) =
            if !terrain_meshes.is_empty() {
                let mut terrain = Self::upload_terrain_with_gpu_textures_and_normals(
                    device,
                    queue,
                    scene_fmt,
                    &terrain_meshes,
                    gpu_textures.as_mut(),
                    &mut textures,
                    &self.terrain_layer_normal_overrides,
                )
                .map_err(|e| format!("uploading terrain: {e}"))?;
                terrain.set_twilight_weight(initial_twilight);
                if !self.dynamic_lights.is_empty() {
                    let _ = terrain.set_dynamic_lights_capped(
                        queue,
                        &self.dynamic_lights,
                        initial_light_cap,
                    );
                }
                let stats = terrain.stats();
                renderer.set_terrain(Some(terrain));
                (stats.meshes, stats.triangles, stats.normal_maps_uploaded)
            } else {
                (0, 0, 0)
            };
        self.uploaded_terrain_normal_maps = uploaded_terrain_normals;
        drop(terrain_meshes);
        drop(gpu_textures);
        let terrain_ms = t_terrain.elapsed().as_secs_f64() * 1000.0;
        let bsp_batches = std::mem::take(&mut self.bsp_batches);
        let bsp_materials = std::mem::take(&mut self.bsp_materials);
        let (uploaded_bsp_batches, uploaded_bsp_tris) = if !bsp_batches.is_empty() {
            let textures_ref = &mut textures;
            let mut bsp = BspRenderer::from_batches(
                device,
                queue,
                scene_fmt,
                &bsp_batches,
                |mat_path| {
                    let paths = mat_path.and_then(|p| bsp_materials.get(p));
                    resolve_bsp_material_input(paths, textures_ref)
                },
            )
            .map_err(|e| format!("uploading BSP: {e}"))?;
            if !self.dynamic_lights.is_empty() {
                let _ = bsp.set_dynamic_lights_capped(queue, &self.dynamic_lights, initial_light_cap);
            }
            let count = bsp.batch_count();
            let tris = bsp.triangle_count();
            self.bsp_renderer = Some(bsp);
            (count, tris)
        } else {
            self.bsp_renderer = None;
            (0, 0)
        };
        drop(bsp_batches);
        drop(bsp_materials);
        // Release the remaining CPU texture decoder closure (and its captured DefStore/Scene/MaterialLibrary/
        // SceneLighting/pillar/FT buffers) immediately before the first gameplay frame!
        drop(textures);
        let t_arms = Instant::now();
        if let Some(arms) = &mut self.arms {
            arms.attach_with_queue(device, queue, scene_fmt)?;
        }
        if let Some(weapons) = &mut self.weapons {
            weapons.attach(device, queue, scene_fmt)?;
        }
        if let Ok(mut vfx) = VfxRenderer::new(device, scene_fmt) {
            if let Some(textures) = self.pending_weather_textures.take() {
                let _ = vfx.upload_cooked_weather_textures(device, queue, &textures);
            }
            self.vfx_renderer = Some(vfx);
        }
        self.dynamic_3d_props = Some(Dynamic3dPropRenderer::new(device, scene_fmt));
        if let Some(pawns) = &mut self.pawns {
            pawns.attach(device, scene_fmt)?;
        }
        let arms_weap_vfx_ms = t_arms.elapsed().as_secs_f64() * 1000.0;
        let t_ui = Instant::now();
        if let Some(ui) = &mut self.ui {
            if let Some(effective) = self.adapter_device_type {
                ui.set_integrated_gpu(is_integrated_or_cpu_device(effective));
            }
            let initial_size = self.window.unwrap_or(crate::ui::DEFAULT_VIEWPORT_SIZE);
            ui.attach(device, queue, format, initial_size)?;
            // Pre-warm map boss title cards asynchronously so first boss intro has zero hitch.
            if !self.map_name.is_empty() && !is_front_end_menu_map(&self.map_name) {
                let _ = ui.start_background_titlecard_prewarm(&self.map_name);
            }
        }
        let ui_attach_ms = t_ui.elapsed().as_secs_f64() * 1000.0;
        if profile_startup {
            eprintln!(
                "[STARTUP_PROFILE] STAGE attach_sub_ms pp={} terrain={} arms_weap_vfx={} ui_attach={}",
                ow_core::fmt::fmt_f(pp_ms, 2),
                ow_core::fmt::fmt_f(terrain_ms, 2),
                ow_core::fmt::fmt_f(arms_weap_vfx_ms, 2),
                ow_core::fmt::fmt_f(ui_attach_ms, 2),
            );
        }
        self.format = Some(format);
        let mut report = self.report.borrow_mut();
        report.draw.upload_time = started.elapsed();
        report.draw.upload = renderer.upload;
        report.draw.draw_calls = renderer.draw_calls();
        report.draw.blended_instances = renderer.blended_instances();
        report.draw.terrain_meshes = uploaded_terrain_meshes;
        report.draw.terrain_triangles = uploaded_terrain_tris;
        report.draw.bsp_batches = uploaded_bsp_batches;
        report.draw.bsp_triangles = uploaded_bsp_tris;
        report.draw.dynamic_lights = renderer.dynamic_light_count();
        if let Some(sc) = self.dynamic_actors_scene.as_ref() {
            let _ = renderer.register_dynamic_actors_from_scene(sc);
            renderer.reset_actor_visibility();
            for (path, visible) in &self.replay_visibility_overrides {
                let _ = resolve_and_apply_actor_visibility(&mut renderer, Some(sc), path, *visible);
            }
        }
        if self.pending_visibility_reset {
            renderer.reset_actor_visibility();
            self.pending_visibility_reset = false;
        }
        if !self.pending_visibility_overrides.is_empty() {
            let queued = std::mem::take(&mut self.pending_visibility_overrides);
            for (path, visible) in queued {
                let _ = resolve_and_apply_actor_visibility(
                    &mut renderer,
                    self.dynamic_actors_scene.as_ref(),
                    &path,
                    visible,
                );
            }
        }
        self.renderer = Some(renderer);
        self.overlay = Some(crate::overlay::Overlay::new(device, format));
        // Initialize translucent screen-space `Part_VoG_Echo` Angel/Lilith hologram pass with
        // cooked `Echo_Masks`, `electric_light`, and `Tex_StaticAngelMonitor` when BL2 packages
        // are available, falling back cleanly to procedural stand-ins (Wave 5 P5-01 / P5-19).
        if let Some(cooked_dir) = self.cooked.as_deref()
            && let Some(install_root) = cooked_dir.parent().and_then(Path::parent)
        {
            self.angel_vog_state.set_movies_root(install_root);
        }
        if self.angel_vog_assets.is_none()
            && let Some(cooked_dir) = self.cooked.as_deref()
            && let Ok(assets) = ow_assets::vog_assets::extract_vog_echo_assets(cooked_dir)
        {
            self.angel_vog_state.apply_assets(&assets);
            self.angel_vog_assets = Some(assets);
        }
        let mut vog_pass = crate::angel_vog::AngelVogPass::new(
            device,
            queue,
            format,
            self.angel_vog_assets.as_ref(),
        );
        vog_pass.set_live_overrides(self.live_angel_overrides);
        self.angel_vog_pass = Some(vog_pass);
        if let Some(arms) = self.arms.as_mut() {
            arms.set_player_view_offset(self.live_viewmodel_offset_xyz);
        }
        // Auto-start background cooked 3D story actor cast loading if not already spawned in `main.rs`
        // (lane STORY-C3 + `MENUMAP-EXACT-1` background Claptrap on `Menumap`; UNVERIFIED).
        if self.story_cast_handle.is_none()
            && !self.story_actors.is_loading()
            && self.story_actors.loaded_archetype_count() == 0
            && !self.map_name.is_empty()
            && let Some(cooked_dir) = self.cooked.as_deref()
        {
            if is_front_end_menu_map(&self.map_name) {
                self.story_cast_handle = Some(crate::story_actors::spawn_story_cast_loader(
                    cooked_dir.to_path_buf(),
                    self.map_name.clone(),
                    vec![ow_assets::story_cast::StoryActorArchetype::Claptrap],
                ));
            } else {
                self.story_actors.start_background_load(cooked_dir, &self.map_name);
            }
        }
        // Spawn background extractor for environment `SkeletalMeshActor` placements (den holes,
        // cloth/banners), `Skel_BullymongPile` SM3 materials, cooked `ClaptrapEye`, and 3D
        // `AkAmbientSound` emitters with zero Frame 1 stall.
        if self.world_map_extras_handle.is_none()
            && !self.map_name.is_empty()
            && !is_front_end_menu_map(&self.map_name)
            && let Some(cooked_dir) = self.cooked.clone()
        {
            let exclude_positions: Vec<[f32; 3]> = self
                .pending_loot_container_updates
                .iter()
                .map(|u| u.pos)
                .collect();
            self.world_map_extras_handle = Some(spawn_world_map_extras_loader(
                cooked_dir,
                self.map_name.clone(),
                exclude_positions,
            ));
        }
        if self.inventory_prewarm_enabled
            && self.prewarm_maya_rx.is_none()
            && self.prewarm_startup_rx.is_none()
            && let Some(cooked_dir) = self.cooked.clone()
        {
            let maya_cfg = self.maya_stage_config;
            let (maya_tx, maya_rx) = mpsc::channel();
            let (startup_tx, startup_rx) = mpsc::channel();
            match std::thread::Builder::new()
                .name("ow-inv-prewarm".to_string())
                .spawn(move || {
                    let _ = maya_tx.send(PreparedMayaAssets::load_cpu(&cooked_dir, &maya_cfg));
                    let _ = startup_tx.send(PrewarmedStartupContext::open_startup(&cooked_dir));
                }) {
                Ok(_) => {
                    self.prewarm_maya_rx = Some(maya_rx);
                    self.prewarm_startup_rx = Some(startup_rx);
                }
                Err(err) => {
                    eprintln!("play: failed to spawn ow-inv-prewarm thread ({err}); using lazy inventory load");
                }
            }
        }
        Ok(())
    }

    /// Routes pointer events into Front-End, Pause Menu, Fast Travel, Vending Machine, or Inventory UI hit-testers
    /// while open (zero cost during closed gameplay; Wave 2 / WAB-INT, AI-assisted (Antigravity / Gemini 4 Neon)).
    fn window_event(&mut self, event: &winit::event::WindowEvent) {
        use winit::event::{ElementState, MouseButton, WindowEvent};
        if let WindowEvent::KeyboardInput { event: key_ev, .. } = event
            && key_ev.state == ElementState::Pressed
            && !key_ev.repeat
            && matches!(
                key_ev.physical_key,
                winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::F9)
            )
        {
            self.request_live_tune_snapshot(None);
            return;
        }
        if self.front_end_menu.is_some()
            || self.pause_menu.is_some()
            || self.fast_travel_menu.is_some()
            || self.vendor_ui.is_some()
        {
            // When Track 1's real `UI_Lobby_LoadCharacter.LoadCharacter` SWF is open for
            // `[C] Select Character` / `SELECT CHARACTER`, route all keyboard/mouse input
            // directly into `LoadCharacterMovieStage`.
            if self.front_end_menu.as_ref().is_some_and(|fe| {
                fe.open && fe.page == crate::pause_movie::FrontEndPage::SelectCharacter
            }) && self
                .ui
                .as_ref()
                .is_some_and(WindowedUiLayer::is_load_character_open)
            {
                let outcome = self
                    .ui
                    .as_mut()
                    .and_then(|u| u.handle_load_character_window_event(event));
                if let (Some(outcome), Some(bridge)) = (outcome, self.action_bridge.as_ref()) {
                    if let Some(u) = self.ui.as_mut() {
                        u.close_load_character();
                    }
                    super::set_load_character_active(bridge, false);
                    match outcome {
                        crate::load_character_movie::LoadCharacterOutcome::Cancelled => {
                            bridge.push_front_end_action(FrontEndMenuAction::BackToMain);
                        }
                        crate::load_character_movie::LoadCharacterOutcome::Selected(entry) => {
                            if entry.is_create_new() {
                                bridge.push_front_end_action(FrontEndMenuAction::StartNewGame {
                                    class: entry.class,
                                });
                            } else {
                                super::push_loaded_character_selection(bridge, entry);
                            }
                        }
                    }
                }
                return;
            }
            match event {
                WindowEvent::KeyboardInput { event: key_ev, .. }
                    if key_ev.state == ElementState::Pressed
                        && self.front_end_menu.is_some() =>
                {
                    if let (Some(fe_state), Some(bridge)) =
                        (self.front_end_menu.as_ref(), self.action_bridge.as_ref())
                    {
                        match key_ev.physical_key {
                            winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::KeyN)
                                if !key_ev.repeat
                                    && fe_state.page == crate::pause_movie::FrontEndPage::Main =>
                            {
                                bridge.push_front_end_action(
                                    FrontEndMenuAction::CycleNetworkMode,
                                );
                            }
                            winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::KeyM)
                                if !key_ev.repeat
                                    && fe_state.page == crate::pause_movie::FrontEndPage::Main =>
                            {
                                bridge.push_front_end_action(FrontEndMenuAction::OpenMods);
                            }
                            winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::KeyQ)
                                if fe_state.page == crate::pause_movie::FrontEndPage::Main =>
                            {
                                super::push_menumap_orbit_delta(bridge, -6.0, 0.0);
                            }
                            winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::KeyE)
                                if fe_state.page == crate::pause_movie::FrontEndPage::Main =>
                            {
                                super::push_menumap_orbit_delta(bridge, 6.0, 0.0);
                            }
                            _ => {}
                        }
                    }
                }
                WindowEvent::CursorMoved { position, .. } => {
                    if position.x.is_finite() && position.y.is_finite() {
                        let px = position.x as f32;
                        let py = position.y as f32;
                        let prev_drag = self.menumap_drag_last_pos;
                        self.last_cursor_physical_pos = Some((px, py));
                        if self.menumap_orbit_dragging {
                            self.menumap_drag_last_pos = Some((px, py));
                            if let (Some((lx, ly)), Some(bridge)) =
                                (prev_drag, self.action_bridge.as_ref())
                            {
                                let dx = (px - lx).clamp(-120.0, 120.0);
                                let dy = (py - ly).clamp(-120.0, 120.0);
                                if dx.abs() > 0.01 || dy.abs() > 0.01 {
                                    // Host manual orbit drag sensitivity (`0.25 deg/px` yaw,
                                    // `0.12 deg/px` pitch; **UNVERIFIED** in running game).
                                    super::push_menumap_orbit_delta(
                                        bridge,
                                        dx * 0.25,
                                        -dy * 0.12,
                                    );
                                }
                            }
                        }
                        let viewport = self.size.or(self.window).unwrap_or((1280, 720));
                        let in_bounds = viewport.0 > 0
                            && viewport.1 > 0
                            && px >= 0.0
                            && py >= 0.0
                            && px <= viewport.0 as f32
                            && py <= viewport.1 as f32;
                        if in_bounds && let Some(bridge) = self.action_bridge.as_ref() {
                            let norm_x = px / viewport.0 as f32;
                            let norm_y = py / viewport.1 as f32;
                            if let Some(ref mut fe_state) = self.front_end_menu {
                                if fe_state.page == crate::pause_movie::FrontEndPage::Options
                                    && let Some(ref mut opts_state) = self.front_end_options_menu
                                {
                                    if let Some(idx) = self
                                        .ui
                                        .as_ref()
                                        .filter(|u| u.is_bl2_options_ready() || u.is_bl2_pause_ready())
                                        .and_then(|u| {
                                            u.handle_options_hover(norm_x, norm_y, opts_state)
                                        })
                                    {
                                        bridge.set_front_end_hover(idx);
                                    }
                                } else if let Some(idx) = self
                                    .ui
                                    .as_ref()
                                    .filter(|u| u.is_bl2_pause_ready())
                                    .and_then(|u| u.handle_front_end_hover(norm_x, norm_y, fe_state))
                                {
                                    bridge.set_front_end_hover(idx);
                                }
                            } else if self.pause_menu.is_some()
                                && self.pause_options_open
                                && let Some(ref mut opts_state) = self.pause_options_menu
                            {
                                if let Some(idx) = self
                                    .ui
                                    .as_ref()
                                    .filter(|u| u.is_bl2_options_ready() || u.is_bl2_pause_ready())
                                    .and_then(|u| u.handle_options_hover(norm_x, norm_y, opts_state))
                                {
                                    bridge.set_front_end_hover(idx);
                                }
                            } else if self.pause_menu.is_none()
                                && let Some(ref mut ft_state) = self.fast_travel_menu
                                && let Some(
                                    FastTravelClickTarget::LocationRow(idx)
                                    | FastTravelClickTarget::MapPin(idx),
                                ) = self
                                    .ui
                                    .as_mut()
                                    .filter(|u| u.is_bl2_fast_travel_ready())
                                    .and_then(|u| {
                                        u.handle_fast_travel_hover(norm_x, norm_y, ft_state)
                                    })
                            {
                                bridge.set_fast_travel_hover(idx);
                            }
                        }
                    }
                }
                WindowEvent::Focused(false) => {
                    self.last_cursor_physical_pos = None;
                    self.menumap_orbit_dragging = false;
                    self.menumap_drag_last_pos = None;
                }
                WindowEvent::MouseInput {
                    state: ElementState::Released,
                    button: MouseButton::Right | MouseButton::Left,
                    ..
                } => {
                    self.menumap_orbit_dragging = false;
                    self.menumap_drag_last_pos = None;
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Right,
                    ..
                } if self.front_end_menu.as_ref().is_some_and(|fe| {
                    fe.page == crate::pause_movie::FrontEndPage::Main
                }) => {
                    self.menumap_orbit_dragging = true;
                    self.menumap_drag_last_pos = self.last_cursor_physical_pos;
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
                    let viewport = self.size.or(self.window).unwrap_or((1280, 720));
                    if viewport.0 > 0
                        && viewport.1 > 0
                        && let Some((px, py)) = self.last_cursor_physical_pos
                        && px.is_finite()
                        && py.is_finite()
                        && px >= 0.0
                        && py >= 0.0
                        && px <= viewport.0 as f32
                        && py <= viewport.1 as f32
                        && let Some(bridge) = self.action_bridge.as_ref()
                    {
                        let norm_x = px / viewport.0 as f32;
                        let norm_y = py / viewport.1 as f32;
                        if let Some(ref mut fe_state) = self.front_end_menu {
                            if fe_state.page == crate::pause_movie::FrontEndPage::Options
                                && let Some(ref mut opts_state) = self.front_end_options_menu
                            {
                                if let Some(action) = self
                                    .ui
                                    .as_ref()
                                    .filter(|u| u.is_bl2_options_ready() || u.is_bl2_pause_ready())
                                    .and_then(|u| {
                                        u.handle_options_click(norm_x, norm_y, opts_state)
                                    })
                                {
                                    super::push_front_end_options_action(bridge, action);
                                }
                            } else if let Some(action) = self
                                .ui
                                .as_ref()
                                .filter(|u| u.is_bl2_pause_ready())
                                .and_then(|u| u.handle_front_end_click(norm_x, norm_y, fe_state))
                            {
                                bridge.push_front_end_action(action);
                            } else if norm_x > 0.45
                                && fe_state.page == crate::pause_movie::FrontEndPage::Main
                            {
                                // Dragging on the right 55% 3D viewport orbits `Menumap`'s camera.
                                self.menumap_orbit_dragging = true;
                                self.menumap_drag_last_pos = Some((px, py));
                            }
                        } else if let Some(ref pause_state) = self.pause_menu {
                            if self.pause_options_open
                                && let Some(ref mut opts_state) = self.pause_options_menu
                            {
                                if let Some(action) = self
                                    .ui
                                    .as_ref()
                                    .filter(|u| u.is_bl2_options_ready() || u.is_bl2_pause_ready())
                                    .and_then(|u| {
                                        u.handle_options_click(norm_x, norm_y, opts_state)
                                    })
                                {
                                    super::push_front_end_options_action(bridge, action);
                                }
                            } else {
                                // Never fall through to invisible centered fallback hitboxes when native
                                // Scaleform `TitleMenusClik` is rendering the Pause Menu.
                                let bl2_pause_ready =
                                    self.ui.as_ref().is_some_and(WindowedUiLayer::is_bl2_pause_ready);
                                let hit = if bl2_pause_ready {
                                    self.ui
                                        .as_ref()
                                        .and_then(|u| u.handle_pause_click(norm_x, norm_y, pause_state))
                                } else {
                                    crate::overlay::hit_test_pause_menu_overlay(
                                        viewport.0,
                                        viewport.1,
                                        px,
                                        py,
                                        pause_state,
                                    )
                                };
                                if let Some(idx) = hit {
                                    bridge.push_pause_click(idx);
                                }
                            }
                        } else if let Some(ref mut ft_state) = self.fast_travel_menu
                            && let Some(action) = self
                                .ui
                                .as_mut()
                                .filter(|u| u.is_bl2_fast_travel_ready())
                                .and_then(|u| u.handle_fast_travel_click(norm_x, norm_y, ft_state))
                        {
                            bridge.push_fast_travel_action(action);
                        } else if self.vendor_ui.is_some()
                            && let Some(action) = self
                                .ui
                                .as_ref()
                                .filter(|u| u.is_bl2_vendor_ready())
                                .and_then(|u| u.handle_vendor_click(norm_x, norm_y))
                        {
                            bridge.push_vendor_click(action);
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        if self.inventory_ui.is_some() {
            self.handle_inventory_window_event(event);
        }
    }

    fn snapshot(&mut self, snapshot: &Snapshot) {
        // The controller publishes the one-shot phase and clock in the actor
        // pose. Never infer it from being unarmed or from HUD visibility.
        let wake = snapshot.story_actors.iter()
            .find(|a| a.visible && a.anim_role == StoryAnimRole::IntroDig)
            .map(|a| a.anim_time_sec)
            .filter(|t| t.is_finite() && *t >= 0.0);
        self.active_wake_elapsed = wake;
        self.feel_offset = snapshot.weapon_feel_offset;
        self.footstep_surface = snapshot.footstep_surface;
        self.has_cooked_eye_rip_audio_authority = snapshot.has_cooked_eye_rip_audio_authority;
        self.eye_rip_color_scale = snapshot.eye_rip_color_scale;
        self.hide_rotating_fan = snapshot.hide_rotating_fan;
        self.world_skeletal_props
            .set_hide_rotating_fan(snapshot.hide_rotating_fan);
        let prev_eye_sparks_active = self.eye_sparks_active;
        self.eye_sparks_active = snapshot.eye_sparks_active;
        if snapshot.eye_sparks_active {
            self.hammerlock_eye_fix_dispatched = false;
        }
        self.last_dispatched_boss_sfx_events.clear();
        self.level_up_count = snapshot.level_up_count;
        self.pause_options_open = snapshot.pause_options_open;
        self.pause_options_menu = snapshot.pause_options_menu.clone();
        self.claptrap_eye_pickup_pose = snapshot.claptrap_eye_pickup_pose;
        if !snapshot.has_cooked_eye_rip_audio_authority {
            self.played_eye_rip_cinematic_events.clear();
        }
        self.pending_active_slot = snapshot.active_weapon_slot;
        if let Some(slot_idx) = snapshot.active_weapon_slot
            && let Some(weapons) = &mut self.weapons
        {
            weapons.set_active(slot_idx);
        }
        // Sync arms stance, manufacturer, ADS/walk blends, reload duration, and intro clock BEFORE
        // querying `active_intro_camera_delta_6dof()` so there is zero 1-frame camera-vs-arms lag.
        if let Some(arms) = &mut self.arms {
            arms.set_feel_offset(self.feel_offset);
            arms.set_sprinting(snapshot.player_sprinting);
            arms.set_weapon_manufacturer(snapshot.active_weapon_manufacturer.as_deref());
            arms.set_ads_blend(snapshot.active_ads_blend);
            arms.set_walk_blend(snapshot.active_walk_blend);
            arms.set_reload_duration_secs(snapshot.active_reload_duration_secs);
            if let Some(slot_idx) = snapshot.active_weapon_slot {
                arms.set_unarmed(false);
                if let Some(sync_slot) = snapshot
                    .loadout_slots_sync
                    .as_ref()
                    .and_then(|slots| slots.get(slot_idx))
                {
                    arms.set_weapon_family(sync_slot.weapon_type);
                } else if let Some(weapons) = &self.weapons
                    && weapons.slot_count() > 0
                {
                    arms.set_weapon_family(weapons.active_family());
                }
            } else if wake.is_some()
                || self.weapons.as_ref().is_some_and(|w| w.slot_count() == 0)
                || snapshot
                    .loadout_slots_sync
                    .as_ref()
                    .is_some_and(Vec::is_empty)
            {
                arms.set_unarmed(true);
            }
            if let Some(elapsed) = wake {
                arms.sync_unarmed_intro_time(elapsed);
            }
        }
        self.set_matinee_director_camera(snapshot.matinee_director_camera.clone());
        let current_bridge_key = self.action_bridge.as_ref().map(wave5_bridge_key);
        if current_bridge_key != self.last_kismet_bridge_key {
            self.kismet_camera_fade = None;
            self.live_matinee_fade_alpha = None;
            self.last_kismet_bridge_key = current_bridge_key;
        }
        let mut bridged_matinee_ak_events: Vec<String> = Vec::new();
        if let Some(kismet_pres) = self.action_bridge.as_ref().and_then(take_kismet_presentation) {
            self.set_kismet_camera_fade(kismet_pres.camera_fade);
            self.live_matinee_fade_alpha = kismet_pres.matinee_fade_alpha.map(sanitize_unit_f32);
            bridged_matinee_ak_events = kismet_pres.matinee_ak_events;
            if kismet_pres.reset_actor_visibility {
                self.pending_visibility_overrides.clear();
                self.replay_visibility_overrides.clear();
                self.pending_visibility_reset = true;
            }
            if !kismet_pres.visibility_overrides.is_empty() {
                for (path, visible) in kismet_pres.visibility_overrides {
                    let trimmed = path.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if self.replay_visibility_overrides.len() < MAX_DRAWER_VISIBILITY_QUEUE
                        || self.replay_visibility_overrides.contains_key(trimmed)
                    {
                        self.replay_visibility_overrides
                            .insert(trimmed.to_string(), visible);
                    }
                    if self.pending_visibility_overrides.len() >= MAX_DRAWER_VISIBILITY_QUEUE {
                        self.pending_visibility_overrides.remove(0);
                    }
                    self.pending_visibility_overrides
                        .push((trimmed.to_string(), visible));
                }
            }
        }
        self.last_bridged_matinee_ak_events = bridged_matinee_ak_events.clone();
        self.title_card_fov_deg = None;
        if let Some(mut view) = snapshot.view {
            if !view.fly {
                if let Some(director_cam) = self.matinee_director_camera.as_ref()
                    && let Some((matinee_view, matinee_fov)) =
                        view_from_director_camera(view, director_cam)
                {
                    self.title_card_fov_deg = matinee_fov;
                    view = matinee_view;
                } else if let Some(elapsed) = wake {
                    let (intro_delta_6dof, clip_duration) =
                        self.arms.as_ref().map_or((None, None), |arms| {
                            (
                                arms.active_intro_camera_delta_6dof(),
                                arms.unarmed_intro_duration_secs(),
                            )
                        });
                    let (pos_off, rot_off) = resolve_wake_camera_offset(
                        elapsed,
                        clip_duration,
                        intro_delta_6dof,
                        view.rotation.yaw,
                        snapshot.down_camera.eye_height_uu as f32,
                    );
                    view.eye[0] += pos_off[0];
                    view.eye[1] += pos_off[1];
                    view.eye[2] += pos_off[2];
                    view.rotation.pitch = view.rotation.pitch.wrapping_add(rot_off.pitch);
                    view.rotation.yaw = view.rotation.yaw.wrapping_add(rot_off.yaw);
                    view.rotation.roll = view.rotation.roll.wrapping_add(rot_off.roll);
                } else if let Some(card) = snapshot.boss_intro_card.as_ref()
                    && let Some(actor) = snapshot
                        .story_actors
                        .iter()
                        .find(|a| {
                            a.visible
                                && a.anim_role == StoryAnimRole::TitleCard
                                && a.archetype.is_boss()
                        })
                        .or_else(|| {
                            snapshot
                                .story_actors
                                .iter()
                                .find(|a| a.visible && a.anim_role == StoryAnimRole::TitleCard)
                        })
                {
                    let fov = title_card_fov_deg(card.progress);
                    self.title_card_fov_deg = Some(fov);
                    view = title_view(view, actor, fov);
                }
            }
            self.view = Some(view);
        }
        if let Some(arms) = &mut self.arms {
            let paused = snapshot.pause_menu.is_some() || snapshot.front_end_menu.is_some();
            if let Some(elapsed) = wake {
                self.arms_time = Duration::from_secs_f32(elapsed);
            } else if !paused {
                self.arms_time = self.arms_time.saturating_add(snapshot.sim_time.saturating_sub(self.vfx_sim_time));
            }
            arms.snapshot(self.view, self.arms_time);
            if let Some(action) = snapshot.arms_action {
                let res = if action == ArmsAction::Reload
                    && let Some(dur) = snapshot.active_reload_duration_secs
                {
                    arms.trigger_reload_with_duration(dur)
                } else {
                    arms.trigger_action(action)
                };
                if let Err(err) = res {
                    self.report.borrow_mut().arms_action_errors.push(err.to_string());
                }
            }
            // Cancel only the opening slot. A melee, sprint or weapon equip
            // started on the handoff frame must survive.
            if wake.is_none() && !paused && arms.is_unarmed() && arms.action() == ArmsAction::Equip
                && arms.active_action().slot.as_deref() == Some("native_unarmed_intro")
                && let Err(err) = arms.trigger_action(ArmsAction::Idle)
            {
                self.report.borrow_mut().arms_action_errors.push(err.to_string());
            }
        }
        self.active_ads_blend = if snapshot.active_ads_blend.is_finite() {
            snapshot.active_ads_blend.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.player_sprinting = snapshot.player_sprinting;
        if let Some(bridge) = self.action_bridge.as_ref()
            && let Some((rev, opts)) = read_wave5_user_options(bridge)
            && rev > self.last_applied_options_rev
        {
            self.last_applied_options_rev = rev;
            self.apply_user_options(&opts);
        }
        let vfx_dt = snapshot.sim_time.saturating_sub(self.vfx_sim_time).as_secs_f32();
        self.vfx_sim_time = snapshot.sim_time;
        let clamped_vfx_dt = if vfx_dt.is_finite() && vfx_dt > 0.0 {
            vfx_dt.min(0.25)
        } else {
            0.0
        };
        let camera_vel_uu_s = if let (Some(prev), Some(view)) = (self.last_ambient_cam_pos, self.view)
            && clamped_vfx_dt > 1e-4
        {
            let dx = view.eye[0] - prev[0];
            let dy = view.eye[1] - prev[1];
            let dz = view.eye[2] - prev[2];
            let jump_sq = dx * dx + dy * dy + dz * dz;
            if jump_sq.is_finite()
                && jump_sq <= WEATHER_CAM_TELEPORT_CLAMP_UU * WEATHER_CAM_TELEPORT_CLAMP_UU
            {
                [
                    (dx / clamped_vfx_dt).clamp(-4_000.0, 4_000.0),
                    (dy / clamped_vfx_dt).clamp(-4_000.0, 4_000.0),
                    (dz / clamped_vfx_dt).clamp(-4_000.0, 4_000.0),
                ]
            } else {
                [0.0; 3]
            }
        } else {
            [0.0; 3]
        };
        self.last_ambient_cam_pos = self.view.map(|v| v.eye);
        if let Some(ambient) = &mut self.ambient_vfx {
            let (vp_w, vp_h) = self
                .size
                .or(self.window)
                .unwrap_or(crate::ui::DEFAULT_VIEWPORT_SIZE);
            ambient.set_screen_splat_viewport_aspect(vp_w as f32 / vp_h.max(1) as f32);
            // Propagate indoor/outdoor weather exposure so snowfall stops cleanly inside
            // Claptrap's Place and resumes outdoors (Wave G2-2 P0-D9 / Wave A2-1).
            ambient.update_weather_exposure(clamped_vfx_dt, snapshot.weather_exposure);
            // Propagate live `ads_blend` so `VfxRenderer`'s `CameraViewFilter` keeps blizzard snow
            // clear of the crosshair and ADS sights (`220/420 uu` clear cone; Wave 5B P5-14 / P5-19).
            ambient.set_ads_blend(self.active_ads_blend);
            if clamped_vfx_dt > 0.0 {
                ambient.step_with_camera_velocity(clamped_vfx_dt, camera_vel_uu_s);
            } else {
                ambient.set_camera_velocity(camera_vel_uu_s);
            }
        }
        if clamped_vfx_dt > 0.0 {
            self.vfx_state.step(clamped_vfx_dt);
            // Spawn periodic electric cyan/gold sparks at Claptrap's damaged eye socket while
            // `Snapshot::eye_sparks_active` is true (Wave G2-2 P0-B5).
            if self.eye_sparks_active {
                self.eye_sparks_accum += clamped_vfx_dt;
                if self.eye_sparks_accum >= 0.14 {
                    self.eye_sparks_accum = 0.0;
                    if let Some(ct) = snapshot
                        .story_actors
                        .iter()
                        .find(|a| a.visible && a.archetype == ow_assets::story_cast::StoryActorArchetype::Claptrap)
                    {
                        let eye_world = [
                            ct.feet_pos_uu[0],
                            ct.feet_pos_uu[1],
                            ct.feet_pos_uu[2] + 54.0,
                        ];
                        let dir = [
                            ow_core::num::cos_f64(f64::from(ct.yaw_rad)) as f32,
                            ow_core::num::sin_f64(f64::from(ct.yaw_rad)) as f32,
                            0.25,
                        ];
                        let _ = self.vfx_state.spawn_crit_spark(eye_world, dir, VfxElement::Shock);
                    }
                }
            } else {
                self.eye_sparks_accum = 0.0;
            }
        }
        let audio_dt = match self.audio_sim_time.replace(snapshot.sim_time) {
            Some(prev) => {
                let raw = snapshot.sim_time.saturating_sub(prev).as_secs_f32();
                if raw.is_finite() && raw > 0.0 { raw.min(0.25) } else { 0.0 }
            }
            None => 0.0,
        };
        if let Some(audio) = &mut self.audio {
            audio.set_zone_music(snapshot.zone_music_track);
            // Propagate per-surface floor classification every frame so Snow / Ice / Metal / Wood
            // footsteps play their authentic Wwise switch (Wave G2-2 P1-D12).
            audio.set_footstep_surface(snapshot.footstep_surface);
            // Update bounded 3D `AkAmbientSound` spatial loop manager AND cooked `SoundVolumeManager`
            // (`WillowReplicatedAmbientSound` + `WwiseSoundVolume`) around the live listener, stopping
            // legacy `GlacialAmbience` whenever a non-empty cooked soundscape is active (Wave A2-1).
            let cooked_soundscape_active = self.soundscape_active
                || audio.sound_volume_manager().volume_count() > 0
                || audio.sound_volume_manager().replicated_sound_count() > 0;
            if cooked_soundscape_active {
                self.soundscape_active = true;
                if audio.stats().ambience_active {
                    let _ = audio.stop_ambience();
                }
            }
            if let Some(view) = self.view {
                let [fwd, right, _] = rotator_axes(view.rotation);
                let listener = crate::audio::SpatialAudioListener {
                    eye: [f64::from(view.eye[0]), f64::from(view.eye[1]), f64::from(view.eye[2])],
                    forward: fwd,
                    right,
                };
                let _ = audio.update_spatial_ambient_loops(&listener, audio_dt);
                if cooked_soundscape_active {
                    let _ = audio.update_sound_volumes(&listener, snapshot.weather_exposure, audio_dt);
                }
            }
            let cooked_eye_rip_auth = snapshot.has_cooked_eye_rip_audio_authority;
            // Play 3D spatial world/container Wwise SFX first so generic `ChestOpen` cues can be
            // suppressed whenever a per-archetype container open event actually played (zero double audio).
            let mut played_container_open_sfx = false;
            for sfx in &snapshot.story_world_sfx_events {
                let is_container_open =
                    crate::interact::LootContainerMeshHint::is_container_open_wwise_event(
                        sfx.event_name,
                    );
                let is_eye_rip_cin = sfx
                    .event_name
                    .to_ascii_lowercase()
                    .contains("claptrap_eye_stolen");
                let eye_rip_cin_key = if cooked_eye_rip_auth && is_eye_rip_cin {
                    let key = sfx.event_name.to_ascii_lowercase();
                    if self.played_eye_rip_cinematic_events.contains(&key) {
                        continue;
                    }
                    Some(key)
                } else {
                    None
                };
                let play_2d_cinematic = !is_container_open
                    && (sfx.is_cinematic_2d()
                        || crate::audio::is_cinematic_2d_event_name(sfx.event_name)
                        || self.matinee_director_camera.is_some());
                let played = if play_2d_cinematic {
                    audio.engine_mut().play_event(sfx.event_name, sfx.gain)
                } else if let Some(view) = self.view {
                    let [fwd, right, _] = rotator_axes(view.rotation);
                    let listener = crate::audio::SpatialAudioListener {
                        eye: [f64::from(view.eye[0]), f64::from(view.eye[1]), f64::from(view.eye[2])],
                        forward: fwd,
                        right,
                    };
                    let spatial_ok = audio.engine_mut().play_event_spatial(
                        sfx.event_name,
                        &[ow_assets::wwise::SWITCH_FIRST_PERSON],
                        &listener,
                        [
                            f64::from(sfx.position_uu[0]),
                            f64::from(sfx.position_uu[1]),
                            f64::from(sfx.position_uu[2]),
                        ],
                        sfx.gain,
                        sfx.max_distance_uu,
                    );
                    if spatial_ok {
                        true
                    } else if is_container_open {
                        // Single 2D fallback ONLY when 3D spatial playback returns `false`.
                        audio.engine_mut().play_event(sfx.event_name, sfx.gain)
                    } else {
                        false
                    }
                } else {
                    audio.engine_mut().play_event(sfx.event_name, sfx.gain)
                };
                if played && let Some(key) = eye_rip_cin_key {
                    self.played_eye_rip_cinematic_events.insert(key);
                }
                if played && is_container_open {
                    played_container_open_sfx = true;
                } else if !played && !cooked_eye_rip_auth {
                    // Respect `has_cooked_eye_rip_audio_authority`: never layer synthetic
                    // `BullymongIceSmash`/`GrabTear`/`Sparks` over `CookedEyeRipMatinee`'s mix!
                    let _ = audio.trigger_eye_rip_token(sfx.event_name);
                }
            }
            audio.sync_snapshot_with_options(snapshot, audio_dt, played_container_open_sfx);
            let now_s = snapshot.sim_time.as_secs_f64();
            let listener_pos = self.view.map(|v| v.eye);
            let world_has_chest_open = snapshot.world_audio_cues.contains(&WorldAudioCue::ChestOpen);
            let hud_tracks_level_up = snapshot.hud.as_ref().and_then(|h| h.exp_level).is_some();
            for &cue in &snapshot.extra_audio_cues {
                if self.soundscape_active && cue == PlayAudioCue::GlacialAmbience {
                    continue;
                }
                if matches!(
                    cue,
                    PlayAudioCue::ChestOpen
                        | PlayAudioCue::LootCrateOpen
                        | PlayAudioCue::LootLockerOpen
                        | PlayAudioCue::LootIcePileBreak
                ) && played_container_open_sfx
                {
                    continue;
                }
                if cue == PlayAudioCue::ChestOpen && world_has_chest_open {
                    continue;
                }
                if cue == PlayAudioCue::LevelUp && hud_tracks_level_up {
                    continue;
                }
                if cue.is_npc_voice() {
                    let _ = audio.try_play_npc_voice(cue, now_s, listener_pos);
                } else {
                    let _ = audio.trigger_cue(cue);
                }
            }
            if snapshot.world_audio_cues.iter().any(|c| {
                matches!(c, WorldAudioCue::VendorOpen | WorldAudioCue::VendorBuy)
            }) {
                let _ = audio.try_play_npc_voice(PlayAudioCue::NpcVoiceMarcus, now_s, listener_pos);
            }
            // Mark story VO ownership as soon as any story dialog is queued or active so
            // `resolve_live_echo_and_subtitle` uses `VoiceOverBus` as the sole authority.
            let story_vo_busy = !snapshot.story_dialog_requests.is_empty()
                || audio.engine().active_dialog().is_some()
                || audio.engine().has_pending_dialog_audio();
            if story_vo_busy {
                self.audio_saw_story_dialog = true;
            }
            // Drive Wwise ECHO / story VO dialog queue & VoiceOverBus cleanly without stalling
            // or injecting random NPC banter fallbacks (lane STORY-C3 / Phase 1A; UNVERIFIED).
            let _ = audio.engine_mut().tick_dialog(audio_dt);
            for req in &snapshot.story_dialog_requests {
                let _ = audio.engine_mut().enqueue_dialog(req.clone());
            }
            for matinee_ak in &bridged_matinee_ak_events {
                let trimmed = matinee_ak.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if crate::audio::is_vo_event_name(trimmed)
                    && audio
                        .engine()
                        .dialog_queue()
                        .is_event_active_queued_or_recent(Some(trimmed), None)
                {
                    continue;
                }
                let eye_rip_cin_key = if cooked_eye_rip_auth
                    && trimmed.to_ascii_lowercase().contains("claptrap_eye_stolen")
                {
                    let key = trimmed.to_ascii_lowercase();
                    if self.played_eye_rip_cinematic_events.contains(&key) {
                        continue;
                    }
                    Some(key)
                } else {
                    None
                };
                if audio.engine_mut().play_event(trimmed, 0.92)
                    && let Some(key) = eye_rip_cin_key
                {
                    self.played_eye_rip_cinematic_events.insert(key);
                }
            }
            self.report.borrow_mut().audio = Some(audio.stats());
        }
        // Synchronize screen-space Angel / Lilith `Part_VoG_Echo` hologram state from live Wwise
        // dialog / ECHO caller / subtitle and drive dynamic flipbook animation via real-time
        // `VoiceOverBus` RMS (Wave 5 P5-01 / Wave G2-2 P1-A6).
        {
            let paused_or_menu =
                snapshot.pause_menu.is_some() || snapshot.front_end_menu.is_some();
            let boss_card_active = snapshot.boss_intro_card.is_some();
            let (live_echo, live_sub, _) = if boss_card_active || snapshot.front_end_menu.is_some()
            {
                (None, None, None)
            } else {
                resolve_live_echo_and_subtitle(
                    self.audio.is_some(),
                    self.audio_saw_story_dialog,
                    self.audio.as_ref().and_then(|a| a.engine().active_dialog()),
                    self.audio.as_ref().is_some_and(|a| {
                        a.engine().has_pending_dialog_audio()
                            || a.engine().dialog_queue().pending_count() > 0
                    }),
                    snapshot.echo_caller.as_ref(),
                    snapshot
                        .dialog_subtitle
                        .as_ref()
                        .map(|sub| (sub.speaker.clone(), sub.line.clone())),
                )
            };
            let vog_speaker = live_echo
                .as_ref()
                .filter(|e| e.active)
                .map(|e| e.caller_name.as_str())
                .or_else(|| live_sub.as_ref().map(|(sp, _)| sp.as_str()));
            let active_dialog = self.audio.as_ref().and_then(|a| a.engine().active_dialog());
            match vog_speaker.and_then(crate::angel_vog::VogCaller::from_speaker_name) {
                Some(caller) => {
                    let live_vog_movie = crate::angel_vog::select_live_vog_movie_stem(
                        caller,
                        active_dialog.map(|line| line.speaker.as_str()),
                        active_dialog.and_then(|line| line.event_name.as_deref()),
                        snapshot.echo_vog_movie.as_deref(),
                    );
                    let movie_changed = live_vog_movie.is_some()
                        && self.angel_vog_state.requested_movie() != live_vog_movie.as_deref();
                    if self.angel_vog_state.active_caller() != Some(caller)
                        || !self.angel_vog_state.desired_visible()
                        || movie_changed
                    {
                        if let Some(movie_stem) = live_vog_movie {
                            self.angel_vog_state
                                .begin_call_with_movie(caller, None, movie_stem);
                        } else {
                            self.angel_vog_state.begin_call(caller, None);
                        }
                    }
                }
                None => {
                    if self.angel_vog_state.desired_visible() {
                        self.angel_vog_state.end_call();
                    }
                }
            }
            if !paused_or_menu {
                let vo_rms = self
                    .audio
                    .as_ref()
                    .map_or(0.0, PlayAudioBridge::voice_over_rms);
                self.angel_vog_state
                    .advance_with_voice_rms(clamped_vfx_dt, vo_rms);
            }
        }
        let phaselock_hand_world = self.view.map(|view| {
            let [fwd, right, up] = rotator_axes(view.rotation);
            [
                view.eye[0] + (fwd[0] * 28.0 - right[0] * 10.0 - up[0] * 8.0) as f32,
                view.eye[1] + (fwd[1] * 28.0 - right[1] * 10.0 - up[1] * 8.0) as f32,
                view.eye[2] + (fwd[2] * 28.0 - right[2] * 10.0 - up[2] * 8.0) as f32,
            ]
        });
        if let Some(orb) = snapshot.phaselock_orb {
            if self.vfx_state.phaselock_timeline_eval().is_some() {
                let _ = self
                    .vfx_state
                    .update_phaselock_timeline_target(orb.position, phaselock_hand_world);
            } else {
                self.vfx_state.set_phaselock_orb(Some(orb));
            }
            self.last_phaselock_orb_remaining = orb.remaining;
        } else {
            if self.last_phaselock_orb_remaining > 0.35
                && self.vfx_state.phaselock_timeline_eval().is_some()
            {
                let next_target = snapshot.enemy_health_bars.first().map(|bar| {
                    [
                        bar.world_head_pos[0],
                        bar.world_head_pos[1],
                        bar.world_head_pos[2] - 72.0,
                    ]
                });
                let _ = self
                    .vfx_state
                    .interrupt_phaselock_timeline_for_kill(next_target);
            } else if self.vfx_state.phaselock_timeline_eval().is_none() {
                self.vfx_state.set_phaselock_orb(None);
            }
            self.last_phaselock_orb_remaining = 0.0;
        }
        // Filter out ground/container pickup beams already drawn by `WorldPickupMeshLayer`'s lifted
        // cooked `Part_ItemLocatorStick` `LootBeamFxRenderer` so opened crate weapons never
        // double-draw a duplicate legacy spire through the weapon receiver (Wave 5A P5-08 / P5-19).
        let mut unmatched_legacy_beams =
            filter_unmatched_legacy_loot_beams(&snapshot.loot_beams, &snapshot.loot_pickups_3d);
        // Ensure the dropped 3D `ClaptrapEye` quest pickup always shows a cyan mission loot beam!
        if let Some((eye_pos, _)) = snapshot.claptrap_eye_pickup_pose {
            let already_has_beam = unmatched_legacy_beams.iter().any(|b| {
                let dx = b.position[0] - eye_pos[0];
                let dy = b.position[1] - eye_pos[1];
                let dz = b.position[2] - eye_pos[2];
                dx * dx + dy * dy + dz * dz < 48.0 * 48.0
            });
            if !already_has_beam {
                unmatched_legacy_beams.push(crate::loot::LootBeamVisual {
                    position: eye_pos,
                    color_rgb: [0.20, 0.88, 1.0],
                    height: 180.0,
                    radius: 4.0,
                    rarity_label: "Mission".to_string(),
                });
            }
        }
        self.vfx_state.set_loot_beams(&unmatched_legacy_beams);
        let active_muzzle = self.view.map(|view| {
            self.weapons.as_ref().map_or_else(
                || {
                    let [fwd, right, up] = rotator_axes(view.rotation);
                    [
                        view.eye[0] + (fwd[0] * 48.0 + right[0] * 11.0 - up[0] * 10.0) as f32,
                        view.eye[1] + (fwd[1] * 48.0 + right[1] * 11.0 - up[1] * 10.0) as f32,
                        view.eye[2] + (fwd[2] * 48.0 + right[2] * 11.0 - up[2] * 10.0) as f32,
                    ]
                },
                |w| w.active_muzzle_world(&view),
            )
        });
        if clamped_vfx_dt > 0.0 {
            self.transient_lights.step(clamped_vfx_dt);
        }
        if let Some((pos, rgb)) = snapshot.muzzle_light_flash {
            let _ = self.transient_lights.spawn_muzzle_flash(pos, rgb, 320.0, 0.075);
        } else if snapshot.shot.is_some_and(|s| s.this_frame)
            && let Some(muzzle) = active_muzzle
        {
            let rgb = vfx_element_light_rgb(snapshot.vfx_element_hint.unwrap_or(VfxElement::Kinetic));
            let _ = self.transient_lights.spawn_muzzle_flash(muzzle, rgb, 320.0, 0.075);
        }
        for &(center, elem, radius) in &snapshot.elemental_bursts {
            if !radius.is_finite() || radius <= 0.0 {
                continue;
            }
            let _ = self.transient_lights.spawn_elemental_burst(
                center,
                vfx_element_light_rgb(elem),
                radius.max(260.0),
                5.0,
                0.35,
            );
        }
        self.transient_lights
            .set_phaselock_orb_light(snapshot.phaselock_orb.map(|o| o.position));
        if !snapshot.shot_vfx.is_empty()
            && let Some(muzzle) = active_muzzle
        {
            let vfx_elem = snapshot.vfx_element_hint.unwrap_or(VfxElement::Kinetic);
            for ev in &snapshot.shot_vfx {
                if !self.vfx_state.spawn_elemental_shot_fx(
                    muzzle,
                    ev.end_point,
                    vfx_elem,
                    ev.primary_pellet,
                ) {
                    if ev.primary_pellet {
                        let flash_scale = match ev.weapon_family {
                            WeaponFamily::Shotgun | WeaponFamily::Launcher => 14.0,
                            WeaponFamily::AssaultRifle | WeaponFamily::SniperRifle => 11.0,
                            WeaponFamily::Pistol | WeaponFamily::Smg => 9.0,
                        };
                        self.vfx_state.spawn_muzzle_flash(muzzle, flash_scale);
                    }
                    self.vfx_state.spawn_tracer_default(muzzle, ev.end_point);
                    if let Some(normal) = ev.hit_normal {
                        let (surface, decal_kind) = classify_impact_surface_and_decal(
                            None,
                            snapshot.footstep_surface,
                            &self.map_name,
                        );
                        if vfx_elem != VfxElement::Kinetic {
                            let _ = self
                                .vfx_state
                                .spawn_elemental_impact(ev.end_point, normal, vfx_elem);
                        }
                        let _ = self
                            .vfx_state
                            .spawn_surface_impact(ev.end_point, normal, surface, None);
                        let _ = self
                            .vfx_state
                            .spawn_impact_decal(ev.end_point, normal, 8.5, decal_kind);
                    }
                } else if let Some(normal) = ev.hit_normal
                    && vfx_elem != VfxElement::Kinetic
                {
                    let _ = self
                        .vfx_state
                        .spawn_elemental_impact(ev.end_point, normal, vfx_elem);
                }
            }
        }
        let mut hammerlock_eye_fix_in_frame = false;
        let mut boom_cannon_fire_in_frame = false;
        for sfx in &snapshot.story_world_sfx_events {
            if sfx
                .event_name
                .eq_ignore_ascii_case(crate::audio::cues::HAMMERLOCK_EYE_FIX_SFX)
            {
                hammerlock_eye_fix_in_frame = true;
                self.hammerlock_eye_fix_dispatched = true;
                if !self
                    .last_dispatched_boss_sfx_events
                    .contains(&crate::audio::cues::HAMMERLOCK_EYE_FIX_SFX)
                {
                    self.last_dispatched_boss_sfx_events
                        .push(crate::audio::cues::HAMMERLOCK_EYE_FIX_SFX);
                }
                if sfx.position_uu.iter().all(|c| c.is_finite()) {
                    let _ = self.vfx_state.spawn_crit_spark(
                        sfx.position_uu,
                        [0.0, 0.0, 1.0],
                        VfxElement::Shock,
                    );
                }
            } else if sfx
                .event_name
                .eq_ignore_ascii_case(crate::audio::cues::BOOM_BEWM_CANNON_FIRE_SFX)
            {
                boom_cannon_fire_in_frame = true;
                if !self
                    .last_dispatched_boss_sfx_events
                    .contains(&crate::audio::cues::BOOM_BEWM_CANNON_FIRE_SFX)
                {
                    self.last_dispatched_boss_sfx_events
                        .push(crate::audio::cues::BOOM_BEWM_CANNON_FIRE_SFX);
                }
                if sfx.position_uu.iter().all(|c| c.is_finite()) {
                    let _ = self.vfx_state.spawn_muzzle_flash(sfx.position_uu, 28.0);
                    let _ = self.vfx_state.spawn_rocket_smoke_puff(
                        sfx.position_uu,
                        [0.0, 0.0, 1.0],
                        [0.24, 0.20, 0.16],
                    );
                }
            }
        }
        if prev_eye_sparks_active
            && !snapshot.eye_sparks_active
            && !self.hammerlock_eye_fix_dispatched
            && !hammerlock_eye_fix_in_frame
            && let Some(hl) = snapshot.story_actors.iter().find(|a| {
                a.visible
                    && a.archetype == ow_assets::story_cast::StoryActorArchetype::SirHammerlock
            })
        {
            let repair_pos = snapshot
                .story_actors
                .iter()
                .find(|a| {
                    a.visible && a.archetype == ow_assets::story_cast::StoryActorArchetype::Claptrap
                })
                .map_or(
                    [hl.feet_pos_uu[0], hl.feet_pos_uu[1], hl.feet_pos_uu[2] + 64.0],
                    |ct| [ct.feet_pos_uu[0], ct.feet_pos_uu[1], ct.feet_pos_uu[2] + 54.0],
                );
            let _ = self.dispatch_hammerlock_eye_fix(repair_pos);
        }
        let active_flynt_pose = snapshot
            .story_actors
            .iter()
            .find(|a| {
                a.visible
                    && a.archetype == ow_assets::story_cast::StoryActorArchetype::BossCaptainFlynt
                    && a.feet_pos_uu.iter().all(|c| c.is_finite())
                    && a.yaw_rad.is_finite()
            })
            .map(|a| {
                let fwd = [
                    ow_core::num::cos_f64(f64::from(a.yaw_rad)) as f32,
                    ow_core::num::sin_f64(f64::from(a.yaw_rad)) as f32,
                    0.0,
                ];
                (a.feet_pos_uu, fwd, a.anim_role)
            });
        let mut flynt_fire_wave_dispatched_this_frame = false;
        for &(center, elem, radius) in &snapshot.elemental_bursts {
            let near_flynt = elem == VfxElement::Fire
                && active_flynt_pose.is_some_and(|(flynt_pos, _, _)| {
                    let dx = f64::from(center[0]) - f64::from(flynt_pos[0]);
                    let dy = f64::from(center[1]) - f64::from(flynt_pos[1]);
                    let dz = f64::from(center[2]) - f64::from(flynt_pos[2]);
                    let d2 = dx * dx + dy * dy + dz * dz;
                    d2.is_finite() && d2 <= 900.0 * 900.0
                });
            if near_flynt && let Some((_, flynt_fwd, _)) = active_flynt_pose {
                let _ = self.dispatch_flynt_fire_wave_burst(
                    center,
                    flynt_fwd,
                    if radius.is_finite() && radius > 0.0 {
                        radius
                    } else {
                        240.0
                    },
                );
                flynt_fire_wave_dispatched_this_frame = true;
            } else {
                let _ = self.vfx_state.spawn_elemental_burst(center, elem, radius);
                let scorch_r = if radius.is_finite() && radius > 0.0 {
                    (radius * 0.14).clamp(18.0, 64.0)
                } else {
                    28.0
                };
                let _ = self.vfx_state.spawn_impact_decal(
                    center,
                    [0.0, 0.0, 1.0],
                    scorch_r,
                    crate::vfx::ImpactDecalKind::ScorchRing,
                );
            }
        }
        self.flynt_fire_wave_cooldown_sec =
            (self.flynt_fire_wave_cooldown_sec - clamped_vfx_dt).max(0.0);
        if !flynt_fire_wave_dispatched_this_frame
            && self.flynt_fire_wave_cooldown_sec <= 0.0
            && let Some((flynt_pos, flynt_fwd, role)) = active_flynt_pose
            && role == StoryAnimRole::Attack
        {
            let origin_uu = [flynt_pos[0], flynt_pos[1], flynt_pos[2] + 72.0];
            if self.dispatch_flynt_fire_wave_burst(origin_uu, flynt_fwd, 240.0) {
                self.flynt_fire_wave_cooldown_sec = 0.85;
            }
        }
        let pl_modifiers = phaselock_modifiers_from_ui(self.ui.as_ref());
        for maya_ev in &snapshot.maya_vfx_events {
            match maya_ev {
                crate::sim::MayaVfxEvent::PhaselockCast { center, radius_uu } => {
                    let hand = phaselock_hand_world.unwrap_or([
                        center[0],
                        center[1],
                        center[2] - 24.0,
                    ]);
                    let started = self.vfx_state.begin_phaselock_timeline(
                        hand,
                        *center,
                        *radius_uu,
                        pl_modifiers,
                    );
                    if !started {
                        let _ = self.vfx_state.spawn_phaselock_cast_fx(*center, *radius_uu);
                    }
                }
                crate::sim::MayaVfxEvent::PhaselockMiss { position, forward } => {
                    let _ = self.vfx_state.spawn_phaselock_miss_fizzle(*position, *forward);
                }
                crate::sim::MayaVfxEvent::ConvergePull {
                    center,
                    pull_radius_uu,
                    pulled_positions,
                } => {
                    let _ = self
                        .vfx_state
                        .spawn_converge_pull(*center, *pull_radius_uu, pulled_positions);
                }
                crate::sim::MayaVfxEvent::HeliosFlare { center, radius_uu } => {
                    let _ = self.vfx_state.spawn_helios_flare(*center, *radius_uu);
                }
                crate::sim::MayaVfxEvent::CloudKill {
                    center,
                    radius_uu,
                    duration_sec,
                } => {
                    let _ = self
                        .vfx_state
                        .spawn_cloud_kill(*center, *radius_uu, *duration_sec);
                }
                crate::sim::MayaVfxEvent::RuinBurst { center, radius_uu } => {
                    let _ = self.vfx_state.spawn_ruin_burst(*center, *radius_uu);
                }
                crate::sim::MayaVfxEvent::SweetReleaseOrbs {
                    origin,
                    target,
                    orb_count,
                } => {
                    if self.vfx_state.phaselock_timeline_eval().is_some() {
                        let next_target = snapshot.enemy_health_bars.first().map(|bar| {
                            [
                                bar.world_head_pos[0],
                                bar.world_head_pos[1],
                                bar.world_head_pos[2] - 72.0,
                            ]
                        });
                        let _ = self
                            .vfx_state
                            .interrupt_phaselock_timeline_for_kill(next_target);
                    }
                    let _ = self
                        .vfx_state
                        .spawn_sweet_release_orbs(*origin, *target, *orb_count);
                }
            }
        }
        for &(pos, elem, _is_child) in &snapshot.active_grenades {
            let _ = self.vfx_state.spawn_status_tick_fx(pos, elem);
        }
        if let Some((archetype, ref actor)) = snapshot.deployed_actor {
            render_deployed_actor_proxy(&mut self.vfx_state, archetype, actor);
        }
        for proxy in &snapshot.vehicle_proxies {
            render_vehicle_proxy(&mut self.vfx_state, proxy);
        }
        if !snapshot.enemy_health_bars.is_empty() {
            self.status_vfx_accum += clamped_vfx_dt;
            if self.status_vfx_accum >= 0.25 {
                self.status_vfx_accum = 0.0;
                for bar in &snapshot.enemy_health_bars {
                    let center = [
                        bar.world_head_pos[0],
                        bar.world_head_pos[1],
                        bar.world_head_pos[2] - 78.0,
                    ];
                    if bar.burning {
                        let _ = self.vfx_state.spawn_status_tick_fx(center, VfxElement::Fire);
                    }
                    if bar.electrocuted {
                        let _ = self.vfx_state.spawn_status_tick_fx(center, VfxElement::Shock);
                    }
                    if bar.corroding {
                        let _ = self.vfx_state.spawn_status_tick_fx(center, VfxElement::Corrosive);
                    }
                    if bar.slagged {
                        let _ = self.vfx_state.spawn_status_tick_fx(center, VfxElement::Slag);
                    }
                }
            }
        } else {
            self.status_vfx_accum = 0.0;
        }
        if let Some(pvf) = self.action_bridge.as_ref().and_then(ActionBridge::take_projectile_visuals) {
            self.pending_thrown_rocks = pvf.thrown_rocks.clone();
            let (surface, decal_kind) = classify_impact_surface_and_decal(
                None,
                snapshot.footstep_surface,
                &self.map_name,
            );
            render_projectile_visual_frame_with_muzzle_and_surface(
                &mut self.vfx_state,
                &pvf,
                active_muzzle,
                surface,
                decal_kind,
            );
        } else {
            self.pending_thrown_rocks.clear();
        }
        let mut had_bridged_loot_open = false;
        if let Some(w5_vfx) = self.action_bridge.as_ref().and_then(take_wave5_vfx_queues) {
            had_bridged_loot_open = !w5_vfx.loot_opens.is_empty();
            for (pos, normal, elem) in w5_vfx.shield_hits {
                let _ = self
                    .vfx_state
                    .spawn_shield_hit_ripple(pos, normal, damage_element_to_vfx(elem));
            }
            for (center, radius, elem) in w5_vfx.shield_breaks {
                let _ = self.vfx_state.spawn_shield_break_burst(
                    center,
                    radius,
                    elem.map(damage_element_to_vfx),
                );
            }
            for (pos, normal, elem) in w5_vfx.crit_sparks {
                let _ = self
                    .vfx_state
                    .spawn_crit_spark(pos, normal, damage_element_to_vfx(elem));
            }
            for (pos, rarity_rgb) in w5_vfx.loot_opens {
                let _ = self.vfx_state.spawn_loot_open_fx(pos, rarity_rgb);
            }
            for next_target in w5_vfx.phaselock_kills {
                let _ = self
                    .vfx_state
                    .interrupt_phaselock_timeline_for_kill(next_target);
            }
        }
        // Sync manufacturer-calibrated `FiringGlowImpulse::for_manufacturer` on weapon switch / shot / tick
        // (`UNVERIFIED` host gun-feel presentation).
        if snapshot.active_weapon_manufacturer != self.last_glow_manufacturer {
            self.last_glow_manufacturer = snapshot.active_weapon_manufacturer.clone();
            let base_glow = self
                .weapons
                .as_ref()
                .map_or(1.0, |w| w.glow_impulse().base_glow_scale);
            let next_glow = crate::viewmodel::FiringGlowImpulse::for_manufacturer(
                snapshot.active_weapon_manufacturer.as_deref(),
                base_glow,
            );
            self.firing_glow_impulse = next_glow;
            if let Some(weapons) = self.weapons.as_mut() {
                *weapons.glow_impulse_mut() = next_glow;
            }
        }
        if snapshot.shot.is_some_and(|s| s.this_frame) {
            self.firing_glow_impulse.on_shot();
            if let Some(weapons) = self.weapons.as_mut() {
                weapons.on_weapon_fired();
            }
        }
        if clamped_vfx_dt > 0.0 {
            let _ = self.firing_glow_impulse.tick(clamped_vfx_dt);
            if let Some(weapons) = self.weapons.as_mut() {
                let _ = weapons.tick_glow_impulse(clamped_vfx_dt);
            }
        }
        // Drain Wave 2 live bridge state (Big Bertha cannon shells, Bewm MIRV grenade warnings,
        // rich VehicleHudState, ActionSkillHudCue, MissionTurnInBanner, VendorAmmoRefillCue,
        // unspent skill points badge, and clean map-audio switches; **UNVERIFIED**).
        if let Some(w2) = self.action_bridge.as_ref().and_then(take_wave2_bridge_state) {
            self.pending_cannon_shells = w2.cannon_shells;
            self.pending_grenade_warnings = w2.grenade_warnings;
            self.bridged_vehicle_hud = w2.vehicle_hud;
            self.last_action_skill_hud_cue = w2.action_skill_cue;
            self.last_mission_turn_in_banner = w2.mission_turn_in_banner;
            self.last_vendor_ammo_refill_cue = w2.vendor_ammo_refill_cue;
            self.last_unspent_points_badge = w2.unspent_points_badge;
            if let Some(next_map) = w2.switch_map_audio {
                let _ = self.switch_map_audio(&next_map);
            } else if w2.stop_map_audio {
                self.active_cannon_shells.clear();
                self.seen_cannon_shell_ids.clear();
                self.stop_map_audio();
            } else {
                // Wire live Big Bertha cannon launches (`BOOM_BEWM_CANNON_FIRE_SFX`) & cannonball
                // detonations (`spawn_boom_bewm_cannonball_burst`; `w4-sound-foley` / `w5-arms-vfx`,
                // Wave 6 live wire-up; **UNVERIFIED**).
                let shells_snapshot = self.pending_cannon_shells.clone();
                let mut next_active = BTreeMap::new();
                for shell in &shells_snapshot {
                    let pos_f32 = [shell.pos[0] as f32, shell.pos[1] as f32, shell.pos[2] as f32];
                    if !pos_f32.iter().all(|c| c.is_finite()) {
                        continue;
                    }
                    let blast_r = if shell.blast_radius_uu.is_finite() && shell.blast_radius_uu > 0.0 {
                        shell.blast_radius_uu
                    } else {
                        crate::projectiles::BIG_BERTHA_BLAST_RADIUS_UU as f32
                    };
                    if !self.seen_cannon_shell_ids.contains(&shell.id) {
                        if self.seen_cannon_shell_ids.len() >= MAX_SEEN_CANNON_SHELL_IDS
                            && let Some(&oldest) = self.seen_cannon_shell_ids.iter().next()
                        {
                            self.seen_cannon_shell_ids.remove(&oldest);
                        }
                        self.seen_cannon_shell_ids.insert(shell.id);
                        if !boom_cannon_fire_in_frame {
                            let launch_pos = [
                                shell.prev_pos[0] as f32,
                                shell.prev_pos[1] as f32,
                                shell.prev_pos[2] as f32,
                            ];
                            let origin = if launch_pos.iter().all(|c| c.is_finite()) {
                                launch_pos
                            } else {
                                pos_f32
                            };
                            let _ = self.dispatch_boom_bewm_cannon_fire(origin);
                        }
                    }
                    let vel_f32 = [shell.vel[0] as f32, shell.vel[1] as f32, shell.vel[2] as f32];
                    if vel_f32.iter().all(|c| c.is_finite()) {
                        let _ = self.vfx_state.spawn_rocket_smoke_puff(
                            pos_f32,
                            vel_f32,
                            [0.24, 0.20, 0.16],
                        );
                    }
                    next_active.insert(shell.id, (pos_f32, blast_r));
                }
                let prev_active = std::mem::replace(&mut self.active_cannon_shells, next_active);
                for (old_id, (last_pos, blast_r)) in prev_active {
                    if !self.active_cannon_shells.contains_key(&old_id) {
                        let _ = self.dispatch_boom_bewm_cannonball_burst(
                            last_pos,
                            [0.0, 0.0, 1.0],
                            blast_r,
                        );
                    }
                }
            }
        } else {
            self.pending_cannon_shells.clear();
            self.pending_grenade_warnings.clear();
            self.bridged_vehicle_hud = None;
            let class_icon = snapshot
                .hud_skill_class
                .as_ref()
                .map_or(crate::hud_movie::HudVaultHunterIcon::Siren, |o| o.class_icon);
            let level = snapshot
                .hud
                .as_ref()
                .and_then(|h| h.exp_level)
                .filter(|&l| l > 0)
                .map_or(1, |l| l as u32);
            let active_rem = snapshot
                .hud_skill_class
                .as_ref()
                .and_then(|o| o.action_skill_active_frac);
            let cd_rem = snapshot
                .hud
                .as_ref()
                .and_then(|h| h.phaselock.as_ref())
                .map_or(0.0, |p| match (p.cooldown_remaining, p.cooldown_max) {
                    (Some(rem), Some(max)) if rem.is_finite() && max.is_finite() && max > 0.0 => {
                        (rem / max).clamp(0.0, 1.0)
                    }
                    _ => 0.0,
                });
            self.last_action_skill_hud_cue = Some(crate::hud_movie::action_skill_hud_cue(
                class_icon,
                level,
                cd_rem,
                active_rem,
            ));
        }
        if self.last_unspent_points_badge.is_none()
            && let Some(ui) = self.ui.as_ref()
        {
            let pts = ui.skill_tree().available_points();
            self.last_unspent_points_badge = crate::skills_movie::format_unspent_points_badge(pts);
        }
        for u in &snapshot.loot_container_updates {
            if u.lid_open_fraction > 0.01 && self.opened_container_vfx_ids.insert(u.id) && !had_bridged_loot_open {
                let rarity_rgb = match u.kind {
                    crate::interact::LootContainerKind::GoldenChest => {
                        crate::loot::LOOT_BEAM_COLOR_VERY_RARE
                    }
                    crate::interact::LootContainerKind::RedWeaponChest => {
                        crate::loot::LOOT_BEAM_COLOR_RARE
                    }
                    crate::interact::LootContainerKind::WhiteWeaponChest => {
                        crate::loot::LOOT_BEAM_COLOR_UNCOMMON
                    }
                    crate::interact::LootContainerKind::AmmoCrate => {
                        crate::loot::LOOT_BEAM_COLOR_AMMO
                    }
                    crate::interact::LootContainerKind::MoneyBox => {
                        crate::loot::LOOT_BEAM_COLOR_CASH
                    }
                    crate::interact::LootContainerKind::Locker
                    | crate::interact::LootContainerKind::CardboardBox
                    | crate::interact::LootContainerKind::TrashPile => {
                        crate::loot::LOOT_BEAM_COLOR_COMMON
                    }
                };
                let _ = self
                    .vfx_state
                    .spawn_loot_open_fx([u.pos[0], u.pos[1], u.pos[2] + 14.0], rarity_rgb);
            }
        }
        self.loadout_hud = snapshot.loadout_hud.clone();
        if let Some(snaps) = &snapshot.pawn_snapshots {
            if self.pawns.is_none()
                && snaps.iter().any(|s| s.role == PawnRole::LootMarker)
                && self.format.is_none()
            {
                self.pawns = Some(PawnLayer::new(Vec::new()));
            }
            if let Some(pawns) = &mut self.pawns {
                pawns.snapshot(snapshot.sim_time);
                let spawner = &mut self.pawn_spawner;
                let sync_report = pawns.sync_snapshots(snaps, |snap, placement| {
                    if snap.role == PawnRole::LootMarker {
                        return loot_marker_pawn(&snap.actor.path, placement);
                    }
                    if let Some(cb) = spawner.as_mut() {
                        cb(snap, placement)
                    } else {
                        Err("no dynamic pawn spawner or --world-pawns folder configured".into())
                    }
                });
                self.report.borrow_mut().pawn_sync = Some(sync_report);
            }
        } else if let Some(pawns) = &mut self.pawns {
            pawns.snapshot(snapshot.sim_time);
            if let Some(actors) = &snapshot.pawns {
                pawns.place_world(actors);
            }
        }
        for u in &snapshot.door_updates {
            if let Some(slot) = self.pending_door_updates.iter_mut().find(|prev| prev.key == u.key) {
                *slot = *u;
            } else {
                self.pending_door_updates.push(*u);
            }
        }
        for u in &snapshot.loot_transform_updates {
            if let Some(slot) = self.pending_loot_updates.iter_mut().find(|prev| prev.key == u.key) {
                *slot = *u;
            } else {
                self.pending_loot_updates.push(*u);
            }
        }
        if snapshot.loadout_revision != self.last_loadout_revision {
            self.last_loadout_revision = snapshot.loadout_revision;
            if let Some(slots) = &snapshot.loadout_slots_sync {
                self.pending_loadout_sync = Some(slots.clone());
                self.prewarm_loadout_slots = slots.clone();
            }
        }
        self.vendor_ui = snapshot.vendor_ui.clone();
        self.inventory_ui = snapshot.inventory_ui.clone();
        self.interact_prompt = snapshot.interact_prompt.clone();
        self.mission_tracker = snapshot.mission_tracker.clone();
        self.down_phase = snapshot.down_phase;
        self.ffyl_remaining_ratio = snapshot.ffyl_remaining_ratio;
        self.second_wind_active = snapshot.second_wind_active;
        self.status_toast = snapshot.status_toast.clone().or_else(|| {
            snapshot
                .driving_vehicle_hud
                .as_ref()
                .map(format_driving_vehicle_hud)
        });
        self.biome_atmosphere = snapshot.biome_atmosphere;
        self.driving_vehicle_hud = snapshot.driving_vehicle_hud.clone();
        self.injured_tip = snapshot.injured_tip.clone();
        self.down_post_process = snapshot.down_post_process;
        if snapshot.fast_travel_warp_alpha.is_finite() && snapshot.fast_travel_warp_alpha > 0.0 {
            self.down_post_process.new_u_tunnel_alpha = self
                .down_post_process
                .new_u_tunnel_alpha
                .max(snapshot.fast_travel_warp_alpha.clamp(0.0, 1.0));
        }
        self.down_camera = snapshot.down_camera;
        self.pause_menu = snapshot.pause_menu.clone();
        self.floating_damage = snapshot.floating_damage.clone();
        self.enemy_health_bars = snapshot.enemy_health_bars.clone();
        self.dialog_subtitle = snapshot.dialog_subtitle.clone();
        self.front_end_menu = snapshot.front_end_menu.clone();
        self.minimap = snapshot.minimap.clone();
        self.hitmarker = snapshot.hitmarker;
        self.directional_damage = snapshot.directional_damage.clone();
        self.xp_popups = snapshot.xp_popups.clone();
        self.level_up_banner = snapshot.level_up_banner;
        self.combat_viewmodel_pose = snapshot.combat_viewmodel_pose;
        self.hud_skill_class = snapshot.hud_skill_class.clone();
        self.effective_fov_deg = snapshot.effective_fov_deg;
        self.grenade_counts = snapshot.grenade_counts;
        self.scope_overlay = snapshot.scope_overlay;
        self.hide_viewmodel_for_scope = snapshot.hide_viewmodel_for_scope;
        self.hide_hip_crosshair = snapshot.hide_hip_crosshair;
        self.menu_podium_avatar = snapshot.menu_podium_avatar;
        self.active_podium_class = snapshot.active_podium_class;
        self.podium_maya
            .set_active_vault_hunter(snapshot.active_podium_class);
        self.pending_story_actors = snapshot.story_actors.clone();
        self.story_actors.set_claptrap_blinded(snapshot.claptrap_blinded);
        // Apply per-actor `StoryActorPoseOverride`s (`anim_time_override`, `pitch_deg`, `roll_deg`,
        // `combat_role`, `held_prop`) every frame and clear stale overrides for departed actors so
        // ALL projected `WorldEncounterDirector` enemies, collapsing corpses, KD TitleCard, and
        // KD's held `ClaptrapEye` animate cleanly (Wave G2-2 P0-A2 / P1-A4).
        {
            let mut active_ids = std::collections::BTreeSet::new();
            for (actor_id, pose_override) in &snapshot.story_actor_pose_overrides {
                self.story_actors
                    .set_actor_pose_override(actor_id.clone(), *pose_override);
                active_ids.insert(actor_id.clone());
            }
            for stale_id in self.applied_story_actor_override_ids.difference(&active_ids) {
                self.story_actors.clear_actor_pose_override(stale_id);
            }
            self.applied_story_actor_override_ids = active_ids;
        }
        // Feed live `player_eye_pos_uu` into `StoryActorLayer`'s look-at targets so Claptrap's ±18°
        // body/lens pitch and Bullymong/NPC cooked `WillowSkelControl_LookAtActor` track the player
        // smoothly while preserving authored prop/Matinee beats (Wave A2-1; **UNVERIFIED**).
        {
            let player_eye_uu = self
                .view
                .map(|v| v.eye)
                .filter(|eye| eye.iter().all(|c| c.is_finite()));
            let mut active_look_ids = std::collections::BTreeSet::new();
            if let Some(eye) = player_eye_uu {
                for actor in &snapshot.story_actors {
                    if !actor.visible
                        || actor.matinee_driven
                        || !actor.feet_pos_uu.iter().all(|c| c.is_finite())
                    {
                        continue;
                    }
                    let dx = f64::from(eye[0]) - f64::from(actor.feet_pos_uu[0]);
                    let dy = f64::from(eye[1]) - f64::from(actor.feet_pos_uu[1]);
                    let dz = f64::from(eye[2]) - f64::from(actor.feet_pos_uu[2]);
                    let dist_sq = dx * dx + dy * dy + dz * dz;
                    if !dist_sq.is_finite() {
                        continue;
                    }
                    let allow_look_at = match actor.archetype {
                        ow_assets::story_cast::StoryActorArchetype::Claptrap => {
                            let digging_locked = actor.anim_role == StoryAnimRole::IntroDig
                                && actor.anim_time_sec
                                    < crate::early_campaign::OPENING_ACT1_SHOVEL_DETACH_SEC;
                            !snapshot.claptrap_blinded
                                && !digging_locked
                                && !matches!(
                                    actor.anim_role,
                                    StoryAnimRole::EyeRip
                                        | StoryAnimRole::DoorEnter
                                        | StoryAnimRole::Typing
                                        | StoryAnimRole::Death
                                        | StoryAnimRole::BlindIdle
                                        | StoryAnimRole::BlindMove
                                )
                                && dist_sq <= CLAPTRAP_LOOK_AT_MAX_DIST_UU * CLAPTRAP_LOOK_AT_MAX_DIST_UU
                        }
                        ow_assets::story_cast::StoryActorArchetype::TargetDummy => false,
                        _ => {
                            !matches!(
                                actor.anim_role,
                                StoryAnimRole::Death
                                    | StoryAnimRole::EyeRip
                                    | StoryAnimRole::TitleCard
                            ) && dist_sq
                                <= NPC_ENEMY_LOOK_AT_MAX_DIST_UU * NPC_ENEMY_LOOK_AT_MAX_DIST_UU
                        }
                    };
                    if allow_look_at {
                        self.story_actors
                            .set_actor_look_at_target(actor.id.clone(), Some(eye));
                        active_look_ids.insert(actor.id.clone());
                    }
                }
            }
            for stale_id in self.applied_story_actor_look_at_ids.difference(&active_look_ids) {
                self.story_actors
                    .set_actor_look_at_target(stale_id.clone(), None);
            }
            self.applied_story_actor_look_at_ids = active_look_ids;
        }
        self.render_interp.record_snapshot(
            snapshot.sim_time,
            self.feel_offset,
            self.active_ads_blend,
            self.effective_fov_deg,
            &self.pending_story_actors,
        );
        self.pending_loot_container_updates = snapshot.loot_container_updates.clone();
        self.pending_loot_pickups_3d = snapshot.loot_pickups_3d.clone();
        self.opening_fade_from_white_alpha = snapshot.opening_fade_from_white_alpha;
        self.boss_intro_card = snapshot.boss_intro_card.clone();
        self.world_discovery = snapshot.world_discovery.clone();
        self.echo_caller = snapshot.echo_caller.clone();
        self.mission_fanfare = snapshot.mission_fanfare.clone();
        self.hud_bootup = snapshot.hud_bootup;
        self.hud_booted = snapshot.hud_booted;
        self.world_waypoint = super::ui_layer::project_snapshot_waypoint_to_hud(snapshot, None);
        let (resolved_scope_for_hud, _) = self.resolve_scoped_ads_handoff();
        if let Some(ui) = self.ui.as_mut() {
            ui.set_hud_skill_class_overlay(self.hud_skill_class.clone());
            ui.set_hud_ground_loot_card(snapshot.ground_loot_card.clone());
            ui.set_front_end_open(self.front_end_menu.is_some());
            ui.set_hide_hip_crosshair(self.hide_hip_crosshair);
            ui.set_ads_crosshair_state(
                self.active_ads_blend,
                resolved_scope_for_hud.is_some(),
                self.player_sprinting,
            );
            ui.set_boss_intro_active(self.boss_intro_card.is_some());
            ui.set_world_waypoint(self.world_waypoint);
            ui.set_mission_tracker_unlocked(mission_tracker_unlocked_for_hud(
                self.hud_booted,
                self.hud_bootup,
            ));
        }
        if let Some(bridge) = self.action_bridge.as_ref() {
            let fe_opts = super::read_front_end_options_menu(bridge);
            if fe_opts != self.front_end_options_menu {
                self.front_end_options_menu = fe_opts.clone();
                if let Some(ui) = self.ui.as_mut() {
                    ui.set_front_end_options_menu(fe_opts);
                }
            }
            if let Some(hunter) = bridge.take_selected_vault_hunter()
                && let Some(ui) = self.ui.as_mut()
            {
                let _ = ui.switch_vault_hunter_skill_tree(hunter);
            }
            if let Some((saved_level, saved_allocs)) = bridge.take_skill_allocations_to_ui()
                && let Some(ui) = self.ui.as_mut()
            {
                let tree = ui.skill_tree_mut();
                let _ = tree.refund_all();
                tree.set_player_level(saved_level.max(1));
                let action_id = tree.action_skill().id.clone();
                if let Some(act_alloc) = saved_allocs
                    .iter()
                    .find(|a| a.skill_path.eq_ignore_ascii_case(&action_id) && a.grade > 0)
                {
                    for _ in 0..act_alloc.grade {
                        let _ = tree.allocate_action_skill();
                    }
                }
                let mut node_coords: Vec<(usize, usize, usize, u8)> = Vec::new();
                for (bi, branch) in tree.branches().iter().enumerate() {
                    for (ni, node) in branch.nodes.iter().enumerate() {
                        if let Some(a) = saved_allocs
                            .iter()
                            .find(|a| a.skill_path.eq_ignore_ascii_case(&node.id) && a.grade > 0)
                        {
                            node_coords.push((bi, node.tier, ni, a.grade));
                        }
                    }
                }
                node_coords.sort_by_key(|&(bi, tier, ni, _)| (bi, tier, ni));
                for (bi, _tier, ni, grade) in node_coords {
                    for _ in 0..grade {
                        if tree.allocate_node(bi, ni).is_err() {
                            break;
                        }
                    }
                }
                self.seeded_skill_level = Some(saved_level.max(1));
            }
            self.fast_travel_menu = bridge.get_fast_travel_menu();
            self.vendor_details = bridge.get_vendor_details();
            self.vendor_thumb_payload = bridge.get_vendor_thumbs();
            self.rerez_visual = bridge.get_rerez_visual();
            if let Some(notice) = bridge.take_respawn_cost_notice() {
                let dur = if notice.duration_sec.is_finite() && notice.duration_sec > 0.0 {
                    notice.duration_sec
                } else {
                    7.0
                };
                if let Some(ui) = self.ui.as_mut() {
                    let _ = ui.show_hud_training_text(&notice.title, &notice.body, dur);
                    let fee = notice.fee.min(i32::MAX as u32) as i32;
                    if fee > 0 {
                        let _ = ui.show_hud_cash_delta(notice.remaining_cash, -fee);
                    }
                }
                self.active_respawn_notice = Some((notice, dur));
            }
        }
        if let Some(view) = snapshot.badass_rank_view.clone() {
            self.extracted_badass_rank_view = Some(view.clone());
            if let Some(ui) = self.ui.as_mut() {
                let _ = ui.set_badass_rank_view(view);
            }
        }
        if let Some(view) = snapshot.mission_log_view.clone() {
            self.sanctuary_mission_log_view = Some(view.clone());
            if let Some(ui) = self.ui.as_mut() {
                let _ = ui.set_mission_log_view(view);
            }
        }
        self.hud = snapshot.hud.clone();
        let (hp_p, sh_p, layout) = Self::compute_hud_warning_pulses_and_layout(
            self.hud.as_ref(),
            self.down_phase,
            self.vfx_sim_time.as_secs_f32(),
            self.size
                .or(self.window)
                .unwrap_or(crate::ui::DEFAULT_VIEWPORT_SIZE),
        );
        self.live_hud_warning_state = LiveHudWarningState {
            low_health_pulse: hp_p,
            shield_depleted_pulse: sh_p,
            viewport_layout: layout,
        };
        self.finished = snapshot.finished;
        self.shot = snapshot.shot;

        let prev_tab = self.active_status_tab;
        let status_actions = self
            .action_bridge
            .as_ref()
            .map(ActionBridge::take_status_menu_actions)
            .unwrap_or_default();
        if let Some(ui) = self.ui.as_mut() {
            if !status_actions.is_empty() {
                apply_status_menu_actions(ui, &status_actions);
            }
            self.active_status_tab = ui.active_status_tab();
            if self.inventory_ui.is_some()
                && self.active_status_tab == StatusMenuTab::Map
                && let Some(minimap) = snapshot.minimap.as_ref()
            {
                let is_turn_in = snapshot.mission_tracker.as_ref().is_some_and(|t| t.turn_in);
                let quantize = |v: f32| if v.is_finite() { (v * 10.0).round() * 0.1 } else { 0.0 };
                let dynamic_landmarks: Vec<crate::inventory_movie::status_tabs::MapLandmarkView> =
                    minimap
                        .blips
                        .iter()
                        .filter(|b| b.kind == crate::overlay::MinimapBlipKind::MissionObjective)
                        .map(|b| crate::inventory_movie::status_tabs::MapLandmarkView {
                            label: b
                                .host_label
                                .clone()
                                .unwrap_or_else(|| "Objective".to_string()),
                            kind: if is_turn_in {
                                "turnin".to_string()
                            } else {
                                "objective".to_string()
                            },
                            position: [
                                quantize(b.world_pos[0]),
                                quantize(b.world_pos[1]),
                                quantize(b.world_pos[2]),
                            ],
                        })
                        .collect();
                let _ = ui.status_tabs_mut().set_map_landmarks(dynamic_landmarks);
            }
            if let Some(inv_view) = self.inventory_ui.as_deref() {
                sync_status_menu_views_with_mission(
                    ui,
                    &mut self.seeded_skill_level,
                    &self.map_name,
                    self.view,
                    self.hud.as_ref(),
                    inv_view,
                    self.sanctuary_mission_log_view.as_ref(),
                );
            }
            if self.active_status_tab != prev_tab {
                self.inventory_pointer.reset_interaction();
                if !self.active_status_tab.is_inventory() {
                    let _ = ui.set_inventory_hover(None, None);
                }
                let _ = ui.clear_non_inventory_hover();
                if self.active_status_tab == StatusMenuTab::Map {
                    sync_map_live_pose(ui, &self.map_name, self.view);
                }
            }
            self.publish_skill_modifiers_if_changed();
        } else {
            for action in &status_actions {
                if let StatusMenuAction::SetTab(tab) = *action {
                    self.active_status_tab = tab;
                }
            }
            if self.active_status_tab != prev_tab {
                self.inventory_pointer.reset_interaction();
            }
        }
    }

    fn mouse_motion(&mut self, _dx: f64, _dy: f64) {}

    fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: Duration,
    ) -> Result<(), String> {
        self.size = Some(size);
        if let Some(ambient) = self.ambient_vfx.as_mut() {
            ambient.set_screen_splat_viewport_aspect(size.0 as f32 / size.1.max(1) as f32);
        }
        let perf_log = perf_log_enabled();
        let perf_total_start = perf_log.then(Instant::now);
        let view = self.view.ok_or("the simulation gave no view")?;
        let interp_paused = self.pause_menu.is_some()
            || self.front_end_menu.is_some()
            || self.inventory_ui.is_some()
            || self.vendor_ui.is_some()
            || self.fast_travel_menu.is_some()
            || self.boss_intro_card.is_some();
        let render_alpha = self
            .render_interp
            .advance_render_dt(dt.as_secs_f32(), interp_paused);
        let (interp_feel_offset, interp_ads_blend, interp_effective_fov) = self
            .render_interp
            .sample_camera_and_viewmodel(render_alpha, self.fov_deg);
        let active_fov_deg = self
            .title_card_fov_deg
            .filter(|f| f.is_finite())
            .map(|f| f.clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG))
            .unwrap_or_else(|| {
                interp_effective_fov
                    .or(self.effective_fov_deg)
                    .filter(|f| f.is_finite())
                    .map_or(self.fov_deg, |f| f64::from(f).clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG))
            });
        let vp = view_projection_fov_render(&view, size.0, size.1, NEAR, active_fov_deg)
            .ok_or("the view's matrices are not finite")?;
        // Poll `--live-tune` hot-reload watcher (internally >= 100 ms stat()-throttled — zero
        // overhead when idle) before advancing Day/Night and drawing the frame (Wave 7 W7-6).
        self.poll_live_tune(device);
        // Advance presentation-only Pandora Day/Night Matinee lighting (zero heap allocation,
        // outside PlayWorld simulation so --walk and --slice-gate stay bit-identical; PERF-WIRE).
        self.advance_day_night(dt.as_secs_f32());
        if is_front_end_menu_map(&self.map_name) {
            let dt_s = dt.as_secs_f32();
            if dt_s.is_finite() && dt_s > 0.0 {
                self.menumap_elapsed_sec += dt_s.min(0.25);
                if let Some(ambient) = self.ambient_vfx.as_mut() {
                    ambient.step(dt_s.min(0.25));
                }
            }
            let claptrap = Self::menumap_background_claptrap_instance(self.menumap_elapsed_sec);
            if let Some(existing) = self
                .pending_story_actors
                .iter_mut()
                .find(|a| a.id == "menumap_claptrap")
            {
                *existing = claptrap;
            } else {
                self.pending_story_actors.push(claptrap);
            }
        }
        let scene_fmt = self
            .renderer
            .as_ref()
            .ok_or("the scene is not attached")?
            .scene_color_format();
        {
            let renderer = self.renderer.as_mut().ok_or("the scene is not attached")?;
            if !self.pending_door_updates.is_empty() {
                for u in self.pending_door_updates.drain(..) {
                    renderer.update_placement_transform(queue, &u.key, u.world_matrix);
                }
            }
            if !self.pending_loot_updates.is_empty() {
                for u in self.pending_loot_updates.drain(..) {
                    renderer.update_placement_transform(queue, &u.key, u.world_matrix);
                }
            }
            if self.pending_visibility_reset {
                renderer.reset_actor_visibility();
                self.pending_visibility_reset = false;
            }
            if !self.pending_visibility_overrides.is_empty() {
                for (path, visible) in self.pending_visibility_overrides.drain(..) {
                    let _ = resolve_and_apply_actor_visibility(
                        renderer,
                        self.dynamic_actors_scene.as_ref(),
                        &path,
                        visible,
                    );
                }
            }
        }
        self.poll_and_sync_loadout_visuals(device, queue, scene_fmt);
        let lighting = apply_biome_atmosphere_to_lighting(self.lighting, self.biome_atmosphere);
        let feel_offset = interp_feel_offset;
        let mut combat_viewmodel_pose = self.combat_viewmodel_pose;
        combat_viewmodel_pose.ads_blend = interp_ads_blend;
        let has_3d_viewmodel =
            self.arms.is_some() || self.weapons.as_ref().is_some_and(|w| w.slot_count() > 0);

        let wants_inv_3d = self.wants_inventory_3d_overlay();
        // Advance smooth 200 ms open / 140 ms close holographic tween + mouse-parallax sway.
        self.inv_presentation.step_with_tab(
            dt.as_secs_f32(),
            self.inventory_ui.as_deref(),
            wants_inv_3d,
            self.inventory_pointer.last_pos_stage(),
        );
        let is_first_open_frame = self.inventory_ui.is_some() && !self.recorded_first_open;
        if is_first_open_frame {
            self.measuring_first_open = true;
            self.first_open_encode_start = Some(Instant::now());
        } else {
            self.measuring_first_open = false;
        }

        // If the player opened Inventory before idle pre-warm finished, claim any ready off-thread results now.
        let perf_prewarm_start = perf_log.then(Instant::now);
        if self.inventory_ui.is_some()
            && let Some(format) = self.format
        {
            self.poll_ready_prewarm_receivers(device, queue, format);
        }

        // Zero-stall background pre-warm: run AT MOST ONE lightweight slice per closed idle frame once settled.
        if self.inventory_ui.is_none()
            && self.presented >= INVENTORY_PREWARM_START_FRAME
            && self.inventory_prewarm_enabled
            && !self.inventory_prewarm_done
            && !self.inv_presentation.is_closing_fade(false)
            && let Some(format) = self.format
        {
            self.step_inventory_prewarm_slice(device, queue, format, size);
        }
        let prewarm_encode_ms = perf_prewarm_start.map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0);

        if let Some((_, rem)) = self.active_respawn_notice.as_mut() {
            let dt_s = dt.as_secs_f32();
            if dt_s.is_finite() && dt_s > 0.0 {
                *rem -= dt_s;
            }
            if !rem.is_finite() || *rem <= 0.0 {
                self.active_respawn_notice = None;
            }
        }
        let in_respawn_cinematic = self.down_phase == DownPhase::Respawning
            || self.rerez_visual.is_some()
            || self.down_post_process.new_u_tunnel_alpha > 0.05;
        let mission_turn_in_open = self.mission_turn_in_is_open();
        let backdrop = if self.inventory_ui.is_some() {
            self.inv_presentation
                .backdrop_for_tab(self.inventory_ui.as_deref(), wants_inv_3d)
        } else if self.front_end_menu.is_some() {
            if is_front_end_menu_map(&self.map_name) {
                InventoryBackdropParams::disabled()
            } else {
                front_end_menu_backdrop()
            }
        } else if self.pause_menu.is_some() {
            pause_menu_backdrop()
        } else if self.vendor_ui.is_some()
            || self.fast_travel_menu.is_some()
            || mission_turn_in_open
        {
            InventoryBackdropParams::inventory()
        } else {
            self.inv_presentation.backdrop_for_tab(None, wants_inv_3d)
        };
        let (effective_scope_overlay, scoped_hide_viewmodel) = self.resolve_scoped_ads_handoff();
        let hide_viewmodel = scoped_hide_viewmodel
            || self.boss_intro_card.is_some()
            || self.matinee_director_camera.is_some()
            || self.front_end_menu.is_some()
            || self.inventory_ui.is_some()
            || self.vendor_ui.is_some()
            || self.pause_menu.is_some()
            || self.fast_travel_menu.is_some()
            || mission_turn_in_open
            || in_respawn_cinematic
            || matches!(self.down_phase, DownPhase::BleedingOut | DownPhase::Respawning);
        let perf_scene_start = perf_log.then(Instant::now);
        let light_uploaded = self.sync_frame_dynamic_lights(queue, view.eye);
        let _ = self.sync_camera_post_process(view.eye);
        let mut newly_ingested_extras_soundscape = None;
        let mut newly_ingested_look_at_controls = Vec::new();
        let renderer = self.renderer.as_mut().ok_or("the scene is not attached")?;
        renderer
            .post_process_mut()
            .set_down_post_process(self.down_post_process);
        let mut story_cast_just_loaded = false;
        if let Some(handle) = self.story_cast_handle.as_mut() {
            if let Some(cast) = handle.try_take() {
                self.story_actors.ingest_loaded_cast(cast);
                self.story_cast_handle = None;
                story_cast_just_loaded = true;
            } else if !handle.is_pending() {
                self.story_cast_handle = None;
            }
        }
        if let Some(handle) = self.loot_container_meshes_handle.as_mut() {
            if let Some(loaded) = handle.try_take() {
                self.loot_container_meshes.ingest_loaded(loaded);
                self.loot_container_meshes_handle = None;
            } else if !handle.is_pending() {
                self.loot_container_meshes_handle = None;
            }
        }
        if let Some(handle) = self.static_pickup_catalog_handle.as_mut() {
            if let Some(catalog) = handle.try_take() {
                let _ = self.world_pickups.ingest_prewarmed_catalog(catalog);
                self.static_pickup_catalog_handle = None;
            } else if !handle.is_pending() {
                self.static_pickup_catalog_handle = None;
            }
        }
        if let Some(handle) = self.world_map_extras_handle.as_mut() {
            if let Some(mut extras) = handle.try_take() {
                if !extras.ambient_sounds.is_empty() {
                    let sounds = std::mem::take(&mut extras.ambient_sounds);
                    if let Some(audio) = self.audio.as_mut() {
                        audio.set_ambient_sound_placements(sounds);
                    } else {
                        self.pending_ambient_sounds = Some(sounds);
                    }
                }
                if !extras.soundscape.replicated_ambient_sounds.is_empty()
                    || !extras.soundscape.sound_volumes.is_empty()
                {
                    newly_ingested_extras_soundscape = Some(std::mem::take(&mut extras.soundscape));
                }
                if let Some(weather_tex) = extras.cooked_weather_textures.take() {
                    if let Some(vfx) = self.vfx_renderer.as_mut() {
                        let _ = vfx.upload_cooked_weather_textures(device, queue, &weather_tex);
                    } else {
                        self.pending_weather_textures = Some(weather_tex);
                    }
                }
                if !extras.archetype_look_at_controls.is_empty() {
                    newly_ingested_look_at_controls =
                        std::mem::take(&mut extras.archetype_look_at_controls);
                }
                if let Some(dyn_scene) = extras.dynamic_actors_scene.take() {
                    let _ = renderer.register_dynamic_actors_from_scene(&dyn_scene);
                    renderer.reset_actor_visibility();
                    for (path, visible) in &self.replay_visibility_overrides {
                        let _ = resolve_and_apply_actor_visibility(
                            renderer,
                            Some(&dyn_scene),
                            path,
                            *visible,
                        );
                    }
                    self.dynamic_actors_scene = Some(dyn_scene);
                }
                if let Some((verts, norms, indices)) = extras.claptrap_eye_mesh.take()
                    && let Some(dyn_props) = self.dynamic_3d_props.as_mut()
                {
                    dyn_props.set_cooked_claptrap_eye_mesh(device, &verts, &norms, &indices);
                }
                // Re-filter against live container & story-actor positions now that gameplay
                // snapshots have populated them (avoiding overlap with dynamic containers/NPCs).
                let mut live_exclude_positions: Vec<[f32; 3]> = self
                    .pending_loot_container_updates
                    .iter()
                    .map(|u| u.pos)
                    .collect();
                live_exclude_positions.extend(
                    self.pending_story_actors
                        .iter()
                        .filter(|a| a.visible)
                        .map(|a| a.feet_pos_uu),
                );
                filter_decoded_world_skeletal_props_against_positions(
                    &mut extras.skeletal_props,
                    &live_exclude_positions,
                    24.0,
                );
                let scene_fmt = renderer.scene_color_format();
                self.world_skeletal_props
                    .ingest_loaded(device, queue, scene_fmt, renderer, extras);
                self.world_map_extras_handle = None;
            } else if !handle.is_pending() {
                self.world_map_extras_handle = None;
            }
        }
        let prewarmed_startup = self
            .inventory_thumbs
            .as_ref()
            .and_then(|t| t.prewarmed_startup_package().cloned());
        self.render_interp.sample_story_actors(
            &self.pending_story_actors,
            render_alpha,
            &mut self.interp_story_actors_scratch,
        );
        draw_world(
            device,
            queue,
            encoder,
            target,
            size,
            &vp,
            &view,
            &lighting,
            feel_offset,
            combat_viewmodel_pose,
            backdrop,
            hide_viewmodel,
            self.live_viewmodel_hfov_deg,
            self.active_wake_elapsed,
            renderer,
            &mut self.bsp_renderer,
            &mut self.arms,
            &mut self.weapons,
            &mut self.vfx_renderer,
            &self.vfx_state,
            self.ambient_vfx.as_ref(),
            &mut self.pawns,
            &mut self.rerez_maya,
            &mut self.podium_maya,
            &mut self.story_actors,
            &self.interp_story_actors_scratch,
            &mut self.loot_container_meshes,
            &self.pending_loot_container_updates,
            &mut self.world_pickups,
            &self.pending_loot_pickups_3d,
            &mut self.world_skeletal_props,
            &mut self.dynamic_3d_props,
            &self.pending_thrown_rocks,
            self.claptrap_eye_pickup_pose,
            self.vfx_sim_time.as_secs_f32(),
            self.gear_builder.as_mut(),
            self.weapon_builder.as_mut(),
            prewarmed_startup.as_deref(),
            self.rerez_visual,
            self.menu_podium_avatar,
            self.active_podium_class,
            self.cooked.as_deref(),
        )?;
        // Real BL2 `Part_VoG_Echo` screen-space Angel/Lilith hologram pass right after
        // postprocess/3D scene and right before HUD/UI overlays so Angel floats top-center cleanly
        // behind subtitles and menus (`ref_angel_live.png`; Wave 5 P5-01 / P5-19).
        if self.front_end_menu.is_none()
            && !in_respawn_cinematic
            && self.boss_intro_card.is_none()
            && let Some(vog_pass) = self.angel_vog_pass.as_mut()
        {
            let _ = vog_pass.encode(
                device,
                queue,
                encoder,
                target,
                size,
                &self.angel_vog_state,
            );
        }
        let scene_encode_ms = perf_scene_start.map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0);
        let (vis_draws, culled_draws) = if perf_log {
            (renderer.last_visible_draws(), renderer.last_culled_draws())
        } else {
            (0, 0)
        };
        if let Some(soundscape) = newly_ingested_extras_soundscape {
            self.set_soundscape(soundscape);
        }
        for (arch, controls) in newly_ingested_look_at_controls {
            let _ = self.register_archetype_look_at_controls(arch, controls);
        }
        if story_cast_just_loaded
            || self.story_actors.loaded_archetype_count() != self.last_story_cast_archetype_count
        {
            self.apply_pending_archetype_look_at_controls();
        }
        // Drain edge-triggered cooked `AnimNotify_AkEvent` foley events emitted while advancing
        // `StoryActorLayer` and dispatch them spatially onto `AudioBus::Sfx` (Wave A2-1).
        let _ = self.drain_and_dispatch_story_anim_notifies();
        if wants_inv_3d
            && let Some(inv_view) = self.inventory_ui.as_deref()
            && let Some(format) = self.format
        {
            if inv_view.inspect_open {
                render_inspect_weapon_layer(
                    device,
                    queue,
                    encoder,
                    target,
                    format,
                    size,
                    inv_view,
                    &self.cooked,
                    &mut self.inventory_thumbs,
                    self.weapons.as_ref(),
                    self.weapon_builder.as_deref_mut(),
                    self.gear_builder.as_deref_mut(),
                );
            } else if !inv_view.compare_active && inv_view.pending_swap_label.is_none() {
                // Share ONE compiled `SkinnedSharedPipelines` with `InventoryThumbLayer` whenever available
                // (or create `InventoryThumbLayer` right before lazy Maya load when native StatusMenu is active)
                // so the skinned WGSL shader is never compiled twice on cold open.
                let shared_pipelines = if let Some(thumbs) = self.inventory_thumbs.as_ref() {
                    Some(thumbs.shared_skinned_pipelines())
                } else if self.ui.as_ref().is_some_and(WindowedUiLayer::has_bl2_inventory) {
                    let thumbs = self.inventory_thumbs.get_or_insert_with(|| {
                        InventoryThumbLayer::new(device, format, self.cooked.clone())
                    });
                    Some(thumbs.shared_skinned_pipelines())
                } else {
                    None
                };
                let maya = self.inventory_maya.get_or_insert_with(|| {
                    InventoryMayaStage::new(self.cooked.clone(), format)
                        .with_config(self.maya_stage_config)
                });
                *maya.config_mut() = self.maya_stage_config;
                if !maya.is_initialized() {
                    maya.ensure_loaded_with_pipelines(device, queue, shared_pipelines);
                }
                maya.encode_into_with_lighting(
                    device,
                    queue,
                    encoder,
                    target,
                    size.0,
                    size.1,
                    self.vfx_sim_time.as_secs_f32(),
                    true,
                    Some(&lighting),
                );
            }
        } else if (self.vendor_ui.is_some() || self.fast_travel_menu.is_some())
            && self.pause_menu.is_none()
            && let Some(format) = self.format
        {
            let shared_pipelines = self
                .inventory_thumbs
                .as_ref()
                .map(InventoryThumbLayer::shared_skinned_pipelines);
            let profile_cfg = profile_maya_stage_config();
            let maya = self.inventory_maya.get_or_insert_with(|| {
                InventoryMayaStage::new(self.cooked.clone(), format).with_config(profile_cfg)
            });
            *maya.config_mut() = profile_cfg;
            if !maya.is_initialized() {
                maya.ensure_loaded_with_pipelines(device, queue, shared_pipelines);
            }
            maya.encode_into_with_lighting(
                device,
                queue,
                encoder,
                target,
                size.0,
                size.1,
                self.vfx_sim_time.as_secs_f32(),
                true,
                Some(&lighting),
            );
        }
        let mut hud_ui_rendered = false;
        let mut bl2_hud_ready = false;
        let mut bl2_inv_ready = false;
        let mut bl2_vendor_ready = false;
        let mut bl2_front_end_ready = false;
        let mut bl2_pause_ready = false;
        let mut bl2_fast_travel_ready = false;
        let mut bl2_scope_ready = false;
        let active_world_discovery = if self.boss_intro_card.is_some()
            || self.front_end_menu.is_some()
            || self.pause_menu.is_some()
            || self.fast_travel_menu.is_some()
            || self.vendor_ui.is_some()
            || self.inventory_ui.is_some()
            || in_respawn_cinematic
        {
            self.active_world_discovery()
        } else {
            self.advance_world_discovery_timer(dt.as_secs_f32())
        };
        let perf_ui_start = perf_log.then(Instant::now);
        // Poll completed W6-3 background secondary menus non-blockingly and prepare any menu the
        // player just opened on demand (zero Frame 1 block; immediate open even before warming finishes).
        let scope_active_for_bg =
            effective_scope_overlay.as_ref().is_some_and(|s| s.alpha > 0.01);
        let active_bg_menu = self.active_background_menu_kind(scope_active_for_bg);
        if let Some(ui) = self.ui.as_mut() {
            let _ = ui.poll_background_menu_loads();
            if let Some(kind) = active_bg_menu {
                let _ = ui.prepare_menu_for_open(kind);
            }
        }
        let mut bl2_mission_turn_in_ready = false;
        if mission_turn_in_open
            && self.front_end_menu.is_none()
            && self.pause_menu.is_none()
        {
            bl2_mission_turn_in_ready =
                self.encode_mission_turn_in_modal(device, encoder, target, size, dt.as_secs_f32())?;
        }
        if let Some(ui) = &mut self.ui {
            if let Some(ref fe_state) = self.front_end_menu {
                bl2_front_end_ready =
                    ui.encode_front_end(device, queue, encoder, target, size, fe_state)?;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    super::set_load_character_active(bridge, ui.is_load_character_open());
                }
            } else if let Some(ref pause_state) = self.pause_menu {
                if let Some(bridge) = self.action_bridge.as_ref() {
                    super::set_load_character_active(bridge, false);
                }
                bl2_pause_ready = ui.encode_pause_or_options(
                    device,
                    queue,
                    encoder,
                    target,
                    size,
                    pause_state,
                    self.pause_options_open,
                    self.pause_options_menu.as_ref(),
                )?;
            } else if mission_turn_in_open {
                // Real BL2 `UI_Mission.MissionInterface` modal already encoded above.
            } else if let Some(ref ft_state) = self.fast_travel_menu {
                bl2_fast_travel_ready =
                    ui.encode_fast_travel(device, queue, encoder, target, size, ft_state)?;
            } else if let Some(ref vendor_view) = self.vendor_ui {
                let tab_override = self.vendor_thumb_payload.as_ref().and_then(|p| p.tab_override);
                ui.set_vendor_details(self.vendor_details.clone());
                if tab_override.is_some() && ui.bl2_vendor_driver().is_none() {
                    let _ = ui.render_vendor(device, queue, size, vendor_view);
                }
                ui.set_vendor_tab_override(tab_override);
                bl2_vendor_ready =
                    ui.encode_vendor(device, queue, encoder, target, size, vendor_view)?;
            } else if !in_respawn_cinematic {
                if self.inventory_ui.is_none()
                    && let Some(ref scope) = effective_scope_overlay
                    && scope.alpha > 0.01
                {
                    let scope_family = self
                        .loadout_hud
                        .as_ref()
                        .map(|h| h.weapon_family)
                        .or_else(|| self.weapons.as_ref().map(LoadoutVisuals::active_family))
                        .unwrap_or(WeaponFamily::Pistol);
                    let scope_mfr = self
                        .loadout_hud
                        .as_ref()
                        .map(|h| h.manufacturer.as_str());
                    bl2_scope_ready = ui.encode_scope(
                        device,
                        encoder,
                        target,
                        size,
                        scope,
                        scope_family,
                        scope_mfr,
                    )?;
                }
                if self.inventory_ui.is_some() || self.inv_presentation.is_closing_fade(false) {
                    ui.set_inventory_presentation(
                        self.inv_presentation.sway_yaw_deg(),
                        self.inv_presentation.sway_pitch_deg(),
                        self.inv_presentation.transition_t(),
                    );
                }
                let bl2_state = (self.inventory_ui.is_none() && ui.has_bl2_hud()).then(|| {
                    let mut st = build_bl2_hud_state_from_snapshot(
                        self.hud.as_ref(),
                        self.loadout_hud.as_ref(),
                        self.mission_tracker.as_ref(),
                        self.down_phase,
                        self.ffyl_remaining_ratio,
                        self.second_wind_active,
                        self.status_toast.as_deref(),
                        self.injured_tip.as_deref(),
                        self.interact_prompt.as_deref(),
                    )
                    .with_vehicle(resolve_live_vehicle_hud_state(
                    self.bridged_vehicle_hud.as_ref(),
                    self.driving_vehicle_hud.as_ref(),
                ));
                    if let Some((cur, max)) = self.grenade_counts {
                        st.grenades = cur.min(max);
                        st.grenades_max = max;
                    }
                    st.level_up_count = self.level_up_count;
                    // Decouple crosshair/ammo HUD from 3D weapon mesh readiness: authoritative
                    // equipped state comes from `loadout_hud` / `pending_active_slot`, not GPU meshes.
                    if self.loadout_hud.is_none() && self.pending_active_slot.is_none() {
                        st.weapon_out = false;
                    }
                    let boss_card_active = self.boss_intro_card.is_some();
                    let (live_echo, live_subtitle, live_subtitle_dur) = if boss_card_active {
                        (None, None, None)
                    } else {
                        resolve_live_echo_and_subtitle(
                            self.audio.is_some(),
                            self.audio_saw_story_dialog,
                            self.audio.as_ref().and_then(|a| a.engine().active_dialog()),
                            self.audio.as_ref().is_some_and(|a| {
                                a.engine().has_pending_dialog_audio()
                                    || a.engine().dialog_queue().pending_count() > 0
                            }),
                            self.echo_caller.as_ref(),
                            self.dialog_subtitle
                                .as_ref()
                                .map(|sub| (sub.speaker.clone(), sub.line.clone())),
                        )
                    };
                    st.hud_booted = self.hud_booted;
                    st.boss_intro_card = self.boss_intro_card.clone();
                    st.world_discovery = (!boss_card_active)
                        .then(|| active_world_discovery.clone())
                        .flatten();
                    st.echo_caller = live_echo;
                    st.mission_fanfare = (!boss_card_active).then(|| self.mission_fanfare.clone()).flatten();
                    st.hud_bootup = (!boss_card_active).then_some(self.hud_bootup).flatten();
                    st.world_waypoint = (!boss_card_active).then_some(self.world_waypoint).flatten();
                    st.dialog_subtitle = live_subtitle;
                    st.dialog_subtitle_duration_sec = live_subtitle_dur;
                    if !boss_card_active && !self.xp_popups.is_empty() {
                        st.xp_popups = self
                            .xp_popups
                            .iter()
                            .take(crate::hud_movie::HUD_MAX_XP_POPUPS)
                            .map(|p| {
                                let max_age = if p.max_age_s.is_finite() && p.max_age_s > 1e-4 {
                                    p.max_age_s
                                } else {
                                    1.6
                                };
                                let age = if p.age_s.is_finite() { p.age_s } else { 0.0 };
                                (p.xp_amount, (age / max_age).clamp(0.0, 1.0))
                            })
                            .collect();
                    }
                    if ui.is_bl2_minimap_ready()
                        && let Some(ref mm) = self.minimap
                        && mm.visible
                    {
                        st.show_minimap = true;
                        st.minimap = Some(hud_minimap_state_from_overlay(mm));
                    }
                    st
                });
                if let Some(ui_snap) = ui.encode_with_bl2_ui(
                    device,
                    encoder,
                    target,
                    size,
                    dt.as_secs_f32(),
                    self.hud.as_ref(),
                    bl2_state.as_ref(),
                    self.inventory_ui.as_deref(),
                )? {
                    let ui_rendered = !ui_snap.movies.is_empty() && ui_snap.backend_wgpu;
                    hud_ui_rendered = ui_snap.backend_wgpu && ui.has_active_hud_movies();
                    bl2_hud_ready = hud_ui_rendered && ui.is_bl2_hud_ready();
                    bl2_inv_ready = ui_rendered
                        && (ui.is_bl2_inventory_ready() || ui.is_active_native_non_inventory_ready());
                    self.report.borrow_mut().ui = Some(ui_snap);
                }
                if self.inv_presentation.is_closing_fade(self.inventory_ui.is_some()) {
                    ui.encode_inventory_closing_fade(
                        encoder,
                        target,
                        size.0,
                        size.1,
                        self.inv_presentation.transition_t(),
                    );
                }
            }
        }
        if let Some(ui) = self.ui.as_mut() {
            let special_sounds = ui.drain_special_ui_sounds();
            if let Some(audio) = self.audio.as_mut() {
                for sound_name in special_sounds {
                    if let Some(wwise_event) = wwise_event_for_special_ui_sound(&sound_name) {
                        let _ = audio.engine_mut().play_event(wwise_event, 0.85);
                    }
                }
            }
        }
        let hud_ui_encode_ms = perf_ui_start.map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0);
        if bl2_vendor_ready
            && self.vendor_ui.is_some()
            && let Some(format) = self.format
            && let Some(payload) = self.vendor_thumb_payload.as_ref()
            && let Some(v_layout) = self.ui.as_ref().and_then(WindowedUiLayer::vendor_visual_layout)
        {
            encode_vendor_3d_thumbs(
                device,
                queue,
                encoder,
                target,
                format,
                size,
                v_layout,
                payload,
                &self.cooked,
                &mut self.inventory_thumbs,
                self.thumb_weapon_builder
                    .as_deref_mut()
                    .or_else(|| self.weapon_builder.as_deref_mut()),
                self.gear_builder.as_deref_mut(),
            );
        }
        if let Some(inv_view) = self.inventory_ui.as_deref() {
            if wants_inv_3d
                && bl2_inv_ready
                && !inv_view.inspect_open
                && let Some(format) = self.format
                && let Some(layout) = self.ui.as_ref().and_then(WindowedUiLayer::inventory_visual_layout)
            {
                let active_tilt = self.ui.as_ref().and_then(WindowedUiLayer::active_inventory_tilt);
                let thumbs = self
                    .inventory_thumbs
                    .get_or_insert_with(|| InventoryThumbLayer::new(device, format, self.cooked.clone()));
                prime_equipped_weapon_thumbs(device, queue, thumbs, inv_view, self.weapons.as_ref());
                let thumb_budget = if is_first_open_frame {
                    0
                } else {
                    DEFAULT_MAX_THUMBS_PER_FRAME
                };
                thumbs.encode_with_tilt(
                    device,
                    queue,
                    encoder,
                    target,
                    format,
                    size,
                    inv_view,
                    layout,
                    active_tilt,
                    thumb_budget,
                    self.thumb_weapon_builder
                        .as_deref_mut()
                        .or_else(|| self.weapon_builder.as_deref_mut()),
                    self.gear_builder.as_deref_mut(),
                );
            }
            self.last_inventory_open = true;
        } else if self.last_inventory_open {
            if let Some(thumbs) = &mut self.inventory_thumbs {
                thumbs.clear_base_mesh_cache();
            }
            if let Some(ui) = self.ui.as_mut() {
                ui.set_inventory_hover(None, None);
                let _ = ui.clear_non_inventory_hover();
            }
            self.inventory_pointer.reset();
            self.last_cursor_physical_pos = None;
            self.last_inventory_open = false;
        }
        if let Some(overlay) = &self.overlay {
            let mut rects = if let Some(fe_state) = self.front_end_menu.as_ref() {
                if bl2_front_end_ready {
                    Vec::new()
                } else {
                    crate::overlay::rects_interact_prompt(
                        size.0,
                        size.1,
                        fe_state.header_title(),
                    )
                }
            } else if let Some(pause_state) = self.pause_menu.as_ref() {
                if bl2_pause_ready {
                    Vec::new()
                } else {
                    crate::overlay::rects_pause_menu_overlay(size.0, size.1, pause_state)
                }
            } else if mission_turn_in_open {
                if bl2_mission_turn_in_ready {
                    Vec::new()
                } else if let Some(fb) = self
                    .mission_turn_in
                    .as_ref()
                    .and_then(|h| h.borrow().fallback_overlay())
                {
                    let mut r = crate::overlay::rects_status_toast(
                        size.0,
                        size.1,
                        &format!("{}: {}", fb.header, fb.title),
                    );
                    let mut detail = fb.tooltips.clone();
                    if let Some(ref gear) = fb.gear_summary {
                        detail = format!("{gear}  |  {detail}");
                    } else if let Some(ref xp) = fb.xp_text {
                        detail = format!("{xp}  |  {detail}");
                    }
                    r.extend(crate::overlay::rects_interact_prompt(
                        size.0,
                        size.1,
                        &detail,
                    ));
                    r
                } else {
                    Vec::new()
                }
            } else if self.fast_travel_menu.is_some() {
                if bl2_fast_travel_ready {
                    Vec::new()
                } else {
                    crate::overlay::rects_interact_prompt(size.0, size.1, "FAST TRAVEL")
                }
            } else if let Some(inv_view) = self.inventory_ui.as_deref() {
                crate::overlay::rects_inventory_overlay(size.0, size.1, inv_view, bl2_inv_ready)
            } else if let Some(vendor_view) = self.vendor_ui.as_ref() {
                if bl2_vendor_ready {
                    Vec::new()
                } else {
                    crate::overlay::rects_vendor_overlay(size.0, size.1, vendor_view)
                }
            } else if in_respawn_cinematic {
                Vec::new()
            } else {
                let mut r = crate::overlay::rects_first_person_gated(
                    size.0,
                    size.1,
                    self.shot.as_ref(),
                    self.hud.as_ref(),
                    self.loadout_hud.as_ref(),
                    has_3d_viewmodel,
                    !hud_ui_rendered,
                    !bl2_hud_ready,
                    &vp,
                );
                if self.hide_hip_crosshair {
                    strip_center_hip_crosshair_rects(&mut r, size.0, size.1);
                }
                if !bl2_hud_ready && !self.has_native_hud_movie() && !self.enemy_health_bars.is_empty() {
                    r.extend(crate::overlay::rects_enemy_health_bars(
                        size.0,
                        size.1,
                        &vp,
                        &self.enemy_health_bars,
                    ));
                }
                if !self.floating_damage.is_empty() {
                    r.extend(crate::overlay::rects_floating_damage_numbers(
                        size.0,
                        size.1,
                        &vp,
                        &self.floating_damage,
                    ));
                }
                let boss_card_active = self.boss_intro_card.is_some();
                let mut subtitle_top_y: Option<f32> = None;
                let live_audio_sub_active = self
                    .audio
                    .as_ref()
                    .and_then(|a| a.engine().active_dialog())
                    .is_some_and(|line| !line.subtitle_text.trim().is_empty());
                let live_audio_pending = self.audio.as_ref().is_some_and(|a| {
                    a.engine().has_pending_dialog_audio()
                        || a.engine().dialog_queue().pending_count() > 0
                });
                let subtitle_active = if self.audio.is_some() {
                    if live_audio_sub_active {
                        true
                    } else if live_audio_pending || self.audio_saw_story_dialog {
                        false
                    } else {
                        self.dialog_subtitle
                            .as_ref()
                            .is_some_and(|s| !s.line.trim().is_empty() && s.remaining_sec > 0.0)
                    }
                } else {
                    self.dialog_subtitle
                        .as_ref()
                        .is_some_and(|s| !s.line.trim().is_empty() && s.remaining_sec > 0.0)
                };
                if !boss_card_active && subtitle_active && bl2_hud_ready {
                    subtitle_top_y = Some(
                        size.1 as f32
                            * (crate::hud_movie::SUBTITLE_MIN_TOP_Y as f32
                                / crate::hud_movie::HUD_STAGE_HEIGHT as f32),
                    );
                }
                let bl2_minimap_ready = self
                    .ui
                    .as_ref()
                    .is_some_and(WindowedUiLayer::is_bl2_minimap_ready);
                let has_wd3_scope = !bl2_scope_ready && effective_scope_overlay.is_some();
                if has_wd3_scope
                    || (!bl2_minimap_ready && self.minimap.is_some())
                    || self.hitmarker.is_some()
                    || !self.directional_damage.is_empty()
                    || !self.xp_popups.is_empty()
                    || self.level_up_banner.is_some()
                    || self.boss_intro_card.is_some()
                {
                    let mut wd3 = OverlayRenderer::new();
                    if !bl2_scope_ready
                        && let Some(ref scope) = effective_scope_overlay
                    {
                        wd3.push_scope_overlay(size, scope);
                    }
                    if !bl2_minimap_ready
                        && let Some(ref mm) = self.minimap
                    {
                        wd3.push_minimap(size, mm);
                    }
                    if !bl2_hud_ready
                        && !boss_card_active
                        && let Some(ref hm) = self.hitmarker
                    {
                        wd3.push_hitmarker(size, hm);
                    }
                    if !bl2_hud_ready && !boss_card_active && !self.directional_damage.is_empty() {
                        wd3.push_directional_damage(size, &self.directional_damage);
                    }
                    let suppress_fallback_xp =
                        bl2_hud_ready || self.ui.as_ref().is_some_and(WindowedUiLayer::has_bl2_hud);
                    if !suppress_fallback_xp
                        && !boss_card_active
                        && (!self.xp_popups.is_empty() || self.level_up_banner.is_some())
                    {
                        let xp_above_y = xp_banner_clearance_top_y(
                            size.1,
                            subtitle_top_y,
                            self.hud_bootup.is_some_and(|b| b.active),
                        );
                        wd3.push_xp_and_level_up_above(
                            size,
                            &self.xp_popups,
                            self.level_up_banner.as_ref(),
                            xp_above_y,
                        );
                    }
                    if !bl2_hud_ready
                        && let Some(ref card) = self.boss_intro_card
                    {
                        wd3.push_boss_intro_card(size, card);
                    }
                    r.extend(wd3.into_rects());
                }
                if !bl2_hud_ready
                    && let Some(prompt) = self.interact_prompt.as_deref()
                {
                    r.extend(crate::overlay::rects_interact_prompt(size.0, size.1, prompt));
                }
                append_down_and_toast_overlay_rects(
                    &mut r,
                    size.0,
                    size.1,
                    self.down_phase,
                    self.ffyl_remaining_ratio,
                    self.second_wind_active,
                    self.status_toast.as_deref(),
                    bl2_hud_ready,
                );
                let (hp_p, sh_p, layout) = Self::compute_hud_warning_pulses_and_layout(
                    self.hud.as_ref(),
                    self.down_phase,
                    self.vfx_sim_time.as_secs_f32(),
                    size,
                );
                self.live_hud_warning_state = LiveHudWarningState {
                    low_health_pulse: hp_p,
                    shield_depleted_pulse: sh_p,
                    viewport_layout: layout,
                };
                if !boss_card_active && self.hud_booted {
                    Self::append_hud_warning_pulse_overlay_rects(
                        &mut r,
                        hp_p,
                        sh_p,
                        layout,
                        bl2_hud_ready,
                    );
                }
                if !bl2_hud_ready
                    && let Some((notice, _)) = self.active_respawn_notice.as_ref()
                {
                    r.extend(crate::overlay::rects_reconstruction_notice_overlay(
                        size.0,
                        size.1,
                        &notice.title,
                        &notice.body,
                        notice.fee,
                        notice.remaining_cash,
                        bl2_hud_ready,
                    ));
                }
                r
            };
            append_kismet_or_opening_fade_rect(
                &mut rects,
                size,
                self.kismet_camera_fade.as_ref(),
                self.opening_fade_from_white_alpha,
            );
            append_matinee_director_fade_rect(
                &mut rects,
                size,
                self.matinee_director_camera
                    .as_ref()
                    .and_then(|c| c.fade_alpha)
                    .or(self.live_matinee_fade_alpha),
            );
            if !rects.is_empty() {
                overlay.encode(queue, encoder, target, size, &rects);
            }
        }
        if perf_log {
            let total_encode_ms = perf_total_start.map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0);
            let (hud_hits, hud_misses) = self
                .ui
                .as_ref()
                .map_or((0, 0), WindowedUiLayer::hud_cache_stats);
            if let Some(line) = self.perf_log.record_frame(
                vis_draws,
                culled_draws,
                scene_encode_ms,
                hud_ui_encode_ms,
                prewarm_encode_ms,
                total_encode_ms,
                light_uploaded,
                self.last_light_upload_count,
                hud_hits,
                hud_misses,
            ) {
                eprintln!("{line}");
            }
        }
        Ok(())
    }

    fn presented(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Result<(), String> {
        let now = Instant::now();
        self.presented += 1;
        if self.presented == 1
            && !self.startup_profile_logged_frame1
            && let Some(t0) = self.startup_wall_t0
        {
            self.startup_profile_logged_frame1 = true;
            if std::env::var_os("OPENWILLOW_PROFILE_STARTUP")
                .is_some_and(|v| !v.is_empty() && v != "0")
            {
                eprintln!(
                    "[STARTUP_PROFILE] TOTAL_WALL_MS={}",
                    ow_core::fmt::fmt_f(
                        now.saturating_duration_since(t0).as_secs_f64() * 1000.0,
                        2,
                    )
                );
            }
        }
        {
            let mut report = self.report.borrow_mut();
            let interval = self.last_present.map(|last| now.duration_since(last));
            if let Some(iv) = interval {
                report.draw.intervals.push(iv);
            }
            if self.measuring_first_open && !self.recorded_first_open {
                let open_dur = interval.unwrap_or_else(|| {
                    self.first_open_encode_start
                        .map_or(Duration::ZERO, |s| now.saturating_duration_since(s))
                });
                report.first_inventory_open_ms = Some(open_dur.as_secs_f64() * 1000.0);
                self.recorded_first_open = true;
                self.measuring_first_open = false;
            } else if self.inventory_ui.is_some()
                && let Some(iv) = interval
            {
                report.inventory_open_intervals.push(iv);
            }
            report.draw.size = self.size;
        }
        self.last_present = Some(now);
        match self.start_shot.take() {
            Some((frame, path)) if start_shot_due(frame, self.presented, self.finished) => {
                let shot = self.shoot(device, queue, &path);
                self.report.borrow_mut().start_shot = Some(shot);
            }
            other => self.start_shot = other,
        }
        if self.finished
            && let Some(path) = self.end_shot.take()
        {
            let shot = self.shoot(device, queue, &path);
            self.report.borrow_mut().end_shot = Some(shot);
        }
        if let Some(snap_path) = self.pending_live_tune_snapshot.take() {
            let png_res = self.shoot(device, queue, &snap_path);
            let cam_path = companion_camera_telemetry_path(&snap_path);
            let cam_res = if let Some(view) = self.view {
                let rot_u16 = [
                    (view.rotation.pitch.rem_euclid(65536)) as u16,
                    (view.rotation.yaw.rem_euclid(65536)) as u16,
                    (view.rotation.roll.rem_euclid(65536)) as u16,
                ];
                let active_fov = self
                    .effective_fov_deg
                    .filter(|f| f.is_finite())
                    .unwrap_or(self.fov_deg as f32);
                let active_tod = self
                    .renderer
                    .as_ref()
                    .and_then(|r| r.sky_time_of_day())
                    .or(self.live_time_of_day);
                let map_label = if self.map_name.is_empty() {
                    "unknown"
                } else {
                    self.map_name.as_str()
                };
                crate::live_tune::write_camera_telemetry_json(
                    &cam_path,
                    map_label,
                    view.eye,
                    rot_u16,
                    active_fov,
                    active_tod,
                )
            } else {
                Err("no active camera view yet".to_string())
            };
            match (&png_res, &cam_res) {
                (Ok(saved_png), Ok(())) => eprintln!(
                    "[live-tune] saved snapshot -> {} | camera telemetry -> {}",
                    saved_png.display(),
                    cam_path.display()
                ),
                (Ok(saved_png), Err(err)) => eprintln!(
                    "[live-tune] saved snapshot -> {} | camera telemetry failed: {err}",
                    saved_png.display()
                ),
                (Err(err), Ok(())) => eprintln!(
                    "[live-tune] snapshot failed ({}): {err} | camera telemetry -> {}",
                    snap_path.display(),
                    cam_path.display()
                ),
                (Err(png_err), Err(cam_err)) => eprintln!(
                    "[live-tune] snapshot failed ({}): {png_err} | camera telemetry failed: {cam_err}",
                    snap_path.display()
                ),
            }
        }
        Ok(())
    }
}

impl crate::app::AdapterDrawer for PlayDrawer {
    fn configure_adapter(&mut self, device_type: wgpu::DeviceType) {
        PlayDrawer::configure_adapter(self, device_type);
    }

    fn configure_wgpu_context(&mut self, instance: wgpu::Instance, adapter: wgpu::Adapter) {
        PlayDrawer::configure_wgpu_context(self, instance, adapter);
    }

    fn desired_presentation_settings(&self) -> Option<(bool, Option<u32>)> {
        if self.last_applied_options_rev == 0 {
            return None;
        }
        Some((self.user_options.vsync, self.user_options.fps_cap.as_fps()))
    }
}

/// Collects deterministic sorted `(path, len, mtime)` source stamps for all `.tfc` and `.upk`
/// files inside `cooked_dir` so `W6-5`'s [`crate::render::GpuTextureDiskCache`] works whenever
/// `--game <install>` is passed and invalidates on both `.tfc` texture-stream and inline `.upk`
/// lightmap/shadowmap/texture changes (Wave 6 W6-9).
pub fn collect_cooked_tfc_source_stamps(cooked_dir: &Path) -> Vec<crate::render::SourceFileStamp> {
    let Ok(entries) = std::fs::read_dir(cooked_dir) else {
        return Vec::new();
    };
    let mut paths = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_source = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("tfc") || e.eq_ignore_ascii_case("upk"));
        if is_source && path.is_file() {
            paths.push(path);
        }
    }
    paths.sort();
    let mut stamps = Vec::with_capacity(paths.len());
    for path in paths {
        if let Ok(stamp) = crate::render::SourceFileStamp::from_path(&path) {
            stamps.push(stamp);
        }
    }
    stamps
}

/// Linear RGB tint for transient GPU combat lights spawned from [`VfxElement`] flashes/bursts
/// (lane WFG-INT / WF4; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
const fn vfx_element_light_rgb(elem: VfxElement) -> [f32; 3] {
    match elem {
        VfxElement::Kinetic => [1.0, 0.78, 0.45],
        VfxElement::Fire => [1.0, 0.35, 0.08],
        VfxElement::Shock => [0.25, 0.72, 1.0],
        VfxElement::Corrosive => [0.35, 1.0, 0.22],
        VfxElement::Explosive => [1.0, 0.65, 0.15],
        VfxElement::Slag => [0.75, 0.22, 1.0],
    }
}

/// Blends a non-Sanctuary [`crate::fast_travel_station::BiomeAtmosphereHint`] subtly into the
/// active scene [`Lighting`] without altering `Sanctuary_P` or `Menumap` (where `hint` is `None`;
/// lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
pub(super) fn apply_biome_atmosphere_to_lighting(
    mut base: Lighting,
    hint: Option<crate::fast_travel_station::BiomeAtmosphereHint>,
) -> Lighting {
    let Some(h) = hint else {
        return base;
    };
    let blend = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
        let w = t.clamp(0.0, 1.0);
        [
            a[0] * (1.0 - w) + b[0] * w,
            a[1] * (1.0 - w) + b[1] * w,
            a[2] * (1.0 - w) + b[2] * w,
        ]
    };
    base.sky_upper = blend(base.sky_upper, h.ambient_tint, 0.25);
    base.sky_lower = blend(base.sky_lower, h.fog_tint, 0.20);
    base.sun = blend(base.sun, h.sun_tint, 0.20);
    if h.fog_density.is_finite() && h.fog_density > 0.0 {
        if base.fog.max_opacity <= 0.0 {
            base.fog.color = h.fog_tint;
            base.fog.start = 1800.0;
            base.fog.end = 18_000.0;
            base.fog.max_opacity = (h.fog_density * 0.55).clamp(0.05, 0.45);
        } else {
            // Preserve valid cooked FogParams (e.g. Glacial_Light luminous fog) without ever
            // overriding start/end/max_opacity or darkening bright cooked fog luminance
            // (lanes PARITY-A / PARITY-WIRE; UNVERIFIED host stand-in).
            let luma = |c: [f32; 3]| -> f32 { 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2] };
            let orig_luma = luma(base.fog.color);
            let tinted = blend(base.fog.color, h.fog_tint, 0.15);
            let tinted_luma = luma(tinted);
            base.fog.color = if orig_luma > 1e-4 && tinted_luma > 1e-4 && tinted_luma < orig_luma {
                let scale = (orig_luma / tinted_luma).min(1.25);
                [tinted[0] * scale, tinted[1] * scale, tinted[2] * scale]
            } else {
                tinted
            };
        }
    }
    base
}

/// Renders a clean colored 3D digistruct wireframe proxy for deployed Action Skill actors
/// (Axton Sabre Turret, Zer0 Holographic Decoy, Gaige Deathtrap; lane PHASE-BC-LIVE-WIRE,
/// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
pub(super) fn render_deployed_actor_proxy(
    vfx: &mut VfxState,
    archetype: crate::skill_effects::ActionSkillArchetype,
    actor: &crate::skill_effects::DeployedActorState,
) {
    if !actor.active || !actor.position.iter().all(|c| c.is_finite()) {
        return;
    }
    let p = actor.position;
    let (color, half_w, height) = match archetype {
        crate::skill_effects::ActionSkillArchetype::DeployTurret => ([2.2, 1.85, 0.45], 26.0f32, 68.0f32),
        crate::skill_effects::ActionSkillArchetype::StealthDecoy => ([0.35, 2.2, 2.8], 22.0f32, 118.0f32),
        crate::skill_effects::ActionSkillArchetype::SummonCompanion => ([1.65, 0.55, 2.9], 32.0f32, 92.0f32),
        _ => ([0.6, 2.0, 2.6], 24.0f32, 80.0f32),
    };
    let top = [p[0], p[1], p[2] + height];
    let c0 = [p[0] - half_w, p[1] - half_w, p[2]];
    let c1 = [p[0] + half_w, p[1] - half_w, p[2]];
    let c2 = [p[0] + half_w, p[1] + half_w, p[2]];
    let c3 = [p[0] - half_w, p[1] + half_w, p[2]];
    let _ = vfx.spawn_tracer(c0, c1, color);
    let _ = vfx.spawn_tracer(c1, c2, color);
    let _ = vfx.spawn_tracer(c2, c3, color);
    let _ = vfx.spawn_tracer(c3, c0, color);
    let _ = vfx.spawn_tracer(c0, top, color);
    let _ = vfx.spawn_tracer(c1, top, color);
    let _ = vfx.spawn_tracer(c2, top, color);
    let _ = vfx.spawn_tracer(c3, top, color);
}

/// Renders a clean colored 3D digistruct wireframe proxy for a deployed Catch-A-Ride vehicle
/// plus glowing afterburner thruster trails while boosting (lane PHASE-BC-LIVE-WIRE, AI-assisted
/// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
pub(super) fn render_vehicle_proxy(
    vfx: &mut VfxState,
    proxy: &crate::vehicles::VehicleRenderProxy,
) {
    if !proxy.position.iter().all(|c| c.is_finite())
        || !proxy.half_extents.iter().all(|c| c.is_finite())
    {
        return;
    }
    let cy = cos_f64(proxy.yaw_rad);
    let sy = sin_f64(proxy.yaw_rad);
    let fwd = [cy, sy, 0.0];
    let right = [-sy, cy, 0.0];
    let hx = f64::from(proxy.half_extents[0].max(20.0));
    let hy = f64::from(proxy.half_extents[1].max(20.0));
    let hz = f64::from(proxy.half_extents[2].max(20.0));
    let to_world = |lx: f64, ly: f64, lz: f64| -> [f32; 3] {
        [
            (proxy.position[0] + fwd[0] * lx + right[0] * ly) as f32,
            (proxy.position[1] + fwd[1] * lx + right[1] * ly) as f32,
            (proxy.position[2] + lz) as f32,
        ]
    };
    let primary = [
        proxy.primary_rgb[0] * 2.2,
        proxy.primary_rgb[1] * 2.2,
        proxy.primary_rgb[2] * 2.2,
    ];
    let accent = [
        proxy.accent_rgb[0] * 2.6,
        proxy.accent_rgb[1] * 2.6,
        proxy.accent_rgb[2] * 2.6,
    ];
    let b0 = to_world(hx, -hy, 12.0);
    let b1 = to_world(hx, hy, 12.0);
    let b2 = to_world(-hx, hy, 12.0);
    let b3 = to_world(-hx, -hy, 12.0);
    let t0 = to_world(hx * 0.65, -hy * 0.8, hz * 1.6);
    let t1 = to_world(hx * 0.65, hy * 0.8, hz * 1.6);
    let t2 = to_world(-hx * 0.85, hy * 0.8, hz * 1.6);
    let t3 = to_world(-hx * 0.85, -hy * 0.8, hz * 1.6);
    // Lower chassis frame.
    let _ = vfx.spawn_tracer(b0, b1, primary);
    let _ = vfx.spawn_tracer(b1, b2, primary);
    let _ = vfx.spawn_tracer(b2, b3, primary);
    let _ = vfx.spawn_tracer(b3, b0, primary);
    // Upper rollcage frame.
    let _ = vfx.spawn_tracer(t0, t1, accent);
    let _ = vfx.spawn_tracer(t1, t2, accent);
    let _ = vfx.spawn_tracer(t2, t3, accent);
    let _ = vfx.spawn_tracer(t3, t0, accent);
    // Corner pillars.
    let _ = vfx.spawn_tracer(b0, t0, primary);
    let _ = vfx.spawn_tracer(b1, t1, primary);
    let _ = vfx.spawn_tracer(b2, t2, primary);
    let _ = vfx.spawn_tracer(b3, t3, primary);
    // Afterburner boost exhaust trails behind rear bumper when boosting.
    if proxy.boost_glow.is_finite() && proxy.boost_glow > 0.05 {
        let trail_len = 90.0 + f64::from(proxy.boost_glow.clamp(0.0, 1.0)) * 180.0;
        let flame = [0.45, 2.25, 3.6];
        let l_start = to_world(-hx, -hy * 0.45, hz * 0.6);
        let l_end = to_world(-hx - trail_len, -hy * 0.45, hz * 0.6);
        let r_start = to_world(-hx, hy * 0.45, hz * 0.6);
        let r_end = to_world(-hx - trail_len, hy * 0.45, hz * 0.6);
        let _ = vfx.spawn_tracer(l_start, l_end, flame);
        let _ = vfx.spawn_tracer(r_start, r_end, flame);
    }
}

/// Formats a compact Catch-A-Ride driving HUD indicator line (`UNVERIFIED` host stand-in).
pub(super) fn resolve_live_vehicle_hud_state(
    bridged: Option<&crate::hud_movie::VehicleHudState>,
    snap: Option<&crate::sim::DrivingVehicleHudSnapshot>,
) -> Option<crate::hud_movie::VehicleHudState> {
    if let Some(veh) = bridged {
        return Some(veh.clone());
    }
    let snap = snap?;
    let mut hud = crate::hud_movie::VehicleHudState::new_outrunner(
        snap.health,
        snap.max_health,
        snap.boost_fuel,
        snap.boost_active,
        crate::hud_movie::VehicleSeatKind::Driver,
    );
    hud.vehicle_name = snap.chassis_label.to_ascii_uppercase();
    Some(hud)
}

pub(super) fn format_driving_vehicle_hud(hud: &crate::sim::DrivingVehicleHudSnapshot) -> String {
    let spd = if hud.speed_uu.is_finite() {
        hud.speed_uu.max(0.0).round() as i32
    } else {
        0
    };
    let boost_pct = if hud.boost_fuel.is_finite() {
        (hud.boost_fuel.clamp(0.0, 1.0) * 100.0).round() as i32
    } else {
        0
    };
    let hp = if hud.health.is_finite() {
        hud.health.max(0.0).round() as i32
    } else {
        0
    };
    let max_hp = if hud.max_health.is_finite() {
        hud.max_health.max(1.0).round() as i32
    } else {
        1
    };
    let turbo = if hud.boost_active { " TURBO" } else { "" };
    format!(
        "{} [{}]  |  SPD {spd}  |  BOOST {boost_pct}%{turbo}  |  HP {hp}/{max_hp}",
        hud.chassis_label, hud.turret_label
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_light_upload_predicate_skips_when_empty_and_stationary_and_uploads_on_move_or_transient() {
        let origin = [100.0, 200.0, 50.0];

        // 0 static lights + 0 transient lights + no prior transient -> skip completely (even on first frame).
        assert!(!should_reupload_dynamic_lights(false, false, None, false, origin));

        // First frame with static lights -> upload immediately.
        assert!(should_reupload_dynamic_lights(true, false, None, false, origin));

        // Stationary or small movement (<= 24.0 uu) with no transient lights -> skip.
        assert!(!should_reupload_dynamic_lights(
            true,
            false,
            Some(origin),
            false,
            origin
        ));
        assert!(!should_reupload_dynamic_lights(
            true,
            false,
            Some(origin),
            false,
            [origin[0] + 24.0, origin[1], origin[2]]
        ));
        assert!(!should_reupload_dynamic_lights(
            true,
            false,
            Some(origin),
            false,
            [origin[0] + 12.0, origin[1] + 12.0, origin[2] + 12.0] // sqrt(432) ~ 20.78 <= 24.0
        ));

        // Movement > 24.0 uu -> upload immediately.
        assert!(should_reupload_dynamic_lights(
            true,
            false,
            Some(origin),
            false,
            [origin[0] + 24.1, origin[1], origin[2]]
        ));
        assert!(should_reupload_dynamic_lights(
            true,
            false,
            Some(origin),
            false,
            [origin[0] + 15.0, origin[1] + 15.0, origin[2] + 15.0] // sqrt(675) ~ 25.98 > 24.0
        ));

        // Transient light appearing (muzzle flash / Phaselock orb) -> upload immediately even when stationary
        // and even when there are no static lights.
        assert!(should_reupload_dynamic_lights(
            true,
            true,
            Some(origin),
            false,
            origin
        ));
        assert!(should_reupload_dynamic_lights(
            false,
            true,
            Some(origin),
            false,
            origin
        ));

        // Transient light just expired (`last_had_transient == true`) -> upload immediately to clear GPU state.
        assert!(should_reupload_dynamic_lights(
            true,
            false,
            Some(origin),
            true,
            origin
        ));
        assert!(should_reupload_dynamic_lights(
            false,
            false,
            Some(origin),
            true,
            origin
        ));

        // Non-finite camera coordinates fail safe to uploading.
        assert!(should_reupload_dynamic_lights(
            true,
            false,
            Some(origin),
            false,
            [f32::NAN, 0.0, 0.0]
        ));
    }

    #[test]
    fn resolve_effective_device_type_honors_env_overrides_and_falls_back_to_detected() {
        // Integrated overrides win over DiscreteGpu detection (case- and whitespace-insensitive).
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::DiscreteGpu, Some("integrated")),
            wgpu::DeviceType::IntegratedGpu
        );
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::DiscreteGpu, Some(" IGPU ")),
            wgpu::DeviceType::IntegratedGpu
        );
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::Other, Some("LOW")),
            wgpu::DeviceType::IntegratedGpu
        );

        // Discrete overrides win over IntegratedGpu / VirtualGpu / Cpu detection.
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::IntegratedGpu, Some("discrete")),
            wgpu::DeviceType::DiscreteGpu
        );
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::VirtualGpu, Some("DGPU")),
            wgpu::DeviceType::DiscreteGpu
        );
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::Cpu, Some(" high ")),
            wgpu::DeviceType::DiscreteGpu
        );

        // Unset, empty, or unknown overrides fall back cleanly to the detected wgpu::DeviceType.
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::IntegratedGpu, None),
            wgpu::DeviceType::IntegratedGpu
        );
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::DiscreteGpu, Some("")),
            wgpu::DeviceType::DiscreteGpu
        );
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::VirtualGpu, Some("auto")),
            wgpu::DeviceType::VirtualGpu
        );
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::Other, Some("unknown")),
            wgpu::DeviceType::Other
        );

        // Startup notices stay concise and clear.
        assert!(gpu_profile_startup_notice(wgpu::DeviceType::IntegratedGpu).contains("IntegratedGpu fast mode active"));
        assert!(gpu_profile_startup_notice(wgpu::DeviceType::DiscreteGpu).contains("DiscreteGpu"));
    }

    #[test]
    fn perf_log_state_emits_n6_summary_every_60_frames_with_hud_hit_rate() {
        let mut state = PlayPerfLogState::default();
        let mut hits = 0u64;
        let mut misses = 0u64;

        // First 59 frames accumulate silently without emitting a summary line (15 misses + 45 hits = 75.0%).
        for i in 0..59 {
            if i % 4 == 0 {
                misses += 1;
            } else {
                hits += 1;
            }
            let uploaded = i == 0;
            let emitted = state.record_frame(400, 600, 1.5, 0.5, 0.2, 2.25, uploaded, 128, hits, misses);
            assert!(emitted.is_none(), "frame {} should not emit early", i + 1);
        }

        // Frame 60 emits the concise N6-compliant summary line and resets the window.
        hits += 1;
        let line = state
            .record_frame(400, 600, 1.5, 0.5, 0.2, 2.25, true, 128, hits, misses)
            .expect("60th frame must emit summary");
        assert!(line.contains("[OW_PERF] 60f:"), "line={line}");
        assert!(line.contains("draws=400/1000(culled=600)"), "line={line}");
        assert!(line.contains("scene=1.50ms"), "line={line}");
        assert!(line.contains("ui=0.50ms(hud_hit=75.0%)"), "line={line}");
        assert!(line.contains("prewarm=0.20ms"), "line={line}");
        assert!(line.contains("other=0.05ms"), "line={line}");
        assert!(line.contains("lights_up=2/60(n=128)"), "line={line}");
        assert!(line.contains("total=2.25ms"), "line={line}");

        // Next frame starts a fresh 60-frame window cleanly.
        assert!(
            state
                .record_frame(400, 600, 1.0, 0.25, 0.1, 1.5, false, 128, hits, misses)
                .is_none()
        );

        // `other` clamps cleanly to 0.00ms if sub-timers slightly exceed total due to clock jitter.
        let clamped = format_perf_log_line(60, 100, 50, 2.0, 1.0, 0.5, 50.0, 1, 16, 3.0);
        assert!(clamped.contains("prewarm=0.50ms other=0.00ms"), "clamped={clamped}");
    }

    #[test]
    fn integrated_or_cpu_device_classification_and_ui_propagation_contract() {
        assert!(is_integrated_or_cpu_device(wgpu::DeviceType::IntegratedGpu));
        assert!(is_integrated_or_cpu_device(wgpu::DeviceType::Cpu));
        assert!(!is_integrated_or_cpu_device(wgpu::DeviceType::DiscreteGpu));
        assert!(!is_integrated_or_cpu_device(wgpu::DeviceType::VirtualGpu));
        assert!(!is_integrated_or_cpu_device(wgpu::DeviceType::Other));

        let mut layer = WindowedUiLayer::new();
        assert!(!layer.is_integrated_gpu());
        assert_eq!(layer.ui_render_size((1280, 720)), (2560, 1440));
        layer.set_integrated_gpu(is_integrated_or_cpu_device(wgpu::DeviceType::IntegratedGpu));
        assert!(layer.is_integrated_gpu());
        assert_eq!(layer.ui_render_size((1280, 720)), (1280, 720));
        layer.set_integrated_gpu(is_integrated_or_cpu_device(wgpu::DeviceType::DiscreteGpu));
        assert!(!layer.is_integrated_gpu());
        assert_eq!(layer.ui_render_size((1280, 720)), (2560, 1440));
    }

    #[test]
    fn day_night_runtime_advances_lighting_smoothly_without_panicking_on_bad_dt() {
        use crate::daynight::{ColorCurve, ColorKeyframe, DayNightCycle, FloatCurve, FloatKeyframe};
        use crate::lighting::{SceneLights, Sun};
        use ow_core::units::Rotator;

        let base_lights = SceneLights {
            sun: Some(Sun {
                path: "TheWorld.PersistentLevel.DominantDirectionalLight_0".to_string(),
                level: "Synthetic_Light".to_string(),
                rotation: Rotator { pitch: -8000, yaw: 0, roll: 0 },
                color: [1.0, 1.0, 1.0],
                brightness: 1.0,
                tags_at: 0,
                light_guid: None,
            }),
            ..SceneLights::default()
        };
        let cycle = DayNightCycle {
            duration: 60.0,
            sun_color: Some(ColorCurve {
                points: vec![
                    ColorKeyframe { time: 0.0, rgb: [0.2, 0.4, 0.8] },
                    ColorKeyframe { time: 30.0, rgb: [1.0, 0.9, 0.7] },
                    ColorKeyframe { time: 60.0, rgb: [0.2, 0.4, 0.8] },
                ],
            }),
            sun_brightness: Some(FloatCurve {
                points: vec![
                    FloatKeyframe { time: 0.0, value: 0.5 },
                    FloatKeyframe { time: 30.0, value: 2.0 },
                    FloatKeyframe { time: 60.0, value: 0.5 },
                ],
            }),
            sky_upper_color: None,
            sky_upper_brightness: None,
            sky_lower_color: None,
            sky_lower_brightness: None,
            fog_color: None,
            fog_density: None,
            fog_brightness: None,
            fog_start: None,
            fog_height: None,
            sky_time_of_day: None,
        };
        let initial_lighting = Lighting::from_scene(&base_lights);
        let plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: crate::draw::PlanStats::default(),
        };
        let dummy_tex: TextureSource = Box::new(|_| Err("unused".to_string()));
        let mut drawer = PlayDrawer::new(
            plan,
            initial_lighting,
            dummy_tex,
            None,
            None,
            None,
            Rc::new(RefCell::new(PlayDrawReport::default())),
        )
        .with_day_night(base_lights, cycle, 0.0);

        // Non-finite, zero, and negative dt must be ignored safely.
        assert!(!drawer.advance_day_night(f32::NAN));
        assert!(!drawer.advance_day_night(f32::INFINITY));
        assert!(!drawer.advance_day_night(0.0));
        assert!(!drawer.advance_day_night(-1.0));

        // Positive dt advances the cycle smoothly from cool blue toward warm sunlight.
        assert!(drawer.advance_day_night(0.25));
        let after_step1 = drawer.lighting.sun;
        for _ in 0..240 {
            assert!(drawer.advance_day_night(0.25));
        }
        let after_many = drawer.lighting.sun;
        assert!(
            after_many[0] > after_step1[0] && after_many.iter().all(|c| c.is_finite()),
            "expected sun red channel to warm across synthetic Day/Night advance: {after_step1:?} -> {after_many:?}"
        );
    }

    #[test]
    fn xp_banner_clearance_lifts_above_active_bootup_banner_and_wide_subtitles() {
        // Inactive bootup forwards subtitle clearance unchanged.
        assert_eq!(xp_banner_clearance_top_y(720, None, false), None);
        assert_eq!(xp_banner_clearance_top_y(720, Some(466.0), false), Some(466.0));

        // Active bootup (`BOOT SEQUENCE INITIATED` / `WEAPON DISPLAY MODULE`, `y ~= 445..545`)
        // always lifts `+XP` popups above `432 / 720` even when subtitles are absent or lower.
        let y_no_sub = xp_banner_clearance_top_y(720, None, true).expect("bootup clearance");
        assert!((y_no_sub - 432.0).abs() < 1e-3, "got {y_no_sub}");
        let y_with_sub = xp_banner_clearance_top_y(720, Some(466.0), true).expect("bootup clearance");
        assert!((y_with_sub - 432.0).abs() < 1e-3, "got {y_with_sub}");
        // If a subtitle sits even higher than `432 / 720`, keep the higher (smaller Y) bound.
        assert_eq!(xp_banner_clearance_top_y(720, Some(400.0), true), Some(400.0));
        // Scales proportionally at 1080p.
        let y_1080 = xp_banner_clearance_top_y(1080, Some(699.0), true).expect("1080p clearance");
        assert!((y_1080 - 648.0).abs() < 1e-3, "got {y_1080}");
    }

    #[test]
    fn title_view_frames_boss_inside_letterbox_clearance_and_guards_bad_inputs() {
        let boss = StoryActorDrawInstance {
            id: "knuckle_dragger".to_string(),
            archetype: ow_assets::story_cast::StoryActorArchetype::BossKnuckleDragger,
            feet_pos_uu: [500.0, 0.0, 100.0],
            yaw_rad: std::f32::consts::PI,
            anim_role: StoryAnimRole::TitleCard,
            anim_time_sec: crate::overlay::boss_title_pose_time(0.5),
            visible: true,
            scale_mul: 1.0,
            emissive_tint: [0.0; 3],
            matinee_driven: false,
        };
        let close_view = ViewPose {
            eye: [340.0, 0.0, 170.0],
            rotation: ow_core::units::Rotator { pitch: -4000, yaw: 0, roll: 0 },
            fly: false,
        };
        // Smooth InterpData_1 Camera2 50 -> 45 deg vertical FOV lead-in curve (~79.3 -> ~72.7 deg
        // horizontal FOV at 16:9), keeping fitted camera distance compact (~852-960 uu, strictly
        // < 1,000 uu instead of the old 1,313 uu telephoto pullback) while guaranteeing >= 30 px
        // top letterbox clearance below y = 84 (bar y = 82.8 + border) even for outstretched
        // reared claws at z + 465 uu, and centering the boss cleanly right of x_norm = 0.60.
        let fov_start = title_card_fov_deg(0.0);
        let fov_mid = title_card_fov_deg(crate::overlay::BOSS_INTRO_TITLE_IN_END * 0.5);
        let fov_hold = title_card_fov_deg(0.5);
        assert!(
            (vertical_fov_deg_for_render(fov_start) - 50.0).abs() < 1e-3,
            "lead-in starts at 50 deg vertical FOV, got vfov={}",
            vertical_fov_deg_for_render(fov_start)
        );
        assert!(
            fov_mid < fov_start && fov_mid > fov_hold,
            "lead-in FOV must tighten smoothly: start={fov_start} mid={fov_mid} hold={fov_hold}"
        );
        assert!(
            (vertical_fov_deg_for_render(fov_hold) - 45.0).abs() < 1e-3,
            "hold FOV must settle at 45 deg vertical FOV, got vfov={}",
            vertical_fov_deg_for_render(fov_hold)
        );

        let top_bar_bottom_y = 720.0 * crate::overlay::BOSS_BAR_FRACTION;
        let bottom_bar_top_y = 720.0 - top_bar_bottom_y;
        // Check lead-in start (50 deg VFOV) and hold (45 deg VFOV) from BOTH close approach (160 uu)
        // and far arena trigger distance (1,200 uu): camera must cut to ~852-960 uu (< 1,000 uu)
        // with >= 30 px top letterbox clearance for z + 465 uu reared claws and hero center
        // strictly right of x_norm = 0.60.
        let far_view = ViewPose {
            eye: [-700.0, 0.0, 170.0],
            rotation: ow_core::units::Rotator { pitch: 0, yaw: 0, roll: 0 },
            fly: false,
        };
        for &base_view in &[close_view, far_view] {
            for &fov in &[fov_start, fov_hold] {
                let framed = title_view(base_view, &boss, fov);
                let dx = f64::from(boss.feet_pos_uu[0]) - f64::from(framed.eye[0]);
                let dy = f64::from(boss.feet_pos_uu[1]) - f64::from(framed.eye[1]);
                let dist_after = sqrt_f64(dx * dx + dy * dy);
                assert!(
                    dist_after >= 820.0 && dist_after <= 980.0 && dist_after < 1000.0,
                    "boss title-card camera at fov={fov} must sit at ~852-960 uu (< 1,000 uu, not 1,313 uu), got dist={dist_after}"
                );
                let expected_h = 180.0 * TITLE_CARD_REARED_HEIGHT_MUL;
                assert!(
                    (framed.eye[2] - (100.0 + (expected_h * TITLE_CARD_EYE_HEIGHT_FRACTION) as f32)).abs() < 1e-2,
                    "camera eye Z must target {} * reared height, got {}",
                    TITLE_CARD_EYE_HEIGHT_FRACTION,
                    framed.eye[2]
                );
                assert_eq!(framed.rotation.pitch, 0, "title_view must level pitch toward boss torso");
                // +12 deg azimuth orbits camera off the approach axis (eye.y < 0 for +X approach).
                assert!(
                    framed.eye[1] < -50.0,
                    "expected +12 deg hero-left azimuth offset to shift camera off-axis, got eye={:?}",
                    framed.eye
                );

                // Project realistic foreground reared claw apex (z + 465 uu, 80 uu closer along
                // approach) onto a 1280x720 viewport and verify strictly below y = 114
                // (>= 30 px clearance below top bar border at y = 84).
                let vp = view_projection_fov_render(&framed, 1280, 720, NEAR, fov)
                    .expect("finite title_view projection");
                let claw = vp.apply([
                    boss.feet_pos_uu[0] - 80.0,
                    boss.feet_pos_uu[1],
                    boss.feet_pos_uu[2] + 465.0,
                    1.0,
                ]);
                let claw_ndc_y = claw[1] / claw[3];
                let claw_screen_y = (1.0 - claw_ndc_y) * 0.5 * 720.0;
                assert!(
                    claw_screen_y > 114.0 && claw_screen_y >= top_bar_bottom_y + 30.0,
                    "boss reared claw apex (z+465) at fov={fov} must project strictly below y=114 (>= 30 px below y=84), got y={claw_screen_y}"
                );
                // Feet (including foreground foot 80 uu closer) must stay cleanly above the bottom
                // letterbox bar (y = 637.2).
                let fg_foot = vp.apply([
                    boss.feet_pos_uu[0] - 80.0,
                    boss.feet_pos_uu[1],
                    boss.feet_pos_uu[2],
                    1.0,
                ]);
                let fg_foot_y = (1.0 - fg_foot[1] / fg_foot[3]) * 0.5 * 720.0;
                assert!(
                    fg_foot_y < bottom_bar_top_y,
                    "boss foreground feet at fov={fov} must sit above bottom letterbox bar ({bottom_bar_top_y}), got y={fg_foot_y}"
                );
                let torso = vp.apply([
                    boss.feet_pos_uu[0],
                    boss.feet_pos_uu[1],
                    boss.feet_pos_uu[2] + 150.0,
                    1.0,
                ]);
                let torso_ndc_x = torso[0] / torso[3];
                let torso_x_norm = (torso_ndc_x + 1.0) * 0.5;
                assert!(
                    torso_x_norm > 0.60 && torso_x_norm < 0.75,
                    "boss hero center at fov={fov} must sit cleanly right of x_norm=0.60 clear of left card, got x_norm={torso_x_norm} (ndc_x={torso_ndc_x})"
                );
            }
        }

        // Larger scale_mul scales the reared framing height proportionally.
        let mut scaled_boss = boss.clone();
        scaled_boss.scale_mul = 1.5;
        let framed_scaled = title_view(close_view, &scaled_boss, 90.0);
        let expected_scaled_z =
            100.0 + (180.0 * 1.5 * TITLE_CARD_REARED_HEIGHT_MUL * TITLE_CARD_EYE_HEIGHT_FRACTION) as f32;
        assert!(
            (framed_scaled.eye[2] - expected_scaled_z).abs() < 1e-2,
            "scale_mul > 1.0 must scale reared framing height, got {}",
            framed_scaled.eye[2]
        );

        // Degenerate / non-finite positions leave view untouched.
        let mut bad_boss = boss;
        bad_boss.feet_pos_uu = [f32::NAN, 0.0, 100.0];
        assert_eq!(title_view(close_view, &bad_boss, 90.0), close_view);
    }

    #[test]
    fn wake_snapshot_offsets_camera_syncs_arms_and_cancels_intro_reach_on_handoff() {
        use crate::anim::arms::{Arms, ArmsLayer, NativeFireClip, NativeHandsClips, NativeWeaponClips};
        use crate::anim::pose::Skeleton;
        use crate::anim::tree::{Child, ClipLibrary, Kind, Node, TreeDef};
        use ow_assets::animation::BoundClip;
        use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh};
        use ow_core::OrderedMap;

        let id = [0.0, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Camera", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("R_Hand", Some(0), BoneTransform::new(id, [10.0, 0.0, 0.0])),
            ],
            vec![
                SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(1, 1.0)]),
                SkinVertex::new([1.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(1, 1.0)]),
                SkinVertex::new([0.0, 1.0, 0.0], [0.0, 1.0], 2, vec![Influence::new(1, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["Mat".to_string()],
        );
        let skeleton = Skeleton::new(&mesh).expect("synthetic arms skeleton");
        let mut nodes = OrderedMap::new();
        nodes.insert(1, Node::new("Root", "Engine.AnimTree", Kind::Root, vec![Child::new("Child", None)]));
        let tree = TreeDef::new("Syn.Tree", 1, nodes);
        let make_clip = |name: &str, frames: usize, hand_x: f32| {
            BoundClip::new(
                name,
                10.0,
                frames,
                vec![
                    Some(vec![BoneTransform::new(id, [0.0; 3]); frames]),
                    Some(vec![BoneTransform::new(id, [hand_x, 0.0, 0.0]); frames]),
                ],
            )
        };
        let mut by_family = DetMap::new();
        by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponClips {
                idle: Some(make_clip("Pistol_Idle", 4, 12.0)),
                fire: Some(NativeFireClip::Full(make_clip("Pistol_Fire", 4, 70.0))),
                reload: Some(make_clip("Pistol_Reload", 6, 85.0)),
                equip: Some(make_clip("Pistol_Draw", 4, 55.0)),
            },
        );
        let native_clips = NativeHandsClips {
            by_family,
            unarmed_idle: Some(make_clip("1st_Person_Unarmed_Idle", 4, 42.0)),
            unarmed_sprint: Some(make_clip("1st_Person_Unarmed_Sprint", 4, 63.0)),
            melee: Some(make_clip("Siren_1st_Melee", 6, 99.0)),
            phaselock_cast: None,
            phaselock_miss: None,
            anim_set_count: 1,
            sequence_count: 7,
        };
        let arms = Arms::from_native_clips(
            mesh,
            skeleton,
            tree,
            ClipLibrary::new(),
            vec![[0.0, 0.0, 1.0]; 3],
            0,
            native_clips,
        )
        .expect("native arms");
        let arms_layer = ArmsLayer::new(arms)
            .with_unarmed_intro_clip(Some(make_clip("ClaptrapIntro", 60, 77.0)));

        let plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: crate::draw::PlanStats::default(),
        };
        let dummy_tex: TextureSource = Box::new(|_| Err("unused".to_string()));
        let mut drawer = PlayDrawer::new(
            plan,
            Lighting::viewer(),
            dummy_tex,
            None,
            None,
            None,
            Rc::new(RefCell::new(PlayDrawReport::default())),
        )
        .with_arms(Some(arms_layer));

        let base_view = ViewPose {
            eye: [0.0, 0.0, 150.0],
            rotation: ow_core::units::Rotator { pitch: 0, yaw: 0, roll: 0 },
            fly: false,
        };
        let claptrap_waking = StoryActorDrawInstance {
            id: "claptrap".to_string(),
            archetype: ow_assets::story_cast::StoryActorArchetype::Claptrap,
            feet_pos_uu: [330.0, 0.0, 0.0],
            yaw_rad: std::f32::consts::PI,
            anim_role: StoryAnimRole::IntroDig,
            anim_time_sec: 0.5,
            visible: true,
            scale_mul: 1.0,
            emissive_tint: [0.0; 3],
            matinee_driven: false,
        };

        // 1. Waking snapshot applies low wake-up camera offset + pitch, syncs arms_time, and
        //    starts the one-shot unarmed wake-up intro clip.
        let mut snap_wake = Snapshot::default();
        snap_wake.view = Some(base_view);
        snap_wake.sim_time = Duration::from_secs_f32(2.0);
        snap_wake.loadout_slots_sync = Some(Vec::new());
        snap_wake.story_actors = vec![claptrap_waking.clone()];
        drawer.snapshot(&snap_wake);

        let waking_view = drawer.view.expect("waking view");
        let (expected_dz, expected_pitch) = crate::early_campaign::wake_camera_offset(0.5);
        assert!((waking_view.eye[2] - (150.0 + expected_dz)).abs() < 1e-3);
        assert!(expected_pitch > 0.0 && waking_view.rotation.pitch > 0);
        assert!((drawer.arms_time.as_secs_f32() - 0.5).abs() < 1e-4);
        let arms = drawer.arms.as_ref().expect("arms");
        assert!(arms.is_unarmed());
        assert_eq!(arms.action(), ArmsAction::Equip);
        assert_eq!(arms.active_action().slot.as_deref(), Some("native_unarmed_intro"));

        // 2. Fly-cam view ignores the wake-up offset.
        let mut snap_fly = snap_wake.clone();
        snap_fly.view = Some(ViewPose { fly: true, ..base_view });
        drawer.snapshot(&snap_fly);
        assert_eq!(drawer.view.expect("fly view").eye[2], 150.0);

        // 3. Once wake-up ends (IntroDig -> Work), camera restores cleanly and the wake-up reach
        //    clip immediately cancels to Idle (no stuck wake-up hand on later unarmed scenes!).
        let mut claptrap_done = claptrap_waking;
        claptrap_done.anim_role = StoryAnimRole::Work;
        let mut snap_done = Snapshot::default();
        snap_done.view = Some(base_view);
        snap_done.sim_time = Duration::from_secs_f32(2.1);
        snap_done.loadout_slots_sync = Some(Vec::new());
        snap_done.story_actors = vec![claptrap_done.clone()];
        drawer.snapshot(&snap_done);

        assert_eq!(drawer.view.expect("restored view"), base_view);
        let arms = drawer.arms.as_ref().expect("arms");
        assert_eq!(arms.action(), ArmsAction::Idle);
        assert_eq!(arms.active_action().slot, None);

        // 4. A Melee action started on the exact handoff frame must survive (not cancelled to Idle).
        let mut snap_melee = snap_done;
        snap_melee.sim_time = Duration::from_secs_f32(2.2);
        snap_melee.arms_action = Some(ArmsAction::Melee);
        drawer.snapshot(&snap_melee);
        assert_eq!(drawer.arms.as_ref().expect("arms").action(), ArmsAction::Melee);
    }

    #[test]
    fn wake_camera_respects_intro_camera_bone_delta_and_guards_fallback_invariants() {
        use crate::anim::arms::{Arms, ArmsLayer, NativeFireClip, NativeHandsClips, NativeWeaponClips};
        use crate::anim::pose::Skeleton;
        use crate::anim::tree::{Child, ClipLibrary, Kind, Node, TreeDef};
        use ow_assets::animation::BoundClip;
        use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh};
        use ow_core::OrderedMap;

        // 1. Pure 6-DOF helper tests: cooked full 6-DOF delta applies across the full 30.0667 s
        //    Act1SnowWake clip with yaw rotation, eye_height / 64.0 scaling, full pitch/yaw/roll,
        //    and smooth 1.0 s blend-out at clip end; fallback wake_camera_offset activates only
        //    when native arms clip delta is absent or non-finite.
        let (fb_dz, fb_pitch) = crate::early_campaign::wake_camera_offset(1.0);
        let fb_pitch_u = trunc_i32_f64(f64::from(fb_pitch) * ow_core::units::ROTATOR_UNITS_PER_DEGREE);
        assert_eq!(
            resolve_wake_camera_offset(1.0, None, None, 0, 64.0),
            ([0.0, 0.0, fb_dz], Rotator::new(fb_pitch_u, 0, 0))
        );
        assert_eq!(
            resolve_wake_camera_offset(
                1.0,
                None,
                Some(([f32::NAN, 0.0, -125.0], Rotator::new(0, 0, 0))),
                0,
                64.0,
            ),
            ([0.0, 0.0, fb_dz], Rotator::new(fb_pitch_u, 0, 0))
        );
        // Full 6-DOF cooked delta at t = 15.0 s (well past old 5.5 s cap) applies all 6 axes with
        // eye-height scaling and player yaw rotation.
        let (pos_6dof, rot_6dof) = resolve_wake_camera_offset(
            15.0,
            Some(30.0667),
            Some(([20.0, -4.0, -80.0], Rotator::new(-4364, 3416, -1159))),
            0,
            64.0,
        );
        assert!((pos_6dof[0] - 20.0).abs() < 1e-3 && (pos_6dof[1] - (-4.0)).abs() < 1e-3);
        assert!((pos_6dof[2] - (-80.0)).abs() < 1e-3, "got dz={}", pos_6dof[2]);
        assert_eq!(rot_6dof, Rotator::new(-4364, 3416, -1159));
        // Rotation blends out smoothly across `26.40..27.40 s` (halfway at `26.90 s` = 0.5x) so
        // `rot_off` is strictly zero at/after `27.40 s` (`is_opening_look_locked() == false`),
        // while position tail blend-out at `29.5667 s` scales by 0.5x and settles to zero at dur.
        let (_, rot_mid_blend) = resolve_wake_camera_offset(
            26.90,
            Some(30.0667),
            Some(([0.0, 0.0, -100.0], Rotator::new(2000, -1000, 600))),
            0,
            64.0,
        );
        assert!((rot_mid_blend.pitch - 1000).abs() <= 2);
        let (pos_tail, rot_tail) = resolve_wake_camera_offset(
            29.5667,
            Some(30.0667),
            Some(([0.0, 0.0, -100.0], Rotator::new(2000, -1000, 600))),
            0,
            64.0,
        );
        assert!((pos_tail[2] - (-50.0)).abs() < 1.0, "expected midpoint tail blend, got {}", pos_tail[2]);
        assert_eq!(rot_tail, Rotator::new(0, 0, 0), "rot_off must be zero once mouse look unlocks at 27.40 s");
        assert_eq!(
            resolve_wake_camera_offset(
                30.0667,
                Some(30.0667),
                Some(([0.0, 0.0, -100.0], Rotator::new(2000, 0, 0))),
                0,
                64.0,
            ),
            ([0.0; 3], Rotator::new(0, 0, 0))
        );

        // 2. End-to-end PlayDrawer::snapshot with a synthetic animated Camera bone (-126 uu Z -> 0 uu
        //    standing at clip end): snapshot 1 immediately syncs unarmed stance + intro time BEFORE
        //    querying active_intro_camera_delta_6dof(), eliminating 1-frame lag.
        let id = [0.0, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Camera", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("R_Hand", Some(0), BoneTransform::new(id, [10.0, 0.0, 0.0])),
            ],
            vec![
                SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(1, 1.0)]),
                SkinVertex::new([1.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(1, 1.0)]),
                SkinVertex::new([0.0, 1.0, 0.0], [0.0, 1.0], 2, vec![Influence::new(1, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["Mat".to_string()],
        );
        let skeleton = Skeleton::new(&mesh).expect("synthetic arms skeleton");
        let mut nodes = OrderedMap::new();
        nodes.insert(1, Node::new("Root", "Engine.AnimTree", Kind::Root, vec![Child::new("Child", None)]));
        let tree = TreeDef::new("Syn.Tree", 1, nodes);
        let make_clip = |name: &str, frames: usize, cam_z: f32| {
            BoundClip::new(
                name,
                10.0,
                frames,
                vec![
                    Some(vec![BoneTransform::new(id, [0.0, 0.0, cam_z]); frames]),
                    Some(vec![BoneTransform::new(id, [12.0, 0.0, 0.0]); frames]),
                ],
            )
        };
        let make_wake_clip = |name: &str, frames: usize, start_z: f32| {
            let mut cam_keys = vec![BoneTransform::new(id, [0.0, 0.0, start_z]); frames];
            if let Some(last) = cam_keys.last_mut() {
                *last = BoneTransform::new(id, [0.0, 0.0, 0.0]);
            }
            BoundClip::new(
                name,
                10.0,
                frames,
                vec![
                    Some(cam_keys),
                    Some(vec![BoneTransform::new(id, [12.0, 0.0, 0.0]); frames]),
                ],
            )
        };
        let mut by_family = DetMap::new();
        by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponClips {
                idle: Some(make_clip("Pistol_Idle", 4, 0.0)),
                fire: Some(NativeFireClip::Full(make_clip("Pistol_Fire", 4, 0.0))),
                reload: Some(make_clip("Pistol_Reload", 6, 0.0)),
                equip: Some(make_clip("Pistol_Draw", 4, 0.0)),
            },
        );
        let native_clips = NativeHandsClips {
            by_family,
            unarmed_idle: Some(make_clip("1st_Person_Unarmed_Idle", 4, 0.0)),
            unarmed_sprint: Some(make_clip("1st_Person_Unarmed_Sprint", 4, 0.0)),
            melee: Some(make_clip("Siren_1st_Melee", 6, 0.0)),
            phaselock_cast: None,
            phaselock_miss: None,
            anim_set_count: 1,
            sequence_count: 7,
        };
        let arms = Arms::from_native_clips(
            mesh,
            skeleton,
            tree,
            ClipLibrary::new(),
            vec![[0.0, 0.0, 1.0]; 3],
            0,
            native_clips,
        )
        .expect("native arms");
        let arms_layer = ArmsLayer::new(arms)
            .with_unarmed_intro_clip(Some(make_wake_clip("SynthIntroCamBone", 60, -126.0)));

        let plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: crate::draw::PlanStats::default(),
        };
        let dummy_tex: TextureSource = Box::new(|_| Err("unused".to_string()));
        let mut drawer = PlayDrawer::new(
            plan,
            Lighting::viewer(),
            dummy_tex,
            None,
            None,
            None,
            Rc::new(RefCell::new(PlayDrawReport::default())),
        )
        .with_arms(Some(arms_layer));
        assert!(drawer.viewmodel_depth_texture_view().is_none());

        let base_view = ViewPose {
            eye: [0.0, 0.0, 150.0],
            rotation: Rotator::new(0, 0, 0),
            fly: false,
        };
        let mut snap = Snapshot::default();
        snap.view = Some(base_view);
        snap.sim_time = Duration::from_secs_f32(1.0);
        snap.down_camera.eye_height_uu = 64.0;
        snap.loadout_slots_sync = Some(Vec::new());
        snap.story_actors = vec![StoryActorDrawInstance {
            id: "claptrap".to_string(),
            archetype: ow_assets::story_cast::StoryActorArchetype::Claptrap,
            feet_pos_uu: [260.0, 0.0, 0.0],
            yaw_rad: std::f32::consts::PI,
            anim_role: StoryAnimRole::IntroDig,
            anim_time_sec: 1.0,
            visible: true,
            scale_mul: 1.0,
            emissive_tint: [0.0; 3],
            matinee_driven: false,
        }];
        drawer.snapshot(&snap);
        let waking_view = drawer.view.expect("waking view");
        // At eye_height_uu = 64.0 (standing eye 144.0 uu above feet), ground-clearance floor
        // clamps a -126.0 uu drop to -108.0 uu (keeping eye >= feet_z + 36.0 uu -> 150.0 - 108.0 = 42.0).
        let expected_clamped_drop =
            (PLAYER_CAPSULE_HALF_HEIGHT_UU + 64.0 - INTRO_CAMERA_MIN_FEET_CLEARANCE_UU) as f32;
        assert!(
            (waking_view.eye[2] - (150.0 - expected_clamped_drop)).abs() < 1e-2,
            "expected cooked Camera bone Z=-126 to clamp to ground-clearance floor -108 (eye Z=42), got {}",
            waking_view.eye[2]
        );

        // 3. Live Matinee director camera override takes precedence over wake/title_view when active
        //    and clears cleanly when unset.
        let mut synth_space = ow_object::heap::ObjectSpace::new();
        let cam_cls = synth_space.classes.define("Engine.CameraActor", None, Vec::new()).unwrap();
        let cam_ref = synth_space
            .alloc(cam_cls, "SynthCam", None, ow_object::heap::Origin::Runtime)
            .unwrap();
        let cam_state = crate::world::matinee::DirectorCameraState {
            view_target: cam_ref,
            camera_group: "Camera2".to_string(),
            transition_time: 0.0,
            location: [420.0, -80.0, 210.0],
            rotation: Rotator::new(100, 16384, 0),
            fov_angle_deg: Some(45.0),
            fade_alpha: Some(0.25),
            color_scale: Some([1.0, 0.9, 0.8]),
        };
        snap.matinee_director_camera = Some(cam_state);
        drawer.snapshot(&snap);
        let dir_view = drawer.view.expect("director view");
        assert_eq!(dir_view.eye, [420.0, -80.0, 210.0]);
        assert_eq!(dir_view.rotation, Rotator::new(100, 16384, 0));
        assert_eq!(drawer.title_card_fov_deg, Some(45.0));
        snap.matinee_director_camera = None;
        drawer.snapshot(&snap);
        assert!(drawer.matinee_director_camera.is_none());
        assert!(drawer.title_card_fov_deg.is_none());
    }

    #[test]
    fn viewmodel_scaled_size_matches_hdr_target_under_integrated_gpu_render_scale() {
        // Integrated GPUs (`render_scale = 0.75`) allocate `hdr_target` at `960x540` for a
        // `1280x720` swapchain; `draw_world` must pass the same scaled dimensions into
        // `encode_viewmodel_pass` so `SkinnedMesh`'s `Depth32Float` matches `hdr_target`.
        assert_eq!(crate::postprocess::scaled_size(1280, 720, 1.0), (1280, 720));
        assert_eq!(crate::postprocess::scaled_size(1280, 720, 0.75), (960, 540));
        assert_eq!(crate::postprocess::scaled_size(1920, 1080, 0.75), (1440, 810));
    }

    #[test]
    fn sync_camera_post_process_dirty_checks_and_stacks_bounded_volumes() {
        use crate::lighting::{BoundedPostProcessVolume, PostProcessSettings, SceneLights};

        let mut outdoor = PostProcessSettings::default();
        outdoor.bloom_scale = 0.25;
        outdoor.has_explicit_settings = true;
        let mut indoor = PostProcessSettings::default();
        indoor.bloom_scale = 0.85;
        indoor.priority = 10.0;
        indoor.has_explicit_settings = true;

        let mut lights = SceneLights::default();
        lights.world_info_post_process = Some(outdoor.clone());
        lights
            .bounded_post_process_volumes
            .push(BoundedPostProcessVolume::new(
                indoor,
                [100.0, 100.0, 0.0],
                [300.0, 300.0, 200.0],
                0.0,
            ));

        let plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: crate::draw::PlanStats::default(),
        };
        let dummy_tex: TextureSource = Box::new(|_| Err("unused".to_string()));
        let mut drawer = PlayDrawer::new(
            plan,
            Lighting::viewer(),
            dummy_tex,
            None,
            None,
            None,
            Rc::new(RefCell::new(PlayDrawReport::default())),
        )
        .with_scene_lights_post_process(lights);

        // First evaluation outside the bounded volume applies outdoor settings.
        assert!(drawer.sync_camera_post_process([0.0, 0.0, 50.0]));
        assert!(
            (drawer.last_camera_post_process.as_ref().unwrap().bloom_scale - 0.25).abs() < 1e-4
        );
        // Dirty-check skips redundant rebuild when staying outside.
        assert!(!drawer.sync_camera_post_process([10.0, 0.0, 50.0]));
        // Moving inside the bounded volume applies interior bloom scale.
        assert!(drawer.sync_camera_post_process([200.0, 200.0, 100.0]));
        assert!(
            (drawer.last_camera_post_process.as_ref().unwrap().bloom_scale - 0.85).abs() < 1e-4
        );
        assert!(!drawer.sync_camera_post_process([210.0, 200.0, 100.0]));
        // Leaving restores outdoor defaults cleanly.
        assert!(drawer.sync_camera_post_process([0.0, 0.0, 50.0]));
        assert!(
            (drawer.last_camera_post_process.as_ref().unwrap().bloom_scale - 0.25).abs() < 1e-4
        );
    }

    #[test]
    fn maya_vfx_events_dispatch_all_seven_capstone_emitters_in_drawer_snapshot() {
        use crate::sim::MayaVfxEvent;

        let plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: crate::draw::PlanStats::default(),
        };
        let dummy_tex: TextureSource = Box::new(|_| Err("unused".to_string()));
        let mut drawer = PlayDrawer::new(
            plan,
            Lighting::viewer(),
            dummy_tex,
            None,
            None,
            None,
            Rc::new(RefCell::new(PlayDrawReport::default())),
        );
        let mut snap = Snapshot::default();
        snap.maya_vfx_events = vec![
            MayaVfxEvent::PhaselockCast {
                center: [120.0, 0.0, 80.0],
                radius_uu: 40.0,
            },
            MayaVfxEvent::PhaselockMiss {
                position: [50.0, 0.0, 70.0],
                forward: [1.0, 0.0, 0.0],
            },
            MayaVfxEvent::ConvergePull {
                center: [120.0, 0.0, 80.0],
                pull_radius_uu: 300.0,
                pulled_positions: vec![[240.0, 40.0, 80.0]],
            },
            MayaVfxEvent::HeliosFlare {
                center: [120.0, 0.0, 80.0],
                radius_uu: 200.0,
            },
            MayaVfxEvent::CloudKill {
                center: [150.0, 20.0, 40.0],
                radius_uu: 180.0,
                duration_sec: 5.0,
            },
            MayaVfxEvent::RuinBurst {
                center: [120.0, 0.0, 80.0],
                radius_uu: 240.0,
            },
            MayaVfxEvent::SweetReleaseOrbs {
                origin: [120.0, 0.0, 80.0],
                target: [0.0, 0.0, 60.0],
                orb_count: 3,
            },
        ];
        drawer.snapshot(&snap);
        assert!(
            !drawer.vfx_state.is_empty(),
            "all Maya capstone VFX emitters must populate VfxState"
        );
    }

    #[test]
    fn sync_camera_post_process_restores_baseline_rim_color_on_volume_exit() {
        use crate::lighting::{BoundedPostProcessVolume, PostProcessSettings, SceneLights};

        let mut outdoor = PostProcessSettings::default();
        outdoor.bloom_scale = 0.25;
        outdoor.rim_shader_color = None;
        outdoor.has_explicit_settings = true;
        let mut indoor = PostProcessSettings::default();
        indoor.bloom_scale = 0.85;
        indoor.rim_shader_color = Some([0.9, 0.45, 0.2]);
        indoor.priority = 10.0;
        indoor.has_explicit_settings = true;

        let mut lights = SceneLights::default();
        lights.world_info_post_process = Some(outdoor);
        lights
            .bounded_post_process_volumes
            .push(BoundedPostProcessVolume::new(
                indoor,
                [100.0, 100.0, 0.0],
                [300.0, 300.0, 200.0],
                0.0,
            ));

        let make_drawer = |lighting: Lighting, l: SceneLights| {
            let plan = DrawPlan {
                meshes: Vec::new(),
                slots: Vec::new(),
                lightings: Vec::new(),
                batches: Vec::new(),
                dynamic_placements: DetMap::new(),
                stats: crate::draw::PlanStats::default(),
            };
            let dummy_tex: TextureSource = Box::new(|_| Err("unused".to_string()));
            PlayDrawer::new(
                plan,
                lighting,
                dummy_tex,
                None,
                None,
                None,
                Rc::new(RefCell::new(PlayDrawReport::default())),
            )
            .with_scene_lights_post_process(l)
        };

        // Case 1: Baseline lighting has no rim color (`None`); exiting volume must clear rim latch.
        let mut drawer_none = make_drawer(Lighting::viewer(), lights.clone());
        assert_eq!(drawer_none.lighting.rim_color(), None);
        assert!(drawer_none.sync_camera_post_process([0.0, 0.0, 50.0]));
        assert_eq!(drawer_none.lighting.rim_color(), None);
        assert!(drawer_none.sync_camera_post_process([200.0, 200.0, 100.0]));
        assert_eq!(drawer_none.lighting.rim_color(), Some([0.9, 0.45, 0.2]));
        assert!(drawer_none.sync_camera_post_process([0.0, 0.0, 50.0]));
        assert_eq!(
            drawer_none.lighting.rim_color(),
            None,
            "exiting bounded volume must clear latched rim color back to None"
        );

        // Case 2: Baseline lighting carries a global rim color; exiting volume restores it.
        let base_rim = [0.2, 0.35, 0.5];
        let mut drawer_base = make_drawer(Lighting::viewer().with_rim_color(Some(base_rim)), lights);
        assert_eq!(drawer_base.lighting.rim_color(), Some(base_rim));
        assert!(drawer_base.sync_camera_post_process([200.0, 200.0, 100.0]));
        assert_eq!(drawer_base.lighting.rim_color(), Some([0.9, 0.45, 0.2]));
        assert!(drawer_base.sync_camera_post_process([0.0, 0.0, 50.0]));
        assert_eq!(
            drawer_base.lighting.rim_color(),
            Some(base_rim),
            "exiting bounded volume must restore exact baseline rim color"
        );
    }

    #[test]
    fn world_discovery_timer_auto_expires_and_resets_on_new_sequence() {
        let plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: crate::draw::PlanStats::default(),
        };
        let dummy_tex: TextureSource = Box::new(|_| Err("unused".to_string()));
        let mut drawer = PlayDrawer::new(
            plan,
            Lighting::viewer(),
            dummy_tex,
            None,
            None,
            None,
            Rc::new(RefCell::new(PlayDrawReport::default())),
        );
        drawer.world_discovery = Some(crate::hud_movie::WorldDiscoveryHudState {
            area_name: "SYNTHETIC TOWN".to_string(),
            discovered_label: None,
            is_first_discovery: true,
            sequence_id: 1,
        });

        // Initial frame initializes timer at 0.0 s (does not expire on a huge single hitch frame).
        assert!(drawer.advance_world_discovery_timer(5.0).is_some());
        assert!(drawer.active_world_discovery().is_some());

        // Advance in 0.25 s steps up to 3.25 s -> still visible.
        for _ in 0..13 {
            assert!(drawer.advance_world_discovery_timer(0.25).is_some());
        }
        // One more 0.25 s step crosses 3.5 s -> expires cleanly for both live encode and shoot().
        assert!(drawer.advance_world_discovery_timer(0.25).is_none());
        assert!(drawer.active_world_discovery().is_none());

        // New sequence_id resets the display window cleanly.
        drawer.world_discovery = Some(crate::hud_movie::WorldDiscoveryHudState {
            area_name: "SYNTHETIC CANYON".to_string(),
            discovered_label: None,
            is_first_discovery: false,
            sequence_id: 2,
        });
        assert!(drawer.advance_world_discovery_timer(0.016).is_some());
        assert!(drawer.active_world_discovery().is_some());
    }

    #[test]
    fn resolve_wake_camera_offset_enforces_snow_surface_ground_clearance_floor() {
        // 1. Standing at eye_height_uu = 64.0 (standing eye = feet_z + 80 + 64 = feet_z + 144):
        //    even an extreme -150 uu clip drop must clamp world_offset[2] to -126 uu so eye_z
        //    never drops below feet_z + INTRO_CAMERA_MIN_FEET_CLEARANCE_UU (18 uu).
        let feet_z = 250.0_f32;
        let standing_eye_64 = feet_z + (PLAYER_CAPSULE_HALF_HEIGHT_UU as f32) + 64.0;
        let (off_150, rot_150) = resolve_wake_camera_offset(
            5.0,
            Some(30.0667),
            Some(([24.0, -2.0, -150.0], Rotator::new(-4000, 1200, -500))),
            0,
            64.0,
        );
        let eye_z_150 = standing_eye_64 + off_150[2];
        assert!(
            (off_150[2] - (-126.0)).abs() < 1e-3,
            "expected -150 uu drop clamped to -126 uu at eye_height=64, got {:?}",
            off_150
        );
        assert!(
            eye_z_150 >= feet_z + (INTRO_CAMERA_MIN_FEET_CLEARANCE_UU as f32) - 1e-3,
            "eye_z ({eye_z_150:?}) must stay >= feet_z + 18 uu"
        );
        assert_eq!(rot_150, Rotator::new(-4000, 1200, -500));

        // 2. Live Maya standing eye height (STANDING_EYE_HEIGHT = 70.0 -> standing eye = feet_z + 150):
        //    a -140.7 uu drop must NOT be amplified by 70/64 (which used to push eye_z below feet_z)
        //    and must clamp cleanly to -132 uu (eye_z = feet_z + 18 uu).
        let standing_eye_70 =
            feet_z + (PLAYER_CAPSULE_HALF_HEIGHT_UU as f32) + (crate::down::STANDING_EYE_HEIGHT as f32);
        let (off_maya, _) = resolve_wake_camera_offset(
            20.0,
            Some(30.0667),
            Some(([22.1, 2.4, -140.7], Rotator::new(-320, -2016, 840))),
            0,
            crate::down::STANDING_EYE_HEIGHT as f32,
        );
        let eye_z_maya = standing_eye_70 + off_maya[2];
        assert!(
            (off_maya[0] - 22.1).abs() < 1e-2 && (off_maya[1] - 2.4).abs() < 1e-2,
            "standing eye_height=70 must not amplify horizontal displacement by 70/64, got {off_maya:?}"
        );
        assert!(
            (off_maya[2] - (-132.0)).abs() < 1e-3,
            "expected -140.7 uu drop clamped to -132 uu at eye_height=70, got {off_maya:?}"
        );
        assert!(
            eye_z_maya >= feet_z + (INTRO_CAMERA_MIN_FEET_CLEARANCE_UU as f32) - 1e-3,
            "Maya eye_z ({eye_z_maya:?}) must stay >= feet_z + 18 uu"
        );

        // 3. Extreme horizontal displacements are bounded to +/- 60 uu while safe drops and positive
        //    stand-up Z offsets pass through unmodified.
        let (off_horiz, _) = resolve_wake_camera_offset(
            10.0,
            Some(30.0667),
            Some(([-120.0, 95.0, -50.0], Rotator::new(0, 0, 0))),
            0,
            64.0,
        );
        assert!(
            (off_horiz[0] - (-60.0)).abs() < 1e-3
                && (off_horiz[1] - 60.0).abs() < 1e-3
                && (off_horiz[2] - (-50.0)).abs() < 1e-3,
            "horizontal offsets must clamp to +/-60 uu while safe -50 uu Z passes through, got {off_horiz:?}"
        );

        let (off_stand, _) = resolve_wake_camera_offset(
            27.0,
            Some(30.0667),
            Some(([21.5, 7.1, 7.8], Rotator::new(-4770, -560, 400))),
            0,
            crate::down::STANDING_EYE_HEIGHT as f32,
        );
        assert!(
            (off_stand[2] - 7.8).abs() < 1e-2,
            "positive stand-up Z offset must pass through unmodified, got {off_stand:?}"
        );
    }

    #[test]
    fn w6b_play_drawer_syncs_snapshot_matinee_director_camera_fade_and_matinee_driven_offset() {
        let plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: crate::draw::PlanStats::default(),
        };
        let dummy_tex: TextureSource = Box::new(|_| Err("unused".to_string()));
        let mut drawer = PlayDrawer::new(
            plan,
            Lighting::viewer(),
            dummy_tex,
            None,
            None,
            None,
            Rc::new(RefCell::new(PlayDrawReport::default())),
        );
        let base_view = ViewPose {
            eye: [10.0, 20.0, 150.0],
            rotation: Rotator::new(0, 0, 0),
            fly: false,
        };
        let mut synth_space = ow_object::heap::ObjectSpace::new();
        let cam_cls = synth_space
            .classes
            .define("Engine.CameraActor", None, Vec::new())
            .expect("define CameraActor");
        let cam_ref = synth_space
            .alloc(cam_cls, "EyeRipCam", None, ow_object::heap::Origin::Runtime)
            .expect("alloc EyeRipCam");
        let cam_state = crate::world::matinee::DirectorCameraState {
            view_target: cam_ref,
            camera_group: "Camera".to_string(),
            transition_time: 0.0,
            location: [100.0, 200.0, 900.0],
            rotation: Rotator::new(-12000, 8192, 0),
            fov_angle_deg: Some(70.0),
            fade_alpha: Some(0.6),
            color_scale: Some([1.0, 1.0, 1.0]),
        };

        let mut snap = Snapshot::default();
        snap.view = Some(base_view);
        snap.matinee_director_camera = Some(cam_state.clone());
        let mut matinee_actor = StoryActorDrawInstance::new(
            "eye_rip_knuckle_dragger_prop",
            ow_assets::story_cast::StoryActorArchetype::BossKnuckleDragger,
            [560.0, 0.0, 1280.0],
            0.5,
        );
        matinee_actor.matinee_driven = true;
        let grounded_actor = StoryActorDrawInstance::new(
            "grounded_npc",
            ow_assets::story_cast::StoryActorArchetype::Claptrap,
            [120.0, 0.0, 0.0],
            0.0,
        );
        assert_eq!(matinee_actor.effective_ground_offset_z_uu(-45.0), 0.0);
        assert_eq!(grounded_actor.effective_ground_offset_z_uu(-45.0), -45.0);
        snap.story_actors = vec![matinee_actor, grounded_actor];

        drawer.snapshot(&snap);
        let dir_view = drawer.view.expect("director view");
        assert_eq!(dir_view.eye, cam_state.location);
        assert_eq!(dir_view.rotation, cam_state.rotation);
        assert_eq!(drawer.title_card_fov_deg, Some(70.0));
        assert_eq!(
            drawer
                .matinee_director_camera
                .as_ref()
                .and_then(|c| c.fade_alpha),
            Some(0.6)
        );

        // Verify Matinee fade quad helper emits black quad for valid alpha and ignores bad inputs.
        let mut rects = Vec::new();
        append_matinee_director_fade_rect(&mut rects, (1280, 720), Some(0.6));
        assert_eq!(rects.len(), 1);
        assert_eq!(rects[0].srgb, [0, 0, 0, 153]);
        rects.clear();
        for bad in [None, Some(0.0), Some(-1.0), Some(f32::NAN), Some(f32::INFINITY)] {
            append_matinee_director_fade_rect(&mut rects, (1280, 720), bad);
        }
        assert!(
            rects.is_empty(),
            "zero/negative/non-finite fade_alpha must emit no rect"
        );

        // Clearing Snapshot::matinee_director_camera restores normal view & clears FOV override.
        snap.matinee_director_camera = None;
        drawer.snapshot(&snap);
        assert!(drawer.matinee_director_camera.is_none());
        assert!(drawer.title_card_fov_deg.is_none());
        assert_eq!(drawer.view.expect("restored base view").eye, base_view.eye);
    }

    #[test]
    fn w6b_live_audio_dialog_drives_angel_echo_and_subtitle_without_early_expiry() {
        let mut q = crate::audio::DialogQueueState::new();
        let _ = q.enqueue(
            crate::audio::DialogLineRequest {
                line_id: 1,
                speaker: "Claptrap".to_string(),
                subtitle_text: "Synthetic follow line".to_string(),
                portrait_hint: None,
                wem_source_id: None,
                ak_event_id: None,
                event_name: Some("VO_SYNTH_FOLLOW".to_string()),
                is_echo: false,
                priority: 92,
                fallback_duration_sec: 4.5,
            },
            None,
        );
        let _ = q.enqueue(
            crate::audio::DialogLineRequest {
                line_id: 2,
                speaker: "Angel".to_string(),
                subtitle_text: "Synthetic angel echo line".to_string(),
                portrait_hint: Some("Echo-Angel".to_string()),
                wem_source_id: None,
                ak_event_id: None,
                event_name: Some("VO_SYNTH_ANGEL".to_string()),
                is_echo: true,
                priority: 90,
                fallback_duration_sec: 8.5,
            },
            None,
        );

        // While Claptrap speaks in person (non-ECHO), ECHO banner stays hidden even if fallback says active.
        let stale_fallback = EchoCallerHudState {
            caller_name: "Angel".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        };
        let (echo_0, sub_0, dur_0) = resolve_live_echo_and_subtitle(
            true,
            true,
            q.active_dialog(),
            q.pending_count() > 0,
            Some(&stale_fallback),
            Some(("Angel".to_string(), "Stale".to_string())),
        );
        assert!(echo_0.is_none(), "non-ECHO speaker must not raise Angel's ECHO banner");
        assert_eq!(sub_0, Some(("Claptrap".to_string(), "Synthetic follow line".to_string())));
        assert_eq!(dur_0, Some(4.5));

        // Advance past Claptrap's 4.5s line: Angel promotes automatically even when fallback has expired (None).
        let _ = q.advance(4.6);
        let (echo_1, sub_1, dur_1) = resolve_live_echo_and_subtitle(
            true,
            true,
            q.active_dialog(),
            q.pending_count() > 0,
            None,
            None,
        );
        let echo_1 = echo_1.expect("Angel ECHO banner must appear as soon as Angel starts on VoiceOverBus");
        assert_eq!(echo_1.caller_name, "Angel");
        assert!(echo_1.active);
        assert!(echo_1.portrait_url.as_deref().is_some_and(|u| u.ends_with(".swf")));
        assert_eq!(sub_1, Some(("Angel".to_string(), "Synthetic angel echo line".to_string())));
        assert_eq!(dur_1, Some(8.5));

        // Advance past Angel's full 8.5s clip: ECHO and subtitle BOTH clear cleanly even if a
        // stale fallback banner/subtitle still lingers (single subtitle authority).
        let _ = q.advance(9.0);
        let (echo_2, sub_2, dur_2) = resolve_live_echo_and_subtitle(
            true,
            true,
            q.active_dialog(),
            q.pending_count() > 0,
            Some(&stale_fallback),
            Some(("Angel".to_string(), "Stale fallback subtitle".to_string())),
        );
        assert!(echo_2.is_none(), "finished Wwise ECHO must not be resurrected by stale fallback");
        assert!(sub_2.is_none(), "stale fallback subtitle must never leak after audio_saw_story_dialog");
        assert!(dur_2.is_none());

        // Async decode gap (`live_line == None`, `live_pending == true`): NEVER leak fallback subtitle.
        let (echo_gap, sub_gap, dur_gap) = resolve_live_echo_and_subtitle(
            true,
            false,
            None,
            true,
            Some(&stale_fallback),
            Some(("Claptrap".to_string(), "Out-of-sync fallback".to_string())),
        );
        assert!(echo_gap.is_none());
        assert!(sub_gap.is_none(), "fallback subtitle must never leak during async decode gap");
        assert!(dur_gap.is_none());

        // Headless/no-audio fallback still works when audio_attached == false.
        let (echo_hl, sub_hl, dur_hl) = resolve_live_echo_and_subtitle(
            false,
            false,
            None,
            false,
            Some(&stale_fallback),
            Some(("Angel".to_string(), "Headless line".to_string())),
        );
        assert_eq!(echo_hl.as_ref().map(|e| e.caller_name.as_str()), Some("Angel"));
        assert_eq!(sub_hl, Some(("Angel".to_string(), "Headless line".to_string())));
        assert!(dur_hl.is_none());
    }
}

/// Maps ActionScript `ExternalInterface.call("PlaySpecialUISound", "<name>")` cues (e.g.,
/// `"BootupLong"` / `"BootupGeneric"` from `UI_HUD/HUD.swf` `p1.init`) onto real cooked Wwise
/// events in `Startup.upk` (UNVERIFIED live gain/routing).
fn wwise_event_for_special_ui_sound(name: &str) -> Option<&'static str> {
    if name.eq_ignore_ascii_case("BootupLong")
        || name.eq_ignore_ascii_case("BootupShort")
        || name.eq_ignore_ascii_case("BootupGeneric")
    {
        Some("Ak_Play_UI_HUD_Initialize_Sequence")
    } else {
        None
    }
}

/// Pure helper resolving HUD `(echo_caller, dialog_subtitle, dialog_subtitle_duration_sec)` from the
/// live [`crate::audio::ActiveDialogLine`] when audio is attached, falling back to `EarlyCampaignController`
/// timers only in headless/no-audio runs (UNVERIFIED host sync).
fn resolve_live_echo_and_subtitle(
    audio_attached: bool,
    audio_saw_story_dialog: bool,
    live_line: Option<&crate::audio::ActiveDialogLine>,
    live_pending: bool,
    fallback_echo: Option<&EchoCallerHudState>,
    fallback_subtitle: Option<(String, String)>,
) -> (
    Option<EchoCallerHudState>,
    Option<(String, String)>,
    Option<f32>,
) {
    if audio_attached {
        if let Some(line) = live_line {
            let echo = line.is_echo.then(|| EchoCallerHudState {
                caller_name: line.speaker.clone(),
                portrait_url: Some(ow_assets::swf_movie::resolve_echo_portrait_url(
                    line.portrait_hint.as_deref().unwrap_or(&line.speaker),
                )),
                static_interference: false,
                active: true,
            });
            let subtitle = (!line.subtitle_text.trim().is_empty())
                .then(|| (line.speaker.clone(), line.subtitle_text.clone()));
            let duration = if line.has_audio
                && line.total_duration_sec.is_finite()
                && line.total_duration_sec > 0.0
            {
                Some(crate::audio::cues::subtitle_duration_for_dialog_line(
                    &line.subtitle_text,
                    Some(line.total_duration_sec),
                ))
            } else if line.total_duration_sec.is_finite() && line.total_duration_sec > 0.0 {
                Some(line.total_duration_sec)
            } else {
                Some(crate::audio::cues::subtitle_duration_for_dialog_line(
                    &line.subtitle_text,
                    None,
                ))
            };
            return (echo, subtitle, duration);
        }
        if live_pending || audio_saw_story_dialog {
            return (None, None, None);
        }
    }
    (fallback_echo.cloned(), fallback_subtitle, None)
}

/// Computes the vertical ceiling (`y` in pixels) above which `+XP` popups and level-up banners
/// should float so they never overlap either wide subtitles (`512 / 720`, exported
/// [`crate::hud_movie::SUBTITLE_MIN_TOP_Y`]) or an active `p1.init` ECHO bootup banner (`BOOT
/// SEQUENCE INITIATED` / `WEAPON DISPLAY MODULE`, `y ~= 445..545`, ceiling `432 / 720`;
/// **UNVERIFIED** fitted host clearance).
fn xp_banner_clearance_top_y(
    viewport_h: u32,
    subtitle_top_y: Option<f32>,
    hud_bootup_active: bool,
) -> Option<f32> {
    if hud_bootup_active {
        let bootup_top_y = viewport_h as f32 * (432.0 / 720.0);
        Some(subtitle_top_y.map_or(bootup_top_y, |y| y.min(bootup_top_y)))
    } else {
        subtitle_top_y
    }
}

/// Filters `snapshot.loot_beams` to retain only legacy / story objective beacons that are NOT
/// already rendered by [`crate::loot_meshes::WorldPickupMeshLayer`]'s lifted cooked-rarity
/// `Part_ItemLocatorStick` `LootBeamFxRenderer` so opened crate weapons never double-draw a
/// duplicate un-lifted legacy spire through the weapon receiver (Wave 5A P5-08 / P5-19; **UNVERIFIED**).
pub(super) fn filter_unmatched_legacy_loot_beams(
    beams: &[crate::loot::LootBeamVisual],
    pickups_3d: &[crate::loot::LootPickup3dVisual],
) -> Vec<crate::loot::LootBeamVisual> {
    if beams.is_empty() || pickups_3d.is_empty() {
        return beams.to_vec();
    }
    beams
        .iter()
        .filter(|beam| {
            !pickups_3d.iter().any(|p| {
                let Some(ref pb) = p.beam else {
                    return false;
                };
                if !beam.position.iter().all(|c| c.is_finite())
                    || !pb.position.iter().all(|c| c.is_finite())
                {
                    return false;
                }
                let dx = beam.position[0] - pb.position[0];
                let dy = beam.position[1] - pb.position[1];
                let dz = beam.position[2] - pb.position[2];
                (dx * dx + dy * dy + dz * dz) <= 4.0 && beam.rarity_label == pb.rarity_label
            })
        })
        .cloned()
        .collect()
}

/// Builds [`crate::vfx::PhaselockModifiers`] from Maya's live skill tree attached to
/// [`WindowedUiLayer`] so `VfxState::begin_phaselock_timeline` fires Converge / Helios / Ruin /
/// Sub-Sequence / Suspension visual stages accurately (Wave 5B P5-14 / P5-19; **UNVERIFIED**).
pub(super) fn phaselock_modifiers_from_ui(
    ui: Option<&WindowedUiLayer>,
) -> crate::vfx::PhaselockModifiers {
    let Some(layer) = ui else {
        return crate::vfx::PhaselockModifiers::default();
    };
    let mods = crate::skill_effects::LiveMayaSkillModifiers::from_skill_tree(layer.skill_tree());
    let suspension_grade = if mods.phaselock_duration_add_sec.is_finite()
        && mods.phaselock_duration_add_sec > 0.0
    {
        (mods.phaselock_duration_add_sec / crate::vfx::PHASELOCK_SUSPENSION_BONUS_PER_GRADE_SEC)
            .round()
            .clamp(0.0, 5.0) as u8
    } else {
        0
    };
    crate::vfx::PhaselockModifiers {
        converge: mods.converge_rank > 0,
        helios: mods.helios_rank > 0,
        ruin: mods.ruin_rank > 0,
        sub_sequence: mods.sub_sequence_rank > 0,
        suspension_grade,
        diminishing_returns: false,
    }
}



