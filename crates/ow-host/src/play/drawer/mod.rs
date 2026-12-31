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
    pub story_actor_sm3_materials: ow_core::DetMap<
        ow_assets::story_cast::StoryActorArchetype,
        crate::story_actors::StoryActorSm3MaterialBundle,
    >,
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
        story_actor_sm3_materials: ow_core::DetMap::new(),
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

    // Wave 35: extract cooked per-archetype SM3 material metadata and mip-capped textures for
    // `StoryActorLayer`'s compiled `FGPUSkinVertexFactory` `Sm3SkinnedRuntime` (Claptrap, Knuckle
    // Dragger, Hammerlock, Boom/Bewm, Captain Flynt, Sanctuary cast, etc.) off the render thread!
    let map_story_archetypes = crate::story_actors::story_archetypes_for_map(map_name);
    if !map_story_archetypes.is_empty() {
        out.story_actor_sm3_materials =
            crate::story_actors::extract_story_actor_sm3_materials_from_scene(
                &mut defs,
                &mut space,
                &scene,
                &mut mat_lib,
                map_story_archetypes,
            );
    }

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


mod draw_world;
mod impl_drawer;
mod impl_play_drawer;
mod wave21_25_drawer_glue;
#[cfg(test)]
mod tests;

pub use draw_world::{render_projectile_visual_frame, render_projectile_visual_frame_with_surface};
pub(crate) use draw_world::resolve_wake_camera_offset;
pub(super) use draw_world::{
    append_down_and_toast_overlay_rects, draw_world,     prime_equipped_weapon_thumbs, render_inspect_weapon_layer,
    render_projectile_visual_frame_with_muzzle_and_surface, strip_center_hip_crosshair_rects, view_from_director_camera,
    title_card_fov_deg, title_view, append_kismet_or_opening_fade_rect,
    append_matinee_director_fade_rect,
};
#[cfg(test)]
use crate::anim::arms::INTRO_CAMERA_MIN_FEET_CLEARANCE_UU;
#[cfg(test)]
pub(super) use draw_world::inspect_view_params_for_item;
#[cfg(test)]
use draw_world::{
    PLAYER_CAPSULE_HALF_HEIGHT_UU, TITLE_CARD_EYE_HEIGHT_FRACTION, TITLE_CARD_REARED_HEIGHT_MUL,
};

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

    fn desired_borderless_fullscreen(&self) -> Option<bool> {
        PlayDrawer::desired_borderless_fullscreen(self)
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


/// Maps ActionScript `ExternalInterface.call("PlaySpecialUISound", "<name>")` cues (e.g.,
/// `"BootupLong"` / `"BootupGeneric"` from `UI_HUD/HUD.swf` `p1.init`) onto real cooked Wwise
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



