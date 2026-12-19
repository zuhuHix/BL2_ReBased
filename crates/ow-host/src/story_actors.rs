//! Owner: lane STORY-C2 (extended by Wave 2 lane S2-5). GPU-skinned 3D world character renderer
//! (`StoryActorLayer`) for Borderlands 2's opening-campaign story NPCs, full Sanctuary town cast
//! (named NPCs, Firing Range Target Dummy, ambient citizens, Resistance patrols), early-game
//! enemies, and early-game bosses.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Pipeline & Clean-Room Status:** Consumes cooked `.upk` `SkeletalMesh`, decoded RGBA8
//! diffuse textures, and skeleton-bound `AnimSequence` clips directly from
//! [`ow_assets::story_cast::load_story_cast_for_map`] with zero `.psk`/`.psa` files and zero
//! new third-party crates. GPU skinning and stylized cel-ink rendering reuse
//! [`crate::anim::gpu::SkinnedMesh`] and one shared [`crate::anim::gpu::SkinnedSharedPipelines`]
//! instance across all pooled story actor slots.
//!
//! **UNVERIFIED host presentation:** Stylized cel-ink / rim / specular parameters, fallback
//! linear RGB tints when a diffuse texture is absent, per-instance emissive hit-flash /
//! Phaselock lighting boost, instance/pool caps, map archetype lists, and clip fallback rules
//! are clean-room host heuristics not verified in the running game.

use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use ow_assets::animation::BoundClip;
use ow_assets::skeletal::{Influence, SkinSection, SkinVertex, SkeletalMesh};
use ow_assets::story_cast::{
    LoadedStoryActorAsset, StoryActorArchetype, StoryAnimRole, StoryCreatureMaterialColors,
    align_root_track_to_bind_convention, load_story_cast_for_map,
};
use ow_assets::texture::{GpuTexture, read_texture};
use ow_core::DetMap;
use ow_core::num::{cos_f64, sin_f64};
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;

use crate::anim::gpu::{
    MAX_BONES, MasterGunGpuParams, SkinnedMaterialInput, SkinnedMaterialSpec, SkinnedMesh,
    SkinnedSharedPipelines, bind_normals,
};
use crate::anim::pose::{Skeleton, Wrap};
use crate::anim::skin::skin_matrices;
use crate::frame::{Affine, Mat4, ToEngine};
use crate::render::Lighting;

/// Maximum active story actors prepared and drawn in a single frame (sized to carry Sanctuary's
/// full named NPC cast + Firing Range Target Dummy + street citizens + Resistance patrols while
/// bounding frame time and GPU memory on integrated GPUs; host heuristic, **UNVERIFIED**).
pub const MAX_STORY_ACTOR_INSTANCES: usize = 64;

/// Maximum pooled [`SkinnedMesh`] GPU slots retained per [`StoryActorArchetype`] (host
/// heuristic, **UNVERIFIED**).
pub const MAX_SLOTS_PER_ARCHETYPE: usize = 36;

/// Maximum uploaded diffuse texture dimension in pixels for world story actors (keeps VRAM
/// compact even when `CharTextures.tfc` decodes 4096x4096 mips; host heuristic, **UNVERIFIED**).
pub const STORY_ACTOR_MIP_CAP: u32 = 512;

/// Stylized BL2 comic ink contour strength for world story actors (kept minimal because the
/// single screen-space `compute_bl2_ink_alpha` pass in `postprocess.rs` owns outer silhouettes,
/// leaving only subtle interior `bevel_ink` creases on skinned actors; **UNVERIFIED** host shading).
pub const STORY_ACTOR_INK_STRENGTH: f32 = 0.04;

/// Stylized BL2 sky-tinted silhouette rim strength for world story actors (lifted so dark
/// creature hide separates crisply from arctic snow; **UNVERIFIED** host shading).
pub const STORY_ACTOR_RIM_STRENGTH: f32 = 0.40;

/// Stylized Blinn-Phong specular intensity for world story actors (**UNVERIFIED** host shading).
pub const STORY_ACTOR_SPECULAR_INTENSITY: f32 = 0.25;

/// Stylized Blinn-Phong specular power for world story actors (**UNVERIFIED** host shading).
pub const STORY_ACTOR_SPECULAR_POWER: f32 = 16.0;

/// Subtle dark recessed sapphire-charcoal glass emissive for Claptrap's eye lens bezel
/// (`Mati_ClapTrapLensScripted` / lens slot) so the outer lens housing stays dark (`Y ~ 45-85`)
/// while the centered optical flare renders the pinpoint cyan iris; **UNVERIFIED** host
/// calibration approximating live `Borderlands2.exe` `Glacial_P`.
pub const CLAPTRAP_EYE_EMISSIVE: [f32; 3] = [0.008, 0.095, 0.155];

/// Deepened linear sapphire-charcoal fallback diffuse for Claptrap's eye lens slot when no diffuse
/// texture is bound so the recessed bezel frames the pinpoint iris instead of glowing edge-to-edge
/// (**UNVERIFIED** host calibration).
const CLAPTRAP_EYE_FALLBACK_DIFFUSE: [f32; 3] = [0.015, 0.14, 0.22];

/// HDR linear cyan-mint emissive glow for Claptrap's antenna tip beacon (well above `Bloom_Threshold = 1.0`
/// so Gaussian HDR bloom wraps it in a soft radial cyan-mint halo against bright arctic sky/fog;
/// **UNVERIFIED** host visual approximation matching live `Borderlands2.exe` `Glacial_P`).
pub const CLAPTRAP_ANTENNA_EMISSIVE: [f32; 3] = [0.55, 5.4, 5.0];

/// Alias for [`CLAPTRAP_ANTENNA_EMISSIVE`] naming the boosted HDR antenna beacon core explicitly
/// (**UNVERIFIED** host presentation).
pub const CLAPTRAP_ANTENNA_BEACON_EMISSIVE: [f32; 3] = CLAPTRAP_ANTENNA_EMISSIVE;

/// Octahedron radius (uu) for Claptrap's synthesized antenna-tip beacon core so it sits cleanly
/// inside the un-inked additive cyan optical flare without casting a blocky black diamond outline
/// at spawn framing distance (`~200-350 uu`; **UNVERIFIED** host presentation).
pub const CLAPTRAP_ANTENNA_BEACON_RADIUS_UU: f32 = 1.8;

/// Tight optical flare radius (uu) for Claptrap's eye lens so it renders a compact pinpoint cyan
/// iris inside his dark recessed sapphire-charcoal bezel (**UNVERIFIED** host calibration).
const CLAPTRAP_EYE_FLARE_RADIUS_UU: f32 = 3.5;

/// Crisp saturated linear cyan RGB tint for Claptrap's central eye iris optical flare
/// (**UNVERIFIED** host calibration).
const CLAPTRAP_EYE_FLARE_COLOR_RGB: [f32; 3] = [0.0, 2.35, 3.15];

/// Additive opacity for Claptrap's central eye iris optical flare (**UNVERIFIED** host
/// calibration).
const CLAPTRAP_EYE_FLARE_ALPHA: f32 = 0.68;

/// Synthetic material name appended when Claptrap's cooked mesh has an antenna bone without a
/// dedicated antenna-beacon material slot (**UNVERIFIED** host presentation).
const CLAPTRAP_ANTENNA_BEACON_MAT: &str = "Claptrap_AntennaBeacon_Emissive";

/// Classifies a Claptrap material slot name into its HDR linear RGB emissive glow, if any:
/// eye lens (`Mati_ClapTrapLensScripted`, `Mati_ClapTrapLensTeal`, `Master_HyperionEye`, `*lens*`,
/// `*eye*`) returns [`CLAPTRAP_EYE_EMISSIVE`], and antenna tip / beacon slots (`*antenna*`,
/// `*beacon*`, `*bulb*`, `*glow*`, `*light*`, `*lamp*`) return [`CLAPTRAP_ANTENNA_EMISSIVE`]
/// (**UNVERIFIED** host visual approximation).
pub fn claptrap_material_emissive(material_name: &str) -> Option<[f32; 3]> {
    let lower = material_name.to_ascii_lowercase();
    if lower.contains("lens") || lower.contains("eye") {
        return Some(CLAPTRAP_EYE_EMISSIVE);
    }
    if lower.contains("antenna")
        || lower.contains("beacon")
        || lower.contains("bulb")
        || lower.contains("glow")
        || lower.contains("light")
        || lower.contains("lamp")
    {
        return Some(CLAPTRAP_ANTENNA_EMISSIVE);
    }
    None
}

/// Appends a compact 6-vertex, 8-triangle glowing cyan-mint HDR beacon octahedron to Claptrap's
/// antenna tip bone when his mesh does not already carry a dedicated antenna/beacon material slot
/// (**UNVERIFIED** host visual approximation).
fn append_claptrap_antenna_beacon(mesh: &mut SkeletalMesh) -> bool {
    let has_antenna_mat = mesh.materials.iter().any(|m| {
        let l = m.to_ascii_lowercase();
        l.contains("antenna") || l.contains("beacon") || l.contains("bulb") || l.contains("glow")
    });
    if has_antenna_mat {
        return false;
    }
    // Locate the deepest / highest-Z antenna tip bone.
    let mut best_bone: Option<(usize, usize)> = None;
    for (idx, bone) in mesh.bones.iter().enumerate() {
        if !bone.name.to_ascii_lowercase().contains("antenna") {
            continue;
        }
        let mut depth = 0usize;
        let mut cur = bone.parent;
        let mut guard = 0usize;
        while let Some(p) = cur {
            depth += 1;
            guard += 1;
            if guard > mesh.bones.len() {
                break;
            }
            cur = mesh.bones.get(p).and_then(|b| b.parent);
        }
        if best_bone.is_none_or(|(_, best_d)| depth >= best_d) {
            best_bone = Some((idx, depth));
        }
    }
    let Some((tip_bone, _)) = best_bone else {
        return false;
    };

    // Find the antenna tip vertex in bind space (highest-Z vertex influenced by `tip_bone`, falling
    // back to the antenna bone's bind-pose origin).
    let mut tip_pos: Option<[f32; 3]> = None;
    for v in &mesh.vertices {
        if v.influences
            .iter()
            .any(|inf| inf.bone == tip_bone && inf.weight > 0.25)
            && v.position.iter().all(|c| c.is_finite())
            && tip_pos.is_none_or(|cur| v.position[2] > cur[2])
        {
            tip_pos = Some(v.position);
        }
    }
    if mesh.sections.is_empty() {
        return false;
    }
    let tip_pos = tip_pos.or_else(|| {
        let skel = Skeleton::new(mesh).ok()?;
        let pose = skel.bind_pose();
        let p = pose.bone_position(tip_bone)?;
        if !p.iter().all(|c| c.is_finite()) {
            return None;
        }
        Some([p[0] as f32, p[1] as f32, p[2] as f32])
    });
    let Some(center_raw) = tip_pos else {
        return false;
    };
    let center = [center_raw[0], center_raw[1], center_raw[2] + 1.5];
    let r = CLAPTRAP_ANTENNA_BEACON_RADIUS_UU;
    let offsets: [[f32; 3]; 6] = [
        [0.0, 0.0, r],
        [0.0, 0.0, -r],
        [r, 0.0, 0.0],
        [-r, 0.0, 0.0],
        [0.0, r, 0.0],
        [0.0, -r, 0.0],
    ];
    let base_vert = match u32::try_from(mesh.vertices.len()) {
        Ok(v) => v,
        Err(_) => return false,
    };
    let base_point = mesh.point_count.max(
        mesh.vertices
            .iter()
            .map(|v| v.point.saturating_add(1))
            .max()
            .unwrap_or(0),
    );
    let mat_slot = mesh.materials.len();
    mesh.materials.push(CLAPTRAP_ANTENNA_BEACON_MAT.to_owned());
    let first_index = mesh.indices.len();
    for (k, off) in offsets.iter().enumerate() {
        let pos = [center[0] + off[0], center[1] + off[1], center[2] + off[2]];
        mesh.vertices.push(SkinVertex::new(
            pos,
            [0.5, 0.5],
            base_point + k,
            vec![Influence::new(tip_bone, 1.0)],
        ));
    }
    mesh.point_count = base_point + offsets.len();
    let tris: [[u32; 3]; 8] = [
        [0, 2, 4],
        [0, 4, 3],
        [0, 3, 5],
        [0, 5, 2],
        [1, 4, 2],
        [1, 3, 4],
        [1, 5, 3],
        [1, 2, 5],
    ];
    for t in tris {
        mesh.indices.push(base_vert + t[0]);
        mesh.indices.push(base_vert + t[1]);
        mesh.indices.push(base_vert + t[2]);
    }
    mesh.sections
        .push(SkinSection::new(mat_slot, first_index, tris.len()));
    true
}

const GLACIAL_ARCHETYPES: &[StoryActorArchetype] = &[
    StoryActorArchetype::Claptrap,
    StoryActorArchetype::BullymongMonglet,
    StoryActorArchetype::BullymongAdult,
    StoryActorArchetype::BossKnuckleDragger,
];

const SOUTHERN_SHELF_ARCHETYPES: &[StoryActorArchetype] = &[
    StoryActorArchetype::Claptrap,
    StoryActorArchetype::SirHammerlock,
    StoryActorArchetype::BullymongMonglet,
    StoryActorArchetype::BullymongAdult,
    StoryActorArchetype::BanditPsycho,
    StoryActorArchetype::BanditMarauder,
    StoryActorArchetype::BossBoom,
    StoryActorArchetype::BossBewm,
    StoryActorArchetype::BossCaptainFlynt,
];

const ICE_ARCHETYPES: &[StoryActorArchetype] = &[
    StoryActorArchetype::SkagPup,
    StoryActorArchetype::BullymongAdult,
    StoryActorArchetype::BanditPsycho,
    StoryActorArchetype::BanditMarauder,
];

const SANCTUARY_ARCHETYPES: &[StoryActorArchetype] = &[
    StoryActorArchetype::Claptrap,
    StoryActorArchetype::SirHammerlock,
    StoryActorArchetype::Marcus,
    StoryActorArchetype::Scooter,
    StoryActorArchetype::Moxxi,
    StoryActorArchetype::Roland,
    StoryActorArchetype::Lilith,
    StoryActorArchetype::DrZed,
    StoryActorArchetype::Tannis,
    StoryActorArchetype::CrazyEarl,
    StoryActorArchetype::TargetDummy,
    StoryActorArchetype::CitizenMale,
    StoryActorArchetype::CitizenFemale,
    StoryActorArchetype::ResistanceFighter,
];

/// Per-frame draw descriptor for one world-space story NPC, early-game enemy, or boss instance.
#[derive(Debug, Clone, PartialEq)]
pub struct StoryActorDrawInstance {
    /// Stable logical instance ID (e.g. "claptrap_glacial", "enemy_1", "boss_knuckle_dragger").
    pub id: String,
    /// Which opening-campaign archetype to draw.
    pub archetype: StoryActorArchetype,
    /// World-space foot contact point `[x, y, z_ground]` in UE3 uu (Z = ground surface).
    pub feet_pos_uu: [f32; 3],
    /// World-space facing yaw in radians (UE3 +X forward, CCW around +Z).
    pub yaw_rad: f32,
    /// Optional uniform scale multiplier applied on top of `archetype.default_scale()` (default `1.0`, clamped finite positive).
    pub scale_mul: f32,
    /// Desired animation role (`Idle`, `Move`, `Attack`, `Death`, `Talk`).
    pub anim_role: StoryAnimRole,
    /// Elapsed animation time in seconds (looped for Idle/Move/Talk/Attack, clamped for Death).
    pub anim_time_sec: f32,
    /// Whether the actor is visible and should be drawn.
    pub visible: bool,
    /// Optional emissive hit-flash / Phaselock tint `[r, g, b]` in linear RGB (`[0.0, 0.0, 0.0]` default).
    pub emissive_tint: [f32; 3],
    /// When `true`, `feet_pos_uu` is an authoritative UE3 Matinee `SkeletalMeshActor.Location`
    /// placed verbatim without subtracting `ground_offset_z_uu` (lane W6B-INT-WIRE-ALL; **UNVERIFIED**).
    pub matinee_driven: bool,
}

impl StoryActorDrawInstance {
    /// Constructs a visible idle instance with unit scale multiplier and no emissive tint.
    pub fn new(
        id: impl Into<String>,
        archetype: StoryActorArchetype,
        feet_pos_uu: [f32; 3],
        yaw_rad: f32,
    ) -> Self {
        Self {
            id: id.into(),
            archetype,
            feet_pos_uu,
            yaw_rad,
            scale_mul: 1.0,
            anim_role: StoryAnimRole::Idle,
            anim_time_sec: 0.0,
            visible: true,
            emissive_tint: [0.0, 0.0, 0.0],
            matinee_driven: false,
        }
    }

    /// Returns `0.0` when `self.matinee_driven` is true so Matinee skeletal origins land verbatim
    /// at `SkeletalMeshActor.Location`, otherwise `template_ground_offset_z_uu`.
    pub fn effective_ground_offset_z_uu(&self, template_ground_offset_z_uu: f32) -> f32 {
        if self.matinee_driven {
            0.0
        } else {
            template_ground_offset_z_uu
        }
    }
}

/// Computes the engine-space world placement matrix placing an upright character mesh flush on
/// `feet_pos_uu[2]` facing `yaw_rad` around `+Z` with uniform `scale`.
///
/// Matches the UE3 `+X` forward / `+Y` right / `+Z` up coordinate convention of
/// [`crate::frame::Placement::affine`] and [`crate::frame::Affine::to_engine`]:
/// - Local origin sits at `[feet_pos_uu[0], feet_pos_uu[1], feet_pos_uu[2] - ground_offset_z_uu * scale]`
///   so a local vertex at `z = ground_offset_z_uu` lands at world `z = feet_pos_uu[2]`.
/// - Returns `None` when any input is non-finite, `scale <= 0.0`, or the resulting matrix does
///   not fit finite `f32` values.
pub fn story_actor_world_matrix(
    feet_pos_uu: [f32; 3],
    yaw_rad: f32,
    scale: f32,
    ground_offset_z_uu: f32,
) -> Option<Mat4> {
    if !feet_pos_uu.iter().all(|c| c.is_finite())
        || !yaw_rad.is_finite()
        || !(scale.is_finite() && scale > 0.0)
        || !ground_offset_z_uu.is_finite()
    {
        return None;
    }
    let y = f64::from(yaw_rad);
    let s = f64::from(scale);
    let (sy, cy) = (sin_f64(y), cos_f64(y));
    let origin_z = f64::from(feet_pos_uu[2]) - f64::from(ground_offset_z_uu) * s;
    let affine = Affine {
        rows: [
            [cy * s, sy * s, 0.0],
            [-sy * s, cy * s, 0.0],
            [0.0, 0.0, s],
        ],
        translation: [
            f64::from(feet_pos_uu[0]),
            f64::from(feet_pos_uu[1]),
            origin_z,
        ],
    };
    if !affine.is_finite() {
        return None;
    }
    let mat = affine.to_engine();
    mat.is_finite().then_some(mat)
}

/// Returns the canonical opening-campaign [`StoryActorArchetype`] list needed for `map_stem`
/// (matched ASCII case-insensitively, ignoring whitespace and an optional `.upk` suffix;
/// **UNVERIFIED** host map cast plan).
pub fn story_archetypes_for_map(map_stem: &str) -> &'static [StoryActorArchetype] {
    let lower = map_stem.trim().to_ascii_lowercase();
    let stem = lower.strip_suffix(".upk").unwrap_or(&lower);
    match stem {
        "glacial_p" | "glacialintro_p" | "glacial" | "glacialintro" => GLACIAL_ARCHETYPES,
        "southernshelf_p" | "southernshelf" => SOUTHERN_SHELF_ARCHETYPES,
        "ice_p" | "ice" | "threehornsdivide" | "threehornsdivide_p" => ICE_ARCHETYPES,
        "sanctuary_p" | "sanctuaryair_p" | "sanctuary" | "sanctuaryair" => SANCTUARY_ARCHETYPES,
        _ => &[],
    }
}

/// Fallback linear RGB colour used when an archetype's diffuse texture is absent
/// (**UNVERIFIED** host stand-in).
pub const fn story_actor_fallback_color(archetype: StoryActorArchetype) -> [f32; 3] {
    match archetype {
        StoryActorArchetype::Claptrap => [0.82, 0.58, 0.08],
        StoryActorArchetype::SirHammerlock => [0.38, 0.24, 0.16],
        StoryActorArchetype::Marcus => [0.55, 0.16, 0.12],
        StoryActorArchetype::Scooter => [0.24, 0.34, 0.52],
        StoryActorArchetype::BullymongMonglet => [0.52, 0.58, 0.66],
        StoryActorArchetype::BullymongAdult => [0.38, 0.44, 0.54],
        StoryActorArchetype::BanditPsycho => [0.64, 0.26, 0.18],
        StoryActorArchetype::BanditMarauder => [0.42, 0.28, 0.22],
        StoryActorArchetype::SkagPup => [0.48, 0.34, 0.22],
        StoryActorArchetype::BossKnuckleDragger => [0.28, 0.36, 0.50],
        StoryActorArchetype::BossBoom => [0.70, 0.22, 0.14],
        StoryActorArchetype::BossBewm => [0.58, 0.28, 0.14],
        StoryActorArchetype::BossCaptainFlynt => [0.62, 0.14, 0.12],
        StoryActorArchetype::Moxxi => [0.48, 0.10, 0.44],
        StoryActorArchetype::Roland => [0.34, 0.18, 0.14],
        StoryActorArchetype::Lilith => [0.62, 0.22, 0.16],
        StoryActorArchetype::DrZed => [0.16, 0.46, 0.44],
        StoryActorArchetype::Tannis => [0.42, 0.36, 0.28],
        StoryActorArchetype::CrazyEarl => [0.36, 0.30, 0.22],
        StoryActorArchetype::TargetDummy => [0.76, 0.52, 0.14],
        StoryActorArchetype::CitizenMale => [0.38, 0.40, 0.44],
        StoryActorArchetype::CitizenFemale => [0.46, 0.36, 0.32],
        StoryActorArchetype::ResistanceFighter => [0.52, 0.12, 0.12],
        _ => [0.50, 0.48, 0.45],
    }
}

/// Culling priority tier for a [`StoryActorArchetype`] (lower number = higher priority;
/// **UNVERIFIED** host culling policy):
/// - `0`: Named story NPCs, bosses, enemies, and quest/firing-range targets (`TargetDummy`), which
///   always keep draw slots ahead of ambient town crowds regardless of distance.
/// - `1`: Ambient Sanctuary citizens (`CitizenMale`, `CitizenFemale`) and Resistance patrols
///   (`ResistanceFighter`), sorted nearest-first within remaining draw capacity.
pub const fn story_actor_cull_priority(archetype: StoryActorArchetype) -> u8 {
    if archetype.is_ambient_npc() { 1 } else { 0 }
}

/// Recovers the world-space camera eye `[x, y, z]` (uu) from a perspective `proj * view_matrix`
/// [`Mat4`] (constructed by [`crate::frame::perspective_reverse_z`] or
/// [`crate::frame::perspective_reverse_z_infinite`] composed with [`crate::frame::view_matrix`]).
///
/// Because `view_matrix` maps orthonormal `(right, up, forward)` onto clip `(x, y, w)` with
/// positive focal scales, rows `0`, `1`, and `3` of `vp` yield the exact orthonormal basis and
/// eye projections without matrix inversion. Returns `None` cleanly for orthographic, non-finite,
/// or degenerate matrices (**UNVERIFIED** host helper).
pub fn camera_eye_from_vp(vp: &Mat4) -> Option<[f32; 3]> {
    if !vp.is_finite() {
        return None;
    }
    let row = |r: usize| -> [f64; 4] {
        [
            f64::from(vp.cols[0][r]),
            f64::from(vp.cols[1][r]),
            f64::from(vp.cols[2][r]),
            f64::from(vp.cols[3][r]),
        ]
    };
    let normalize_row = |r: [f64; 4]| -> Option<([f64; 3], f64)> {
        let len_sq = r[0] * r[0] + r[1] * r[1] + r[2] * r[2];
        if !len_sq.is_finite() || len_sq <= 1e-12 {
            return None;
        }
        let len = ow_core::num::sqrt_f64(len_sq);
        if !len.is_finite() || len <= 1e-6 {
            return None;
        }
        let inv = 1.0 / len;
        let axis = [r[0] * inv, r[1] * inv, r[2] * inv];
        let proj = -r[3] * inv;
        if axis.iter().all(|c| c.is_finite()) && proj.is_finite() {
            Some((axis, proj))
        } else {
            None
        }
    };
    let (u0, d0) = normalize_row(row(0))?;
    let (u1, d1) = normalize_row(row(1))?;
    let (u3, d3) = normalize_row(row(3))?;
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    if dot(u0, u1).abs() > 1e-2 || dot(u0, u3).abs() > 1e-2 || dot(u1, u3).abs() > 1e-2 {
        return None;
    }
    let eye = [
        (u0[0] * d0 + u1[0] * d1 + u3[0] * d3) as f32,
        (u0[1] * d0 + u1[1] * d1 + u3[1] * d3) as f32,
        (u0[2] * d0 + u1[2] * d1 + u3[2] * d3) as f32,
    ];
    eye.iter().all(|c| c.is_finite()).then_some(eye)
}

fn select_prioritized_story_actor_indices_with_filter(
    instances: &[StoryActorDrawInstance],
    camera_eye_uu: Option<[f32; 3]>,
    max_total: usize,
    max_per_archetype: usize,
    allow_archetype: impl Fn(StoryActorArchetype) -> bool,
) -> Vec<usize> {
    if instances.is_empty() || max_total == 0 || max_per_archetype == 0 {
        return Vec::new();
    }
    let valid_eye = camera_eye_uu.filter(|e| e.iter().all(|c| c.is_finite()));
    let mut candidates: Vec<(u8, f64, usize)> = Vec::with_capacity(instances.len());
    for (idx, inst) in instances.iter().enumerate() {
        if !inst.visible
            || !allow_archetype(inst.archetype)
            || !inst.feet_pos_uu.iter().all(|c| c.is_finite())
            || !inst.yaw_rad.is_finite()
        {
            continue;
        }
        let dist_sq = match valid_eye {
            Some(eye) => {
                let dx = f64::from(inst.feet_pos_uu[0]) - f64::from(eye[0]);
                let dy = f64::from(inst.feet_pos_uu[1]) - f64::from(eye[1]);
                let dz = f64::from(inst.feet_pos_uu[2]) - f64::from(eye[2]);
                let d2 = dx * dx + dy * dy + dz * dz;
                if d2.is_finite() { d2 } else { f64::INFINITY }
            }
            None => 0.0,
        };
        candidates.push((story_actor_cull_priority(inst.archetype), dist_sq, idx));
    }
    candidates.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.total_cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });

    let mut used_slots: DetMap<StoryActorArchetype, usize> = DetMap::new();
    let mut selected = Vec::with_capacity(candidates.len().min(max_total));
    for (_, _, idx) in candidates {
        if selected.len() >= max_total {
            break;
        }
        let arch = instances[idx].archetype;
        let used = *used_slots.get(&arch).unwrap_or(&0);
        if used >= max_per_archetype {
            continue;
        }
        used_slots.insert(arch, used + 1);
        selected.push(idx);
    }
    selected
}

/// Selects up to `max_total` visible story-actor indices (at most `max_per_archetype` per
/// [`StoryActorArchetype`]) using clean distance-prioritized culling: named NPCs, bosses, enemies,
/// and quest targets (`TargetDummy`) are always prioritized ahead of ambient citizens/patrols,
/// sorted nearest-first to `camera_eye_uu` within each priority tier (**UNVERIFIED** host culling
/// policy).
pub fn select_prioritized_story_actor_indices(
    instances: &[StoryActorDrawInstance],
    camera_eye_uu: Option<[f32; 3]>,
    max_total: usize,
    max_per_archetype: usize,
) -> Vec<usize> {
    select_prioritized_story_actor_indices_with_filter(
        instances,
        camera_eye_uu,
        max_total,
        max_per_archetype,
        |_| true,
    )
}

/// Selects the best bound clip for `requested` using the fallback chain:
/// `requested` -> role-matched secondary (`Work`/`Wave` -> `Talk`, `Talk` -> `Wave`) ->
/// [`StoryAnimRole::Idle`] -> first available role in canonical [`StoryAnimRole::ALL`] order ->
/// any remaining clip -> `None` (bind pose).
///
/// **UNVERIFIED** host animation fallback heuristic.
pub fn select_story_clip<'a>(
    clips: &'a DetMap<StoryAnimRole, BoundClip>,
    requested: StoryAnimRole,
) -> Option<&'a BoundClip> {
    if let Some(clip) = clips.get(&requested) {
        return Some(clip);
    }
    let fallbacks: &[StoryAnimRole] = match requested {
        StoryAnimRole::IntroDig => &[StoryAnimRole::Work, StoryAnimRole::Talk],
        StoryAnimRole::IntroSpeech => &[StoryAnimRole::Wave, StoryAnimRole::Talk],
        StoryAnimRole::BlindIdle => &[StoryAnimRole::Idle],
        StoryAnimRole::BlindMove => &[StoryAnimRole::Move],
        StoryAnimRole::Work | StoryAnimRole::Wave => &[StoryAnimRole::Talk],
        StoryAnimRole::Talk => &[StoryAnimRole::Wave],
        _ => &[],
    };
    for &sec in fallbacks {
        if let Some(clip) = clips.get(&sec) {
            return Some(clip);
        }
    }
    if requested != StoryAnimRole::Idle
        && let Some(idle) = clips.get(&StoryAnimRole::Idle)
    {
        return Some(idle);
    }
    for &role in StoryAnimRole::ALL {
        if let Some(clip) = clips.get(&role) {
            return Some(clip);
        }
    }
    clips.values().next()
}

/// Returns `(sanitized_time_sec, wrap_mode)` for `role` and `anim_time_sec`:
/// [`StoryAnimRole::Death`] clamps at its final frame (`Wrap::Clamp`), all other roles loop
/// (`Wrap::Loop`), and non-finite or negative times sanitize to `0.0` (**UNVERIFIED** host rule).
pub fn story_anim_playback(role: StoryAnimRole, anim_time_sec: f32) -> (f64, Wrap) {
    let wrap = match role {
        StoryAnimRole::Death => Wrap::Clamp,
        _ => Wrap::Loop,
    };
    let t = if anim_time_sec.is_finite() && anim_time_sec >= 0.0 {
        f64::from(anim_time_sec)
    } else {
        0.0
    };
    (t, wrap)
}

/// Non-blocking handle receiving decoded opening-campaign story actor assets from a background
/// `"ow-story-cast"` worker thread.
pub struct StoryCastLoadHandle {
    rx: mpsc::Receiver<DetMap<StoryActorArchetype, LoadedStoryActorAsset>>,
    done: bool,
}

impl StoryCastLoadHandle {
    /// Polls the background worker without blocking. Returns `Some(cast)` once when ready, or
    /// `None` if still loading, already taken, or if the worker exited without sending.
    pub fn try_take(&mut self) -> Option<DetMap<StoryActorArchetype, LoadedStoryActorAsset>> {
        if self.done {
            return None;
        }
        match self.rx.try_recv() {
            Ok(cast) => {
                self.done = true;
                Some(cast)
            }
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.done = true;
                None
            }
        }
    }

    /// Returns `true` while the background worker has not yet delivered or disconnected.
    pub fn is_pending(&self) -> bool {
        !self.done
    }
}

/// Spawns a background `"ow-story-cast"` thread calling
/// [`ow_assets::story_cast::load_story_cast_for_map`] without blocking the render/main thread.
pub fn spawn_story_cast_loader(
    cooked_dir: PathBuf,
    map_stem: String,
    archetypes: Vec<StoryActorArchetype>,
) -> StoryCastLoadHandle {
    let (tx, rx) = mpsc::channel();
    if archetypes.is_empty() {
        let _ = tx.send(DetMap::new());
        return StoryCastLoadHandle { rx, done: false };
    }
    let spawned = std::thread::Builder::new()
        .name("ow-story-cast".into())
        .spawn(move || {
            let loaded = load_story_cast_for_map(&cooked_dir, &map_stem, &archetypes);
            let _ = tx.send(loaded);
        });
    StoryCastLoadHandle {
        rx,
        done: spawned.is_err(),
    }
}

/// Halves an RGBA8 image with a 2x2 box filter (rounding to nearest integer channel value).
fn downsample_rgba_half(width: u32, height: u32, src: &[u8]) -> (u32, u32, Vec<u8>) {
    let nw = (width / 2).max(1);
    let nh = (height / 2).max(1);
    let mut dst = vec![0u8; (nw as usize) * (nh as usize) * 4];
    for ny in 0..nh {
        let sy0 = (ny * 2).min(height - 1) as usize;
        let sy1 = (ny * 2 + 1).min(height - 1) as usize;
        for nx in 0..nw {
            let sx0 = (nx * 2).min(width - 1) as usize;
            let sx1 = (nx * 2 + 1).min(width - 1) as usize;
            let i00 = (sy0 * width as usize + sx0) * 4;
            let i10 = (sy0 * width as usize + sx1) * 4;
            let i01 = (sy1 * width as usize + sx0) * 4;
            let i11 = (sy1 * width as usize + sx1) * 4;
            let out = (ny as usize * nw as usize + nx as usize) * 4;
            for c in 0..4 {
                let sum = u32::from(src[i00 + c])
                    + u32::from(src[i10 + c])
                    + u32::from(src[i01 + c])
                    + u32::from(src[i11 + c]);
                dst[out + c] = ((sum + 2) / 4) as u8;
            }
        }
    }
    (nw, nh, dst)
}

/// Converts a decoded RGBA8 diffuse buffer `(width, height, rgba)` into a mip-capped
/// [`GpuTexture::Rgba`] (with a full halving mip chain down to `1x1` for crisp anisotropic
/// filtering) by packaging the capped mips into an in-memory UE3 `PF_A8R8G8B8` [`Package`] and
/// decoding through [`ow_assets::texture::read_texture`].
///
/// Returns `None` cleanly if dimensions are zero, byte length mismatches, or `max_dim == 0`.
pub fn rgba_to_gpu_texture(
    label: &str,
    width: u32,
    height: u32,
    rgba: &[u8],
    max_dim: u32,
) -> Option<GpuTexture> {
    if width == 0 || height == 0 || max_dim == 0 {
        return None;
    }
    let expected = (width as usize)
        .checked_mul(height as usize)?
        .checked_mul(4)?;
    if rgba.len() != expected {
        return None;
    }

    let mut cur_w = width;
    let mut cur_h = height;
    let mut cur_buf: Vec<u8> = if cur_w > max_dim || cur_h > max_dim {
        let (nw, nh, buf) = downsample_rgba_half(cur_w, cur_h, rgba);
        cur_w = nw;
        cur_h = nh;
        let mut owned = buf;
        while cur_w > max_dim || cur_h > max_dim {
            let (nw2, nh2, buf2) = downsample_rgba_half(cur_w, cur_h, &owned);
            cur_w = nw2;
            cur_h = nh2;
            owned = buf2;
        }
        owned
    } else {
        rgba.to_vec()
    };

    let mut mips: Vec<(u32, u32, Vec<u8>)> = Vec::new();
    loop {
        let next = if cur_w > 1 || cur_h > 1 {
            Some(downsample_rgba_half(cur_w, cur_h, &cur_buf))
        } else {
            None
        };
        mips.push((cur_w, cur_h, cur_buf));
        match next {
            Some((nw, nh, nb)) => {
                cur_w = nw;
                cur_h = nh;
                cur_buf = nb;
            }
            None => break,
        }
    }

    let export_name: String = label
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    let export_name = if export_name.is_empty() {
        "StoryDiffuse".to_owned()
    } else {
        export_name
    };

    // Minimal plain UE3 832/46 package holding one inline PF_A8R8G8B8 Texture2D export.
    let names = [
        "None",
        "Core",
        "Class",
        "Texture2D",
        "Format",
        "ByteProperty",
        "EPixelFormat",
        "PF_A8R8G8B8",
        export_name.as_str(),
    ];
    let fname = |idx: i32| -> [u8; 8] {
        let mut out = [0u8; 8];
        out[..4].copy_from_slice(&idx.to_le_bytes());
        out
    };

    // Export payload: 4-byte prefix + Format ByteProperty tag + None + 16-byte native header + mips.
    let total_mip_bytes: usize = mips.iter().map(|(_, _, b)| b.len() + 24).sum();
    let mut payload = Vec::with_capacity(96 + total_mip_bytes);
    payload.extend_from_slice(&0u32.to_le_bytes());
    // Tag: Format (4), ByteProperty (5), size = 8, array_index = 0, detail = EPixelFormat (6), value = PF_A8R8G8B8 (7)
    payload.extend_from_slice(&fname(4));
    payload.extend_from_slice(&fname(5));
    payload.extend_from_slice(&8i32.to_le_bytes());
    payload.extend_from_slice(&0i32.to_le_bytes());
    payload.extend_from_slice(&fname(6));
    payload.extend_from_slice(&fname(7));
    payload.extend_from_slice(&fname(0));
    payload.extend_from_slice(&[0u8; 16]);
    payload.extend_from_slice(&u32::try_from(mips.len()).ok()?.to_le_bytes());
    for (mw, mh, mrgba) in &mips {
        let byte_len = u32::try_from(mrgba.len()).ok()?;
        payload.extend_from_slice(&0u32.to_le_bytes());
        payload.extend_from_slice(&byte_len.to_le_bytes());
        payload.extend_from_slice(&byte_len.to_le_bytes());
        payload.extend_from_slice(&0u32.to_le_bytes());
        for px in mrgba.chunks_exact(4) {
            // PF_A8R8G8B8 stores B, G, R, A on disk.
            payload.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
        payload.extend_from_slice(&mw.to_le_bytes());
        payload.extend_from_slice(&mh.to_le_bytes());
    }

    const HEADER_SIZE: usize = 48;
    const IMPORT_ROW: usize = 28;
    const EXPORT_ROW: usize = 68;
    let mut tables = Vec::with_capacity(256 + IMPORT_ROW + EXPORT_ROW + payload.len());
    for name in names {
        let len = i32::try_from(name.len() + 1).ok()?;
        tables.extend_from_slice(&len.to_le_bytes());
        tables.extend_from_slice(name.as_bytes());
        tables.push(0);
        tables.extend_from_slice(&[0u8; 8]);
    }
    let imports_at = HEADER_SIZE + tables.len();
    // Single import (-1): Core.Class Texture2D
    for word in [1i32, 0, 2, 0, 0, 3, 0] {
        tables.extend_from_slice(&word.to_le_bytes());
    }
    let exports_at = HEADER_SIZE + tables.len();
    let payload_at = exports_at + EXPORT_ROW;
    let payload_len = i32::try_from(payload.len()).ok()?;
    let payload_off = i32::try_from(payload_at).ok()?;
    // Single export (1): class=-1, super=0, outer=0, name=8, number=0, archetype=0, flags=0
    for word in [-1i32, 0, 0, 8, 0, 0] {
        tables.extend_from_slice(&word.to_le_bytes());
    }
    tables.extend_from_slice(&0u64.to_le_bytes());
    for word in [payload_len, payload_off, 0, 0] {
        tables.extend_from_slice(&word.to_le_bytes());
    }
    tables.extend_from_slice(&[0u8; 20]);
    tables.extend_from_slice(&payload);

    let mut bytes = Vec::with_capacity(HEADER_SIZE + tables.len());
    let summary_words: [u32; 12] = [
        0x9e2a_83c1,
        832 | (46 << 16),
        HEADER_SIZE as u32,
        0,
        0,
        names.len() as u32,
        HEADER_SIZE as u32,
        1,
        u32::try_from(exports_at).ok()?,
        1,
        u32::try_from(imports_at).ok()?,
        0,
    ];
    for w in summary_words {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    bytes.extend_from_slice(&tables);

    let pkg = Package::from_decoded(PathBuf::new(), export_name, bytes).ok()?;
    let tex = read_texture(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).ok()?;
    Some(GpuTexture::Rgba(tex))
}

/// Applies a per-instance linear RGB emissive hit-flash / Phaselock tint by lifting the
/// instance's ambient sky lighting channels without recreating GPU material bind groups
/// (**UNVERIFIED** host presentation).
fn apply_emissive_tint_to_lighting(lighting: &Lighting, tint: [f32; 3]) -> Lighting {
    let mut out = *lighting;
    let sanitize = |c: f32| if c.is_finite() && c > 0.0 { c.min(4.0) } else { 0.0 };
    let t = [sanitize(tint[0]), sanitize(tint[1]), sanitize(tint[2])];
    if t[0] > 0.0 || t[1] > 0.0 || t[2] > 0.0 {
        for k in 0..3 {
            out.sky_upper[k] = (out.sky_upper[k] + t[k]).min(4.0);
            out.sky_lower[k] = (out.sky_lower[k] + t[k] * 0.85).min(4.0);
        }
    }
    out
}

/// Maps extracted `Master_Creature` 3-zone paint color parameters into [`MasterGunGpuParams`]
/// for live GPU horizontal `p_Masks` (`u * 0.5` light/dark, `u * 0.5 + 0.5` RGB zone mask,
/// sRGB-decoded per `PHASELOCK_STOCK_DATA.md` & `tools/creature_zone.py`) tinting on Bullymongs,
/// Knuckle Dragger, and other 3-zone creatures (`detail_channel = 3`, `diffuse_scale = 1.0`,
/// `metallic = 0.0`, `spec_power = 16.0`; **UNVERIFIED** host visual approximation).
pub fn creature_colors_to_master_gun_params(
    colors: &StoryCreatureMaterialColors,
) -> MasterGunGpuParams {
    let emis = colors
        .emissive_color
        .map(|c| {
            let s = if colors.emissive_scale.is_finite() && colors.emissive_scale >= 0.0 {
                colors.emissive_scale.min(64.0)
            } else {
                1.0
            };
            [c[0] * s, c[1] * s, c[2] * s]
        })
        .unwrap_or([0.0, 0.0, 0.0]);
    MasterGunGpuParams {
        enabled: true,
        d_color: colors.d_color,
        midtone_a: colors.midtone_a,
        hilight_a: colors.hilight_a,
        shadow_a: colors.shadow_a,
        midtone_b: colors.midtone_b,
        hilight_b: colors.hilight_b,
        shadow_b: colors.shadow_b,
        midtone_c: colors.midtone_c,
        hilight_c: colors.hilight_c,
        shadow_c: colors.shadow_c,
        highlights_intensity: colors.highlights_intensity,
        shadows_intensity: colors.shadows_intensity,
        reflect_channel_scale: [0.0, 0.0, 0.0],
        reflect_color_scale: 0.0,
        spec_power: STORY_ACTOR_SPECULAR_POWER,
        detail_channel: 3,
        diffuse_scale: 1.0,
        emissive_color: emis,
        ..MasterGunGpuParams::default()
    }
}

/// Bind-pose dimensions in local uu, cached before attaching any optical effects.
/// UNVERIFIED approximation to the animated silhouette on a horizontal receiver.
#[derive(Clone, Copy)]
struct ShadowBounds {
    half_xy: [f32; 2],
    height: f32,
}

impl ShadowBounds {
    fn from_mesh(mesh: &SkeletalMesh) -> Self {
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for v in &mesh.vertices {
            for k in 0..3 {
                lo[k] = lo[k].min(v.position[k]);
                hi[k] = hi[k].max(v.position[k]);
            }
        }
        Self {
            half_xy: [0, 1].map(|k| (hi[k] - lo[k]) * 0.5),
            height: hi[2] - lo[2],
        }
    }

    fn project(self, feet: [f32; 3], yaw: f32, scale: f32, sun: [f32; 3]) -> crate::vfx::GroundShadowVisual {
        let [sx, sy, sz] = sun.map(f64::from);
        let horizontal = ow_core::num::sqrt_f64(sx * sx + sy * sy);
        let (dx, dy, reach) = if horizontal > 1e-6 && sun.iter().all(|v| v.is_finite()) && sz > 0.0 {
            (
                -sx / horizontal,
                -sy / horizontal,
                (horizontal / sz).min(2.5) as f32,
            )
        } else {
            // Overhead, absent or below-horizon light leaves only the contact footprint.
            (1.0, 0.0, 0.0)
        };
        let (s, c) = (sin_f64(f64::from(yaw)), cos_f64(f64::from(yaw)));
        let along = (dx * c + dy * s).abs() as f32;
        let across = (dy * c - dx * s).abs() as f32;
        let [x, y] = self.half_xy;
        let footprint = ((along * x + across * y) * scale).clamp(4.0, 180.0);
        // Widen minor axis ~1.7x so grazing low-camera angles project a clearly visible ground band
        // matching real BL2's ~18-26 px shadow height (UNVERIFIED host calibration).
        let width = ((across * x + along * y) * scale * 1.7).clamp(4.0, 180.0);
        // Keep the near end attached to the feet even at the VFX size limit.
        let shift = (self.height * scale * reach * 0.5).min(260.0 - footprint);
        let dir_xy = [dx as f32, dy as f32];
        crate::vfx::GroundShadowVisual {
            center: [
                feet[0] + dir_xy[0] * shift,
                feet[1] + dir_xy[1] * shift,
                feet[2] + 3.5,
            ],
            dir_xy,
            radius_major_uu: footprint + shift,
            radius_minor_uu: width,
            color_rgb: [0.0; 3],
            opacity: 0.55,
        }
    }
}

/// CPU template built once per loaded [`StoryActorArchetype`] after dropping raw full-res RGBA bytes.
struct StoryActorTemplate {
    shadow_bounds: ShadowBounds,
    archetype: StoryActorArchetype,
    mesh: SkeletalMesh,
    normals: Vec<[f32; 3]>,
    skeleton: Skeleton,
    bind_palette: Vec<Mat4>,
    diffuse: Option<GpuTexture>,
    /// Per-material-slot mip-capped diffuse textures parallel to `mesh.materials`
    /// (AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host presentation).
    material_diffuses: Vec<Option<GpuTexture>>,
    /// Per-material-slot mip-capped linear tangent-space normal maps parallel to `mesh.materials`
    /// (`ClapTrap_Nrm`, `PrimalBeast_Nrm`, etc.; **UNVERIFIED** host presentation).
    material_normals: Vec<Option<GpuTexture>>,
    /// Per-material-slot mip-capped linear `p_Masks` stacked light/zone maps parallel to
    /// `mesh.materials` (`PrimalBeast_Comp`, etc.; **UNVERIFIED** host presentation).
    material_masks: Vec<Option<GpuTexture>>,
    /// Per-material-slot `Master_Creature` 3-zone paint palettes parallel to `mesh.materials`
    /// (**UNVERIFIED** host presentation).
    material_creature_colors: Vec<Option<StoryCreatureMaterialColors>>,
    /// Bind-space `(bone_index, local_xyz)` of Claptrap's antenna tip for emitting his un-inked
    /// additive emerald-cyan beacon flare (**UNVERIFIED** host presentation).
    claptrap_beacon_anchor: Option<(usize, [f32; 3])>,
    /// Bind-space `(bone_index, local_xyz)` of Claptrap's eye lens for emitting a soft cyan bloom
    /// flare (**UNVERIFIED** host presentation).
    claptrap_eye_anchor: Option<(usize, [f32; 3])>,
    clips: DetMap<StoryAnimRole, BoundClip>,
    ground_offset_z_uu: f32,
    default_scale: f32,
    fallback_color: [f32; 3],
}

/// Locates a Claptrap skeletal mesh's antenna tip `(bone_index, bind_xyz)` for un-inked additive
/// beacon flare placement (**UNVERIFIED** host presentation).
fn locate_claptrap_beacon_anchor(mesh: &SkeletalMesh) -> Option<(usize, [f32; 3])> {
    let mut best_bone: Option<(usize, usize)> = None;
    for (idx, bone) in mesh.bones.iter().enumerate() {
        if !bone.name.to_ascii_lowercase().contains("antenna") {
            continue;
        }
        let mut depth = 0usize;
        let mut cur = bone.parent;
        let mut guard = 0usize;
        while let Some(p) = cur {
            depth += 1;
            guard += 1;
            if guard > mesh.bones.len() {
                break;
            }
            cur = mesh.bones.get(p).and_then(|b| b.parent);
        }
        if best_bone.is_none_or(|(_, best_d)| depth >= best_d) {
            best_bone = Some((idx, depth));
        }
    }
    let (tip_bone, _) = best_bone?;
    let mut tip_pos: Option<[f32; 3]> = None;
    for v in &mesh.vertices {
        if v.influences
            .iter()
            .any(|inf| inf.bone == tip_bone && inf.weight > 0.25)
            && v.position.iter().all(|c| c.is_finite())
            && tip_pos.is_none_or(|cur| v.position[2] > cur[2])
        {
            tip_pos = Some(v.position);
        }
    }
    let pos = tip_pos.or_else(|| {
        let skel = Skeleton::new(mesh).ok()?;
        let pose = skel.bind_pose();
        let p = pose.bone_position(tip_bone)?;
        p.iter()
            .all(|c| c.is_finite())
            .then_some([p[0] as f32, p[1] as f32, p[2] as f32])
    })?;
    Some((tip_bone, [pos[0], pos[1], pos[2] + 1.5]))
}

/// Locates Claptrap's eye lens `(bone_index, bind_xyz)` from eye/lens section vertices and nudges
/// it just clear of the front lens surface along the lens outward normal so the centered pinpoint
/// iris flare is never occluded by a flat or convex lens mesh under reverse-Z `Greater` depth
/// testing (**UNVERIFIED** host presentation).
fn locate_claptrap_eye_anchor(mesh: &SkeletalMesh) -> Option<(usize, [f32; 3])> {
    let mut sum = [0.0f64; 3];
    let mut normal_acc = [0.0f64; 3];
    let mut lens_positions: Vec<[f64; 3]> = Vec::new();
    let mut best_bone = 0usize;
    let mut best_weight = -1.0f32;
    for sec in &mesh.sections {
        let Some(mat_name) = mesh.materials.get(sec.material) else {
            continue;
        };
        let lower = mat_name.to_ascii_lowercase();
        if !(lower.contains("lens") || lower.contains("eye")) {
            continue;
        }
        let start = sec.first_index.min(mesh.indices.len());
        let end = start
            .saturating_add(sec.triangle_count.saturating_mul(3))
            .min(mesh.indices.len());
        for tri in mesh.indices[start..end].chunks_exact(3) {
            let v = |k: usize| mesh.vertices.get(tri[k] as usize);
            let (Some(a), Some(b), Some(c)) = (v(0), v(1), v(2)) else {
                continue;
            };
            if !a.position.iter().all(|x| x.is_finite())
                || !b.position.iter().all(|x| x.is_finite())
                || !c.position.iter().all(|x| x.is_finite())
            {
                continue;
            }
            let pa = a.position.map(f64::from);
            let pb = b.position.map(f64::from);
            let pc = c.position.map(f64::from);
            let e1 = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
            let e2 = [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]];
            // Match UE3's outward normal convention from `anim::gpu::bind_normals` (negated cross product).
            normal_acc[0] += -(e1[1] * e2[2] - e1[2] * e2[1]);
            normal_acc[1] += -(e1[2] * e2[0] - e1[0] * e2[2]);
            normal_acc[2] += -(e1[0] * e2[1] - e1[1] * e2[0]);
            for (vert, pos) in [(a, pa), (b, pb), (c, pc)] {
                sum[0] += pos[0];
                sum[1] += pos[1];
                sum[2] += pos[2];
                lens_positions.push(pos);
                for inf in &vert.influences {
                    if inf.weight > best_weight {
                        best_weight = inf.weight;
                        best_bone = inf.bone;
                    }
                }
            }
        }
    }
    if lens_positions.is_empty() {
        return None;
    }
    let inv = 1.0 / (lens_positions.len() as f64);
    let mut center = [sum[0] * inv, sum[1] * inv, sum[2] * inv];
    let n_len = ow_core::num::sqrt_f64(
        normal_acc[0] * normal_acc[0]
            + normal_acc[1] * normal_acc[1]
            + normal_acc[2] * normal_acc[2],
    );
    if n_len > 1e-6 && n_len.is_finite() {
        let n = [
            normal_acc[0] / n_len,
            normal_acc[1] / n_len,
            normal_acc[2] / n_len,
        ];
        let mut max_fwd = 0.0f64;
        for pos in &lens_positions {
            let fwd = (pos[0] - center[0]) * n[0]
                + (pos[1] - center[1]) * n[1]
                + (pos[2] - center[2]) * n[2];
            if fwd > max_fwd {
                max_fwd = fwd;
            }
        }
        let offset = max_fwd.clamp(0.0, 4.0) + 0.75;
        center[0] += n[0] * offset;
        center[1] += n[1] * offset;
        center[2] += n[2] * offset;
    }
    Some((
        best_bone,
        [center[0] as f32, center[1] as f32, center[2] as f32],
    ))
}

/// Transforms a bind-space point `p` by `world_mat * skin_palette[bone]`.
fn transform_skinned_point(world_mat: &Mat4, palette: &[Mat4], bone: usize, p: [f32; 3]) -> Option<[f32; 3]> {
    let skin = palette.get(bone)?;
    let combined = world_mat.mul(skin);
    let m = combined.cols;
    let x = f64::from(p[0]);
    let y = f64::from(p[1]);
    let z = f64::from(p[2]);
    let wx = f64::from(m[0][0]) * x + f64::from(m[1][0]) * y + f64::from(m[2][0]) * z + f64::from(m[3][0]);
    let wy = f64::from(m[0][1]) * x + f64::from(m[1][1]) * y + f64::from(m[2][1]) * z + f64::from(m[3][1]);
    let wz = f64::from(m[0][2]) * x + f64::from(m[1][2]) * y + f64::from(m[2][2]) * z + f64::from(m[3][2]);
    if wx.is_finite() && wy.is_finite() && wz.is_finite() {
        Some([wx as f32, wy as f32, wz as f32])
    } else {
        None
    }
}

fn convert_rgba_slots_to_gpu(
    prefix: &str,
    suffix: &str,
    slots_rgba: Vec<Option<(u32, u32, Vec<u8>)>>,
    max_dim: u32,
) -> Vec<Option<GpuTexture>> {
    let mut converted: Vec<Option<((u32, u32, Vec<u8>), GpuTexture)>> =
        Vec::with_capacity(slots_rgba.len());
    let mut out: Vec<Option<GpuTexture>> = Vec::with_capacity(slots_rgba.len());
    for (slot_idx, slot_rgba) in slots_rgba.into_iter().enumerate() {
        let gpu = match slot_rgba {
            Some((w, h, rgba)) => {
                let reused = converted.iter().flatten().find_map(|((cw, ch, crgba), tex)| {
                    (*cw == w && *ch == h && *crgba == rgba).then(|| tex.clone())
                });
                if let Some(tex) = reused {
                    converted.push(None);
                    Some(tex)
                } else {
                    let label = format!("{prefix}_{suffix}{slot_idx}");
                    let built = rgba_to_gpu_texture(&label, w, h, &rgba, max_dim);
                    if let Some(ref tex) = built {
                        converted.push(Some(((w, h, rgba), tex.clone())));
                    } else {
                        converted.push(None);
                    }
                    built
                }
            }
            None => {
                converted.push(None);
                None
            }
        };
        out.push(gpu);
    }
    out
}

impl StoryActorTemplate {
    #[cfg(test)]
    fn from_parts(
        archetype: StoryActorArchetype,
        mesh: SkeletalMesh,
        diffuse_rgba: Option<(u32, u32, Vec<u8>)>,
        material_diffuses_rgba: Vec<Option<(u32, u32, Vec<u8>)>>,
        clips: DetMap<StoryAnimRole, BoundClip>,
        ground_offset_z_uu: f32,
    ) -> Option<Self> {
        Self::from_full_parts(
            archetype,
            mesh,
            diffuse_rgba,
            material_diffuses_rgba,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            clips,
            ground_offset_z_uu,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn from_full_parts(
        archetype: StoryActorArchetype,
        mut mesh: SkeletalMesh,
        diffuse_rgba: Option<(u32, u32, Vec<u8>)>,
        material_diffuses_rgba: Vec<Option<(u32, u32, Vec<u8>)>>,
        material_normals_rgba: Vec<Option<(u32, u32, Vec<u8>)>>,
        material_masks_rgba: Vec<Option<(u32, u32, Vec<u8>)>>,
        material_creature_colors: Vec<Option<StoryCreatureMaterialColors>>,
        mut clips: DetMap<StoryAnimRole, BoundClip>,
        ground_offset_z_uu: f32,
    ) -> Option<Self> {
        if mesh.vertices.is_empty() || mesh.bones.is_empty() || mesh.bones.len() > MAX_BONES {
            return None;
        }
        let shadow_bounds = ShadowBounds::from_mesh(&mesh);
        // Locate Claptrap's antenna tip BEFORE appending the octahedron beacon mesh so the
        // additive optical flare centers dead-on the antenna tip instead of floating above it.
        let claptrap_beacon_anchor = if archetype == StoryActorArchetype::Claptrap {
            locate_claptrap_beacon_anchor(&mesh)
        } else {
            None
        };
        if archetype == StoryActorArchetype::Claptrap {
            let _ = append_claptrap_antenna_beacon(&mut mesh);
        }
        let claptrap_eye_anchor = if archetype == StoryActorArchetype::Claptrap {
            locate_claptrap_eye_anchor(&mesh)
        } else {
            None
        };
        // Align any inverted non-identity root-bone clip track (e.g. Claptrap's Bone_ROOT)
        // with the skeleton's bind-pose conjugation convention (idempotent; **UNVERIFIED**).
        for clip in clips.values_mut() {
            let _ = align_root_track_to_bind_convention(&mesh, clip);
        }
        let skeleton = Skeleton::new(&mesh).ok()?;
        let normals = bind_normals(&mesh);
        let bind_pose = skeleton.bind_pose();
        let bind_palette: Vec<Mat4> = skin_matrices(&skeleton, &bind_pose)
            .iter()
            .map(Affine::to_engine)
            .collect();
        // Downsample and pack per-slot and fallback RGBA8 buffers into compact mip-capped
        // GpuTextures, reusing identical buffers to avoid redundant downsampling, then drop
        // raw RGBA Vecs immediately.
        let mut converted_slots: Vec<Option<((u32, u32, Vec<u8>), GpuTexture)>> =
            Vec::with_capacity(material_diffuses_rgba.len());
        let mut material_diffuses: Vec<Option<GpuTexture>> =
            Vec::with_capacity(material_diffuses_rgba.len());
        for (slot_idx, slot_rgba) in material_diffuses_rgba.into_iter().enumerate() {
            let gpu = match slot_rgba {
                Some((w, h, rgba)) => {
                    let reused = converted_slots.iter().flatten().find_map(|((cw, ch, crgba), tex)| {
                        (*cw == w && *ch == h && *crgba == rgba).then(|| tex.clone())
                    });
                    if let Some(tex) = reused {
                        converted_slots.push(None);
                        Some(tex)
                    } else {
                        let label = format!("{}_mat{slot_idx}", archetype.display_name());
                        let built =
                            rgba_to_gpu_texture(&label, w, h, &rgba, STORY_ACTOR_MIP_CAP);
                        if let Some(ref tex) = built {
                            converted_slots.push(Some(((w, h, rgba), tex.clone())));
                        } else {
                            converted_slots.push(None);
                        }
                        built
                    }
                }
                None => {
                    converted_slots.push(None);
                    None
                }
            };
            material_diffuses.push(gpu);
        }
        let diffuse = diffuse_rgba
            .and_then(|(w, h, rgba)| {
                let reused = converted_slots.iter().flatten().find_map(|((cw, ch, crgba), tex)| {
                    (*cw == w && *ch == h && *crgba == rgba).then(|| tex.clone())
                });
                reused.or_else(|| {
                    rgba_to_gpu_texture(archetype.display_name(), w, h, &rgba, STORY_ACTOR_MIP_CAP)
                })
            })
            .or_else(|| material_diffuses.iter().find_map(Clone::clone));
        drop(converted_slots);
        let material_normals = convert_rgba_slots_to_gpu(
            archetype.display_name(),
            "nrm",
            material_normals_rgba,
            STORY_ACTOR_MIP_CAP,
        );
        let material_masks = convert_rgba_slots_to_gpu(
            archetype.display_name(),
            "msk",
            material_masks_rgba,
            STORY_ACTOR_MIP_CAP,
        );
        let safe_ground = if ground_offset_z_uu.is_finite() {
            ground_offset_z_uu
        } else {
            0.0
        };
        let raw_scale = archetype.default_scale();
        let default_scale = if raw_scale.is_finite() && raw_scale > 0.0 {
            raw_scale
        } else {
            1.0
        };
        Some(Self {
            shadow_bounds,
            archetype,
            mesh,
            normals,
            skeleton,
            bind_palette,
            diffuse,
            material_diffuses,
            material_normals,
            material_masks,
            material_creature_colors,
            claptrap_beacon_anchor,
            claptrap_eye_anchor,
            clips,
            ground_offset_z_uu: safe_ground,
            default_scale,
            fallback_color: story_actor_fallback_color(archetype),
        })
    }

    fn material_slot_count(&self) -> usize {
        let max_section_mat = self
            .mesh
            .sections
            .iter()
            .map(|s| s.material.saturating_add(1))
            .max()
            .unwrap_or(0);
        max_section_mat.max(self.mesh.materials.len()).max(1)
    }

    #[cfg(test)]
    fn material_specs(&self) -> Vec<SkinnedMaterialSpec> {
        self.material_specs_with_claptrap_eye_hidden(false)
    }

    fn material_specs_with_claptrap_eye_hidden(&self, claptrap_eye_hidden: bool) -> Vec<SkinnedMaterialSpec> {
        let count = self.material_slot_count();
        (0..count)
            .map(|i| {
                let mat_name = self.mesh.materials.get(i).map(String::as_str).unwrap_or("");
                let slot_normal = self.material_normals.get(i).and_then(|t| t.clone());
                let slot_masks = self.material_masks.get(i).and_then(|t| t.clone());
                let slot_creature = self
                    .material_creature_colors
                    .get(i)
                    .and_then(|c| c.as_ref());
                let claptrap_emissive = if self.archetype == StoryActorArchetype::Claptrap {
                    claptrap_material_emissive(mat_name)
                } else {
                    None
                };
                if let Some(emissive_color) = claptrap_emissive {
                    let is_beacon = mat_name.to_ascii_lowercase().contains("antenna")
                        || mat_name.to_ascii_lowercase().contains("beacon");
                    let slot_diffuse = self.material_diffuses.get(i).and_then(|t| t.clone());
                    let eye_dimmed = !is_beacon && claptrap_eye_hidden;
                    let fallback = if is_beacon {
                        [0.22, 0.95, 1.0]
                    } else if eye_dimmed {
                        [0.004, 0.006, 0.008]
                    } else {
                        CLAPTRAP_EYE_FALLBACK_DIFFUSE
                    };
                    let effective_emissive = if eye_dimmed { [0.0, 0.0, 0.0] } else { emissive_color };
                    return SkinnedMaterialSpec {
                        base: SkinnedMaterialInput {
                            emissive_color: effective_emissive,
                            color_fallback: fallback,
                            alpha_clip: None,
                            ..SkinnedMaterialInput::default()
                        },
                        gpu_diffuse: if eye_dimmed { None } else { slot_diffuse },
                        gpu_normal: if is_beacon { None } else { slot_normal },
                        ink_strength: if is_beacon { 0.0 } else { 0.12 },
                        rim_strength: if is_beacon { 0.0 } else { STORY_ACTOR_RIM_STRENGTH },
                        specular_intensity: if is_beacon || eye_dimmed { 0.0 } else { 0.45 },
                        specular_power: 32.0,
                        ..SkinnedMaterialSpec::default()
                    };
                }
                let slot_diffuse = self
                    .material_diffuses
                    .get(i)
                    .and_then(|t| t.clone())
                    .or_else(|| self.diffuse.clone());
                let (master_gun, gpu_masks, is_creature_zone) = match (slot_creature, slot_masks) {
                    (Some(colors), Some(masks)) => (
                        Some(creature_colors_to_master_gun_params(colors)),
                        Some(masks),
                        true,
                    ),
                    _ => (None, None, false),
                };
                SkinnedMaterialSpec {
                    base: SkinnedMaterialInput {
                        color_fallback: self.fallback_color,
                        alpha_clip: None,
                        ..SkinnedMaterialInput::default()
                    },
                    gpu_diffuse: slot_diffuse,
                    gpu_normal: slot_normal,
                    gpu_masks,
                    masks_horizontal_split: is_creature_zone,
                    masks_srgb: is_creature_zone,
                    master_gun,
                    ink_strength: STORY_ACTOR_INK_STRENGTH,
                    rim_strength: STORY_ACTOR_RIM_STRENGTH,
                    specular_intensity: STORY_ACTOR_SPECULAR_INTENSITY,
                    specular_power: STORY_ACTOR_SPECULAR_POWER,
                    metallic: 0.0,
                    ..SkinnedMaterialSpec::default()
                }
            })
            .collect()
    }

    #[cfg(test)]
    fn build_skinned_slot(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shared: Arc<SkinnedSharedPipelines>,
    ) -> Result<SkinnedMesh, String> {
        self.build_skinned_slot_with_claptrap_eye(device, queue, shared, false)
    }

    fn build_skinned_slot_with_claptrap_eye(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shared: Arc<SkinnedSharedPipelines>,
        claptrap_eye_hidden: bool,
    ) -> Result<SkinnedMesh, String> {
        let specs = self.material_specs_with_claptrap_eye_hidden(claptrap_eye_hidden);
        SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            shared,
            &self.mesh,
            Some(&self.normals),
            &specs,
            Some(STORY_ACTOR_MIP_CAP),
        )
    }

    fn sample_palette(&self, role: StoryAnimRole, anim_time_sec: f32) -> Option<Vec<Mat4>> {
        let clip = select_story_clip(&self.clips, role)?;
        let (t, wrap) = story_anim_playback(role, anim_time_sec);
        let pose = self.skeleton.sample(clip, t, wrap).ok()?;
        let palette: Vec<Mat4> = skin_matrices(&self.skeleton, &pose)
            .iter()
            .map(Affine::to_engine)
            .collect();
        if palette.len() == self.skeleton.bone_count() && palette.iter().all(Mat4::is_finite) {
            Some(palette)
        } else {
            None
        }
    }
}

/// Pooled GPU-skinned world character renderer for opening-campaign story NPCs, enemies, and bosses.
///
/// Starts completely empty and lazy: zero disk I/O and zero GPU pipeline compilation occur until
/// assets arrive via [`Self::start_background_load`] or [`Self::ingest_loaded_cast`] and
/// [`Self::prepare`] receives visible instances.
pub struct StoryActorLayer {
    pending_load: Option<StoryCastLoadHandle>,
    load_started: bool,
    templates: DetMap<StoryActorArchetype, StoryActorTemplate>,
    shared_pipelines: Option<Arc<SkinnedSharedPipelines>>,
    pools: DetMap<StoryActorArchetype, Vec<SkinnedMesh>>,
    active_draws: Vec<(StoryActorArchetype, usize)>,
    active_glow_flares: Vec<crate::vfx::GlowFlareVisual>,
    active_ground_shadows: Vec<crate::vfx::GroundShadowVisual>,
    /// True while Claptrap's eye is missing during Chapter 1's `BLINDSIDED` beat (`ToggleEyeOff`).
    claptrap_blinded: bool,
    /// Last applied eye-hidden material state for Claptrap's cached GPU pool slot.
    last_claptrap_eye_hidden: bool,
}

impl Default for StoryActorLayer {
    fn default() -> Self {
        Self::new()
    }
}

impl StoryActorLayer {
    /// Creates an empty, lazy [`StoryActorLayer`] performing zero disk or GPU work.
    pub fn new() -> Self {
        Self {
            pending_load: None,
            load_started: false,
            templates: DetMap::new(),
            shared_pipelines: None,
            pools: DetMap::new(),
            active_draws: Vec::new(),
            active_glow_flares: Vec::new(),
            active_ground_shadows: Vec::new(),
            claptrap_blinded: false,
            last_claptrap_eye_hidden: false,
        }
    }

    /// Updates whether Claptrap is currently blinded (`BLINDSIDED` beat), suppressing his cyan iris
    /// optical flare and dimming his eye lens emissive until his eye is returned (**UNVERIFIED**).
    pub fn set_claptrap_blinded(&mut self, blinded: bool) {
        self.claptrap_blinded = blinded;
    }

    /// Spawns a non-blocking background cast load for [`story_archetypes_for_map`] if that map
    /// has story archetypes and loading has not already started.
    pub fn start_background_load(&mut self, cooked_dir: &Path, map_stem: &str) {
        if self.load_started {
            return;
        }
        let archetypes = story_archetypes_for_map(map_stem);
        if archetypes.is_empty() {
            return;
        }
        self.load_started = true;
        self.pending_load = Some(spawn_story_cast_loader(
            cooked_dir.to_path_buf(),
            map_stem.to_owned(),
            archetypes.to_vec(),
        ));
    }

    /// Non-blocking poll of any active background loader, ingesting ready templates when complete.
    /// Returns the number of newly ingested templates (`0` if still loading or idle).
    pub fn poll_background_load(&mut self) -> usize {
        let Some(handle) = self.pending_load.as_mut() else {
            return 0;
        };
        if let Some(cast) = handle.try_take() {
            self.pending_load = None;
            let before = self.templates.len();
            self.ingest_loaded_cast(cast);
            return self.templates.len().saturating_sub(before);
        }
        if !handle.is_pending() {
            self.pending_load = None;
        }
        0
    }

    /// Borrows the shared [`SkinnedSharedPipelines`] once initialized so sibling skinned-mesh
    /// layers (such as [`crate::loot_meshes::LootContainerMeshLayer`]) can reuse the same GPU
    /// pipeline without recompiling shaders.
    pub fn shared_pipelines(&self) -> Option<Arc<SkinnedSharedPipelines>> {
        self.shared_pipelines.as_ref().map(Arc::clone)
    }

    /// Builds CPU templates from decoded cooked [`LoadedStoryActorAsset`] entries, dropping raw
    /// full-resolution `diffuse_rgba` buffers after building compact mip-capped [`GpuTexture`]s.
    /// Any archetype whose skeleton fails to build is skipped cleanly without panicking.
    pub fn ingest_loaded_cast(&mut self, cast: DetMap<StoryActorArchetype, LoadedStoryActorAsset>) {
        for (archetype, asset) in cast {
            let clips: DetMap<StoryAnimRole, BoundClip> = asset
                .clips
                .into_iter()
                .map(|(role, clip)| (role, clip.bound))
                .collect();
            if let Some(template) = StoryActorTemplate::from_full_parts(
                archetype,
                asset.mesh.mesh,
                asset.diffuse_rgba,
                asset.material_diffuses,
                asset.material_normals,
                asset.material_masks,
                asset.material_creature_colors,
                clips,
                asset.ground_offset_z_uu,
            ) {
                self.templates.insert(archetype, template);
                // Drop stale GPU slots if an archetype was reloaded.
                self.pools.remove(&archetype);
            }
        }
    }

    /// Polls any pending background cast load, evaluates animation clips, updates bone palettes
    /// and world transforms, and records compute skinning passes for all visible ready instances
    /// (up to [`MAX_STORY_ACTOR_INSTANCES`] total and [`MAX_SLOTS_PER_ARCHETYPE`] per archetype).
    ///
    /// Returns the number of drawable instances prepared for [`Self::draw`].
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        scene_format: wgpu::TextureFormat,
        vp: &Mat4,
        lighting: &Lighting,
        instances: &[StoryActorDrawInstance],
    ) -> usize {
        self.active_draws.clear();
        self.active_glow_flares.clear();
        self.active_ground_shadows.clear();
        self.poll_background_load();

        if instances.is_empty() || self.templates.is_empty() {
            return 0;
        }

        let need_new_pipelines = self
            .shared_pipelines
            .as_ref()
            .is_none_or(|p| p.target_format() != scene_format);
        if need_new_pipelines {
            self.shared_pipelines = Some(Arc::new(SkinnedSharedPipelines::new(
                device,
                scene_format,
            )));
            self.pools.clear();
        }
        let shared = Arc::clone(
            self.shared_pipelines
                .as_ref()
                .expect("shared_pipelines initialized above"),
        );

        let camera_eye_uu = camera_eye_from_vp(vp);
        let selected_indices = select_prioritized_story_actor_indices_with_filter(
            instances,
            camera_eye_uu,
            MAX_STORY_ACTOR_INSTANCES,
            MAX_SLOTS_PER_ARCHETYPE,
            |arch| self.templates.contains_key(&arch),
        );

        let mut used_slots: DetMap<StoryActorArchetype, usize> = DetMap::new();

        for idx in selected_indices {
            let inst = &instances[idx];
            if self.active_draws.len() >= MAX_STORY_ACTOR_INSTANCES {
                break;
            }
            if !inst.visible {
                continue;
            }
            let Some(template) = self.templates.get(&inst.archetype) else {
                continue;
            };
            let slot_idx = *used_slots.get(&inst.archetype).unwrap_or(&0);
            if slot_idx >= MAX_SLOTS_PER_ARCHETYPE {
                continue;
            }

            let scale_mul = if inst.scale_mul.is_finite() && inst.scale_mul > 0.0 {
                inst.scale_mul.clamp(1e-3, 100.0)
            } else {
                1.0
            };
            let effective_scale = template.default_scale * scale_mul;
            // Matinee-driven actors carry exact UE3 `SkeletalMeshActor.Location` origins and must
            // land verbatim without subtracting `ground_offset_z_uu` (lane W6B-INT-WIRE-ALL).
            let ground_offset_z_uu =
                inst.effective_ground_offset_z_uu(template.ground_offset_z_uu);
            let Some(world_mat) = story_actor_world_matrix(
                inst.feet_pos_uu,
                inst.yaw_rad,
                effective_scale,
                ground_offset_z_uu,
            ) else {
                continue;
            };

            let sampled_palette = template.sample_palette(inst.anim_role, inst.anim_time_sec);
            let palette: &[Mat4] = sampled_palette
                .as_deref()
                .unwrap_or(&template.bind_palette);

            let claptrap_eye_hidden = inst.archetype == StoryActorArchetype::Claptrap
                && (self.claptrap_blinded
                    || matches!(
                        inst.anim_role,
                        StoryAnimRole::BlindIdle | StoryAnimRole::BlindMove
                    ));
            if inst.archetype == StoryActorArchetype::Claptrap
                && claptrap_eye_hidden != self.last_claptrap_eye_hidden
            {
                self.pools.remove(&StoryActorArchetype::Claptrap);
                self.last_claptrap_eye_hidden = claptrap_eye_hidden;
            }

            let pool = self.pools.entry(inst.archetype).or_default();
            if pool.len() <= slot_idx {
                match template.build_skinned_slot_with_claptrap_eye(
                    device,
                    queue,
                    Arc::clone(&shared),
                    claptrap_eye_hidden,
                ) {
                    Ok(slot) => pool.push(slot),
                    Err(_) => continue,
                }
            }

            let slot = &mut pool[slot_idx];
            if slot.skin(queue, encoder, palette, &world_mat).is_err() {
                continue;
            }
            slot.set_foot_grounding(if inst.matinee_driven {
                None
            } else {
                Some(inst.feet_pos_uu[2])
            });
            let inst_lighting = apply_emissive_tint_to_lighting(lighting, inst.emissive_tint);
            slot.set_story_actor_view(queue, vp, &inst_lighting);

            // Collect per-frame un-inked additive optical flares (Claptrap antenna beacon halo +
            // eye bloom) and directional ground contact shadow ellipses for `VfxRenderer`
            // (**UNVERIFIED** host presentation).
            if inst.archetype == StoryActorArchetype::Claptrap {
                if let Some((bone, local)) = template.claptrap_beacon_anchor
                    && let Some(world_tip) = transform_skinned_point(&world_mat, palette, bone, local)
                {
                    self.active_glow_flares.push(crate::vfx::GlowFlareVisual {
                        position: world_tip,
                        radius_uu: 13.5 * effective_scale,
                        color_rgb: [0.16, 2.85, 2.35],
                        alpha: 0.92,
                    });
                }
                if !claptrap_eye_hidden
                    && let Some((bone, local)) = template.claptrap_eye_anchor
                    && let Some(world_eye) = transform_skinned_point(&world_mat, palette, bone, local)
                {
                    // Crisp, jewel-sized cyan optical lens highlight inside Claptrap's dark circular
                    // bezel (S >= 0.55, compact hot core) while leaving the antenna beacon untouched
                    // (UNVERIFIED host calibration).
                    self.active_glow_flares.push(crate::vfx::GlowFlareVisual {
                        position: world_eye,
                        radius_uu: CLAPTRAP_EYE_FLARE_RADIUS_UU * effective_scale,
                        color_rgb: CLAPTRAP_EYE_FLARE_COLOR_RGB,
                        alpha: CLAPTRAP_EYE_FLARE_ALPHA,
                    });
                }
            }
            if !inst.matinee_driven {
                self.active_ground_shadows.push(template.shadow_bounds.project(
                    inst.feet_pos_uu,
                    inst.yaw_rad,
                    effective_scale,
                    lighting.sun_direction,
                ));
            }

            *used_slots.entry(inst.archetype).or_insert(0) = slot_idx + 1;
            self.active_draws.push((inst.archetype, slot_idx));
        }

        self.active_draws.len()
    }

    /// Un-inked additive optical glow flares collected during the most recent [`Self::prepare`]
    /// (e.g. Claptrap's antenna beacon aura & eye bloom).
    pub fn active_glow_flares(&self) -> &[crate::vfx::GlowFlareVisual] {
        &self.active_glow_flares
    }

    /// Directional grounded contact shadow ellipses collected during the most recent [`Self::prepare`].
    pub fn active_ground_shadows(&self) -> &[crate::vfx::GroundShadowVisual] {
        &self.active_ground_shadows
    }

    /// Draws every story actor prepared during the most recent [`Self::prepare`] call into the
    /// scene render pass.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        for &(archetype, slot_idx) in &self.active_draws {
            if let Some(slot) = self.pools.get(&archetype).and_then(|p| p.get(slot_idx)) {
                slot.draw_in(pass);
            }
        }
    }

    /// Returns `true` when at least one story actor is prepared and ready to draw this frame.
    pub fn has_ready_draws(&self) -> bool {
        !self.active_draws.is_empty()
    }

    /// Returns the number of loaded [`StoryActorArchetype`] templates ready for rendering.
    pub fn loaded_archetype_count(&self) -> usize {
        self.templates.len()
    }

    /// Returns `true` when a specific [`StoryActorArchetype`] template is loaded and ready.
    pub fn has_archetype(&self, archetype: StoryActorArchetype) -> bool {
        self.templates.contains_key(&archetype)
    }

    /// Returns `true` while a background cast load is currently in flight.
    pub fn is_loading(&self) -> bool {
        self.pending_load
            .as_ref()
            .is_some_and(StoryCastLoadHandle::is_pending)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex};
    use ow_assets::story_cast::load_story_actor_from_package;
    use ow_core::units::Rotator;
    use ow_package::testkit::{PackageBuilder, words};

    use super::*;
    use crate::frame::{perspective_reverse_z, view_matrix};
    use crate::render::DEPTH_FORMAT;

    #[test]
    fn shadow_projects_scaled_bounds_against_sun_and_limits_grazing_reach() {
        let bounds = ShadowBounds {
            half_xy: [16.0, 8.0],
            height: 60.0,
        };
        let feet = [5.0, 8.0, 2.0];
        let oblique = bounds.project(feet, 0.0, 1.0, [3.0, -4.0, 5.0]);
        assert_eq!(oblique.dir_xy, [-0.6, 0.8]);
        assert_eq!(oblique.center, [-13.0, 32.0, 5.5]);
        assert!((oblique.radius_major_uu - 46.0).abs() < 1e-4);
        assert!((oblique.radius_minor_uu - 29.92).abs() < 1e-4);
        assert!((oblique.opacity - 0.55).abs() < 1e-6);
        let rotated = bounds.project(feet, std::f32::consts::FRAC_PI_2, 2.0, [-1.0, 0.0, 1.0]);
        assert!((rotated.radius_major_uu - 76.0).abs() < 1e-4);
        assert!((rotated.radius_minor_uu - 54.4).abs() < 1e-4);
        for sun in [[0.0, 0.0, 1.0], [1.0, 0.0, -1.0], [f32::NAN; 3]] {
            let contact = bounds.project(feet, 0.0, 1.0, sun);
            assert_eq!(contact.center[..2], feet[..2]);
            assert_eq!(contact.radius_major_uu, 16.0);
        }
        let low = bounds.project(feet, 0.0, 1.0, [-1.0, 0.0, 0.001]);
        assert_eq!(low.radius_major_uu, 91.0);
        let large = bounds.project(feet, 0.0, 5.0, [-1.0, 0.0, 0.001]);
        assert_eq!(large.radius_major_uu, 260.0);
        assert_eq!(large.center[0] - large.radius_major_uu, feet[0] - 80.0);
    }

    #[test]
    #[ignore = "needs a GPU adapter or the software fallback"]
    fn directional_shadow_resolves_on_coplanar_snow_but_not_over_occluders() {
        use crate::anim::gpu::{sky_balance_tests::resolved_frame, tests::headless};
        use crate::vfx::{VfxRenderer, VfxState};
        let (device, queue, errors) = headless().expect("headless GPU");
        let mut vfx = VfxRenderer::new(&device, crate::render::SCENE_HDR_FORMAT).unwrap();
        // Top-down 128 uu square. The lifted quad lies exactly at the receiver's depth.
        let mut vp = Mat4::IDENTITY;
        vp.cols[3][3] = 64.0;
        let bounds = ShadowBounds {
            half_xy: [12.0, 12.0],
            height: 44.0,
        };
        let shadow = bounds.project([0.0, 0.0, 28.5], 0.0, 1.0, [1.0, 0.0, 1.0]);
        let count = vfx
            .update_with_ambient_and_actor_fx(
                &queue,
                &vp,
                [0.0, 0.0, 64.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                &VfxState::new(),
                None,
                &[],
                &[shadow],
            )
            .unwrap();
        assert_eq!(count, 1);
        let snow = wgpu::Color {
            r: 0.06,
            g: 0.13,
            b: 0.32,
            a: 1.0,
        };
        let sample = |depth| {
            let frame = resolved_frame(&device, &queue, &vp, 0.8, snow, depth, |pass| vfx.draw(pass));
            [21, 32, 37, 43].map(|x: usize| {
                let i = (32 * 64 + x) * 4;
                0.2126 * f32::from(frame[i])
                    + 0.7152 * f32::from(frame[i + 1])
                    + 0.0722 * f32::from(frame[i + 2])
            })
        };
        let [umbra, foot, edge, lit] = sample(0.5);
        let fmt = |x: f32| ow_core::fmt::fmt_f(f64::from(x), 2);
        eprintln!(
            "shadow Y={} foot={} edge={} snow={} ratio={} dY={}",
            fmt(umbra),
            fmt(foot),
            fmt(edge),
            fmt(lit),
            fmt(umbra / lit),
            fmt(umbra - lit)
        );
        assert!(
            (0.55..=0.72).contains(&(umbra / lit)) && umbra - lit <= -18.0,
            "coplanar ground shadow umbra ratio/delta out of range: umbra={umbra} lit={lit}"
        );
        assert!(umbra <= foot + 0.5 && foot < edge && edge < lit);
        let covered = sample(0.6);
        assert!((covered[0] - covered[3]).abs() < 1.0);
        assert!(errors.lock().unwrap().is_empty());
    }

    #[test]
    #[ignore = "needs a GPU adapter or the software fallback"]
    fn directional_shadow_visible_at_grazing_wakeup_angle_over_undulating_snow() {
        use crate::anim::gpu::{sky_balance_tests::resolved_frame_sized, tests::headless};
        use crate::vfx::{VfxRenderer, VfxState};

        let (device, queue, errors) = headless().expect("headless GPU");
        let mut vfx = VfxRenderer::new(&device, crate::render::SCENE_HDR_FORMAT).unwrap();

        // 3.5 degree grazing wake-up camera at eye [0, 0, 14.7] looking along +X toward actor feet
        // at [240, 0, 0] (atan(14.7 / 240) = 3.505 deg) at 256x256 so the grazing band spans
        // multiple vertical pixels instead of aliasing between 64x64 pixel centers.
        let size = (256u32, 256u32);
        let eye = [0.0f32, 0.0, 14.7];
        let cam = crate::camera::FlyCamera::at(eye, Rotator::default());
        let vp = cam.view_projection(size.0, size.1).unwrap();

        // Synthetic 1-bone undulating snow strip with a 2.0 uu crest running directly through the
        // actor's shadow footprint (`x in 140..320, y in -160..60`).
        let mut verts = Vec::new();
        let mut idxs = Vec::new();
        let grid = 8usize;
        for gy in 0..=grid {
            for gx in 0..=grid {
                let fx = gx as f32 / grid as f32;
                let fy = gy as f32 / grid as f32;
                let x = 140.0 + fx * 180.0;
                let y = -160.0 + fy * 220.0;
                // Smooth 2.0 uu snow undulation peaking inside the cast shadow region.
                let z = 2.0 * (sin_f64(f64::from(fx * std::f32::consts::PI))
                    * sin_f64(f64::from(fy * std::f32::consts::PI))) as f32;
                let pt = gy * (grid + 1) + gx;
                verts.push(SkinVertex::new(
                    [x, y, z],
                    [fx, fy],
                    pt,
                    vec![Influence::new(0, 1.0)],
                ));
            }
        }
        for gy in 0..grid {
            for gx in 0..grid {
                let a = (gy * (grid + 1) + gx) as u32;
                let b = a + 1;
                let c = a + (grid + 1) as u32;
                let d = c + 1;
                idxs.extend_from_slice(&[a, b, d, a, d, c]);
            }
        }
        let snow_mesh = SkeletalMesh::new(
            vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
            verts,
            idxs,
            vec![SkinSection::new(0, 0, grid * grid * 2)],
            vec!["SynthSnow".into()],
        );
        let snow_normals = vec![[0.0, 0.0, 1.0]; snow_mesh.vertices.len()];
        let snow_spec = SkinnedMaterialSpec::flat([0.45, 0.50, 0.56])
            .with_ink_strength(0.0)
            .with_rim_strength(0.0)
            .with_specular_intensity(0.0);
        let snow_gpu = SkinnedMesh::new_with_specs(
            &device,
            &queue,
            crate::render::SCENE_HDR_FORMAT,
            &snow_mesh,
            Some(&snow_normals),
            &[snow_spec],
        )
        .unwrap();
        let mut enc = device.create_command_encoder(&Default::default());
        snow_gpu
            .skin(&queue, &mut enc, &[Mat4::IDENTITY], &Mat4::IDENTITY)
            .unwrap();
        queue.submit([enc.finish()]);

        let mut snow_light = Lighting::viewer();
        snow_light.sun = [0.4, 0.45, 0.6];
        snow_light.sky_upper = [0.35, 0.42, 0.55];
        snow_light.sky_lower = [0.25, 0.30, 0.40];
        snow_light.exposure = 1.0;
        snow_gpu.set_view(&queue, &vp, &snow_light);

        // Claptrap-scale bounds casting a directional shadow to screen-left (-Y in UE3 +X forward).
        let bounds = ShadowBounds {
            half_xy: [22.0, 22.0],
            height: 60.0,
        };
        let shadow = bounds.project([240.0, 0.0, 0.0], 0.0, 1.0, [0.0, 1.0, 0.65]);
        let count = vfx
            .update_with_ambient_and_actor_fx(
                &queue,
                &vp,
                eye,
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
                &VfxState::new(),
                None,
                &[],
                &[shadow],
            )
            .unwrap();
        assert_eq!(count, 1);

        let base_frame = resolved_frame_sized(&device, &queue, size, &vp, 0.8, wgpu::Color::BLACK, 0.0, |pass| {
            snow_gpu.draw_in(pass);
        });
        let shadow_frame = resolved_frame_sized(&device, &queue, size, &vp, 0.8, wgpu::Color::BLACK, 0.0, |pass| {
            snow_gpu.draw_in(pass);
            vfx.draw(pass);
        });

        let w = size.0 as usize;
        let luma_at = |frame: &[u8], x: usize, y: usize| -> f32 {
            let i = (y * w + x) * 4;
            0.2126 * f32::from(frame[i])
                + 0.7152 * f32::from(frame[i + 1])
                + 0.0722 * f32::from(frame[i + 2])
        };

        let mut min_dy = 0.0f32;
        let mut shaded_pixels = 0usize;
        for y in 128..256 {
            for x in 0..160 {
                let base_y = luma_at(&base_frame, x, y);
                if base_y < 30.0 {
                    continue;
                }
                let dy = luma_at(&shadow_frame, x, y) - base_y;
                if dy < min_dy {
                    min_dy = dy;
                }
                if dy <= -18.0 {
                    shaded_pixels += 1;
                }
            }
        }
        eprintln!(
            "3.5 deg grazing shadow over 2 uu snow undulation: min_dY={} shaded_pixels(dY<=-18)={shaded_pixels}",
            ow_core::fmt::fmt_f(f64::from(min_dy), 2)
        );
        assert!(
            min_dy <= -18.0 && shaded_pixels >= 30,
            "directional ground shadow must remain visibly dark (dY <= -18) at 3.5 deg grazing angle over 2 uu undulating snow, got min_dY={min_dy} shaded_pixels={shaded_pixels}"
        );

        // Also verify a vertical foreground occluder at x=190 spanning the full cast-shadow width
        // does NOT allow the biased shadow to bleed through.
        let occ_mesh = SkeletalMesh::new(
            vec![Bone::new("Root", None, BoneTransform::IDENTITY)],
            vec![
                SkinVertex::new([190.0, -140.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([190.0, 40.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([190.0, 40.0, 40.0], [1.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([190.0, -140.0, 40.0], [0.0, 1.0], 3, vec![Influence::new(0, 1.0)]),
            ],
            vec![0, 1, 2, 0, 2, 3],
            vec![SkinSection::new(0, 0, 2)],
            vec!["SynthOcc".into()],
        );
        let occ_spec = SkinnedMaterialSpec::flat([0.45, 0.50, 0.56])
            .with_ink_strength(0.0)
            .with_rim_strength(0.0)
            .with_specular_intensity(0.0);
        let occ_gpu = SkinnedMesh::new_with_specs(
            &device,
            &queue,
            crate::render::SCENE_HDR_FORMAT,
            &occ_mesh,
            Some(&[[-1.0, 0.0, 0.0]; 4]),
            &[occ_spec],
        )
        .unwrap();
        let mut enc2 = device.create_command_encoder(&Default::default());
        occ_gpu
            .skin(&queue, &mut enc2, &[Mat4::IDENTITY], &Mat4::IDENTITY)
            .unwrap();
        queue.submit([enc2.finish()]);
        occ_gpu.set_view(&queue, &vp, &snow_light);

        let occ_base = resolved_frame_sized(&device, &queue, size, &vp, 0.8, wgpu::Color::BLACK, 0.0, |pass| {
            snow_gpu.draw_in(pass);
            occ_gpu.draw_in(pass);
        });
        let occ_shadow = resolved_frame_sized(&device, &queue, size, &vp, 0.8, wgpu::Color::BLACK, 0.0, |pass| {
            snow_gpu.draw_in(pass);
            occ_gpu.draw_in(pass);
            vfx.draw(pass);
        });
        let mut max_bleed = 0.0f32;
        for y in 128..240 {
            for x in 56..136 {
                let diff = (luma_at(&occ_shadow, x, y) - luma_at(&occ_base, x, y)).abs();
                if diff > max_bleed {
                    max_bleed = diff;
                }
            }
        }
        assert!(
            max_bleed < 1.5,
            "ground shadow bias must not bleed through foreground vertical occluder, got max_bleed={max_bleed}"
        );
        assert!(errors.lock().unwrap().is_empty());
    }

    #[test]
    #[ignore = "needs a GPU adapter or the software fallback"]
    fn claptrap_eye_flare_stays_tight_crisp_cyan_while_beacon_stays_bright() {
        use crate::anim::gpu::{sky_balance_tests::resolved_frame_sized, tests::headless};
        use crate::vfx::{VfxRenderer, VfxState};

        let (device, queue, errors) = headless().expect("headless GPU");
        let mut vfx = VfxRenderer::new(&device, crate::render::SCENE_HDR_FORMAT).unwrap();
        let size = (256u32, 256u32);
        let vp = crate::camera::FlyCamera::at([0.0; 3], Rotator::default())
            .view_projection(size.0, size.1)
            .unwrap();
        let bg = wgpu::Color {
            r: 0.02,
            g: 0.03,
            b: 0.05,
            a: 1.0,
        };
        let luma = |px: [u8; 3]| {
            0.2126 * f32::from(px[0]) + 0.7152 * f32::from(px[1]) + 0.0722 * f32::from(px[2])
        };

        // 1. Tightened Claptrap eye optical flare vs old oversized flare control.
        let eye_flare = crate::vfx::GlowFlareVisual {
            position: [120.0, 0.0, 0.0],
            radius_uu: CLAPTRAP_EYE_FLARE_RADIUS_UU,
            color_rgb: CLAPTRAP_EYE_FLARE_COLOR_RGB,
            alpha: CLAPTRAP_EYE_FLARE_ALPHA,
        };
        let old_oversized_eye_flare = crate::vfx::GlowFlareVisual {
            position: [120.0, 0.0, 0.0],
            radius_uu: 5.2,
            color_rgb: [0.02, 0.78, 1.18],
            alpha: 0.42,
        };
        let beacon_flare = crate::vfx::GlowFlareVisual {
            position: [120.0, 0.0, 0.0],
            radius_uu: 13.5,
            color_rgb: [0.16, 2.85, 2.35],
            alpha: 0.92,
        };

        let (eye_frame, old_frame, beacon_frame) = {
            let mut render_flare = |flare: crate::vfx::GlowFlareVisual| -> Vec<u8> {
                let count = vfx
                    .update_with_ambient_and_actor_fx(
                        &queue,
                        &vp,
                        [0.0; 3],
                        [0.0, 1.0, 0.0],
                        [0.0, 0.0, 1.0],
                        &VfxState::new(),
                        None,
                        &[flare],
                        &[],
                    )
                    .unwrap();
                assert_eq!(count, 1);
                resolved_frame_sized(&device, &queue, size, &vp, 0.8, bg, 0.0, |pass| vfx.draw(pass))
            };
            (
                render_flare(eye_flare),
                render_flare(old_oversized_eye_flare),
                render_flare(beacon_flare),
            )
        };

        let w = size.0 as usize;
        let center_px = |frame: &[u8]| -> [u8; 3] {
            let i = ((w / 2) * w + (w / 2)) * 4;
            [frame[i], frame[i + 1], frame[i + 2]]
        };
        let count_above = |frame: &[u8], thresh: f32| -> usize {
            frame
                .chunks_exact(4)
                .filter(|px| luma([px[0], px[1], px[2]]) > thresh)
                .count()
        };

        let px = center_px(&eye_frame);
        let mx = f32::from(px[0].max(px[1]).max(px[2]));
        let mn = f32::from(px[0].min(px[1]).min(px[2]));
        let sat = if mx > 0.0 { (mx - mn) / mx } else { 0.0 };
        let eye_hot_px = count_above(&eye_frame, 130.0);
        let old_hot_px = count_above(&old_frame, 130.0);
        let beacon_px = center_px(&beacon_frame);
        let beacon_y = luma(beacon_px);
        let beacon_hot_px = count_above(&beacon_frame, 200.0);

        // 2. Render a synthetic eye-lens mesh with the Loop 9 dark sapphire-charcoal bezel
        // (`CLAPTRAP_EYE_EMISSIVE` + `CLAPTRAP_EYE_FALLBACK_DIFFUSE`) + centered `claptrap_eye_anchor`
        // pinpoint iris flare vs the Loop 8 uniform glowing disc (`[0.06, 0.90, 1.25]` +
        // `[0.04, 0.55, 0.75]`).
        let bones = vec![Bone::new("Root", None, BoneTransform::IDENTITY)];
        let inf = vec![Influence::new(0, 1.0)];
        let lens_mesh = SkeletalMesh::new(
            bones,
            vec![
                SkinVertex::new([0.0, -5.0, -5.0], [0.0, 1.0], 0, inf.clone()),
                SkinVertex::new([0.0, 5.0, -5.0], [1.0, 1.0], 1, inf.clone()),
                SkinVertex::new([0.0, 5.0, 5.0], [1.0, 0.0], 2, inf.clone()),
                SkinVertex::new([0.0, -5.0, 5.0], [0.0, 0.0], 3, inf),
            ],
            vec![0, 1, 2, 0, 2, 3],
            vec![SkinSection::new(0, 0, 2)],
            vec!["Mati_ClapTrapLensScripted".into()],
        );
        let (eye_bone, eye_local) =
            locate_claptrap_eye_anchor(&lens_mesh).expect("lens section eye anchor");
        assert_eq!(eye_bone, 0);
        assert!(
            eye_local[0] < -0.5,
            "eye anchor must sit cleanly in front of the -X facing lens mesh, got {eye_local:?}"
        );
        let twilight = Lighting {
            sun_direction: [-0.6, -0.38, 0.7],
            sun: [0.2, 0.7, 2.2],
            sky_upper: [0.01, 0.17, 0.85],
            sky_lower: [0.02, 0.05, 0.16],
            exposure: 1.0 / 3.05,
            fog: crate::render::FogParams::disabled(),
        };
        let mut render_eye_combo = |dist_uu: f32,
                                    fallback_diffuse: [f32; 3],
                                    emissive: [f32; 3],
                                    flare: crate::vfx::GlowFlareVisual|
         -> Vec<u8> {
            let lens_place =
                crate::frame::Placement::new([dist_uu, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
                    .affine()
                    .unwrap()
                    .to_engine();
            let spec = SkinnedMaterialSpec::flat(fallback_diffuse)
                .with_emissive_color(emissive)
                .with_ink_strength(0.12)
                .with_specular_intensity(0.45)
                .with_specular_power(32.0);
            let gpu = SkinnedMesh::new_with_specs(
                &device,
                &queue,
                crate::render::SCENE_HDR_FORMAT,
                &lens_mesh,
                Some(&[[-1.0, 0.0, 0.0]; 4]),
                &[spec],
            )
            .unwrap();
            let mut enc = device.create_command_encoder(&Default::default());
            gpu.skin(&queue, &mut enc, &[Mat4::IDENTITY], &lens_place).unwrap();
            queue.submit([enc.finish()]);
            gpu.set_story_actor_view(&queue, &vp, &twilight);
            let world_eye = transform_skinned_point(&lens_place, &[Mat4::IDENTITY], eye_bone, eye_local)
                .expect("transformed eye anchor");
            let _ = vfx
                .update_with_ambient_and_actor_fx(
                    &queue,
                    &vp,
                    [0.0; 3],
                    [0.0, 1.0, 0.0],
                    [0.0, 0.0, 1.0],
                    &VfxState::new(),
                    None,
                    &[crate::vfx::GlowFlareVisual {
                        position: world_eye,
                        ..flare
                    }],
                    &[],
                )
                .unwrap();
            resolved_frame_sized(&device, &queue, size, &vp, 0.8, bg, 0.0, |pass| {
                gpu.draw_in(pass);
                vfx.draw(pass);
            })
        };

        let loop8_eye_flare = crate::vfx::GlowFlareVisual {
            position: [120.0, 0.0, 0.0],
            radius_uu: 2.2,
            color_rgb: [0.04, 1.15, 1.55],
            alpha: 0.28,
        };
        let tight_frame = render_eye_combo(
            120.0,
            CLAPTRAP_EYE_FALLBACK_DIFFUSE,
            CLAPTRAP_EYE_EMISSIVE,
            eye_flare,
        );
        let loop8_frame = render_eye_combo(
            120.0,
            [0.04, 0.55, 0.75],
            [0.06, 0.90, 1.25],
            loop8_eye_flare,
        );
        // At 75 uu in 256x256, px/uu (~2.44) matches 1280x720 Glacial_P framing where Claptrap's
        // eye bezel spans ~28-30 px across (~678 px disc).
        let hd_scale_frame = render_eye_combo(
            75.0,
            CLAPTRAP_EYE_FALLBACK_DIFFUSE,
            CLAPTRAP_EYE_EMISSIVE,
            eye_flare,
        );

        let px_at = |frame: &[u8], x: usize, y: usize| -> [u8; 3] {
            let i = (y * w + x) * 4;
            [frame[i], frame[i + 1], frame[i + 2]]
        };
        // Outer lens bezel corners at (±5 px, ±5 px) from center inside the ~15x15 px lens quad at 120 uu.
        let bezel_offsets: [(isize, isize); 4] = [(-5, -5), (5, -5), (-5, 5), (5, 5)];
        let bezel_max_y = |frame: &[u8]| -> f32 {
            bezel_offsets
                .iter()
                .map(|&(dx, dy)| {
                    let x = (w as isize / 2 + dx) as usize;
                    let y = (w as isize / 2 + dy) as usize;
                    luma(px_at(frame, x, y))
                })
                .fold(0.0f32, f32::max)
        };
        let tight_bezel_y = bezel_max_y(&tight_frame);
        let tight_bezel_px = px_at(&tight_frame, w / 2 + 5, w / 2 + 5);
        let loop8_bezel_y = bezel_max_y(&loop8_frame);

        let tight_center = center_px(&tight_frame);
        let tight_center_y = luma(tight_center);
        let tight_y180_px = count_above(&tight_frame, 180.0);
        let tight_y200_px = count_above(&tight_frame, 200.0);
        let tight_y220_px = count_above(&tight_frame, 220.0);
        let loop8_y180_px = count_above(&loop8_frame, 180.0);

        let hd_center = center_px(&hd_scale_frame);
        let hd_center_y = luma(hd_center);
        let hd_y180_px = count_above(&hd_scale_frame, 180.0);
        let hd_y200_px = count_above(&hd_scale_frame, 200.0);
        let hd_y220_px = count_above(&hd_scale_frame, 220.0);
        let hd_bezel_px = px_at(&hd_scale_frame, w / 2 + 9, w / 2 + 9);
        let hd_bezel_y = luma(hd_bezel_px);

        let tight_mx = f32::from(tight_center[0].max(tight_center[1]).max(tight_center[2]));
        let tight_mn = f32::from(tight_center[0].min(tight_center[1]).min(tight_center[2]));
        let tight_sat = if tight_mx > 0.0 {
            (tight_mx - tight_mn) / tight_mx
        } else {
            0.0
        };

        let hd_mx = f32::from(hd_center[0].max(hd_center[1]).max(hd_center[2]));
        let hd_mn = f32::from(hd_center[0].min(hd_center[1]).min(hd_center[2]));
        let hd_sat = if hd_mx > 0.0 {
            (hd_mx - hd_mn) / hd_mx
        } else {
            0.0
        };

        eprintln!(
            "Claptrap eye flare center RGB={px:?} S={} hot130(tight={eye_hot_px}, old={old_hot_px}); \
             combo@120uu center RGB={tight_center:?} Y={} S={} bezel RGB={tight_bezel_px:?} Y={} (loop8 bezel Y={}) \
             px(Y>180/200/220)=({tight_y180_px}/{tight_y200_px}/{tight_y220_px}, loop8 Y>180={loop8_y180_px}); \
             combo@75uu(1280x720-scale) center RGB={hd_center:?} Y={} S={} bezel RGB={hd_bezel_px:?} Y={} \
             px(Y>180/200/220)=({hd_y180_px}/{hd_y200_px}/{hd_y220_px}); \
             beacon RGB={beacon_px:?} Y={} px(Y>200)={beacon_hot_px}",
            ow_core::fmt::fmt_f(f64::from(sat), 3),
            ow_core::fmt::fmt_f(f64::from(tight_center_y), 1),
            ow_core::fmt::fmt_f(f64::from(tight_sat), 3),
            ow_core::fmt::fmt_f(f64::from(tight_bezel_y), 1),
            ow_core::fmt::fmt_f(f64::from(loop8_bezel_y), 1),
            ow_core::fmt::fmt_f(f64::from(hd_center_y), 1),
            ow_core::fmt::fmt_f(f64::from(hd_sat), 3),
            ow_core::fmt::fmt_f(f64::from(hd_bezel_y), 1),
            ow_core::fmt::fmt_f(f64::from(beacon_y), 1),
        );
        assert!(
            sat >= 0.55 && px[2] > px[0] + 60 && px[1] > px[0] + 40,
            "Claptrap eye flare must keep rich cyan saturation (S >= 0.55), got RGB={px:?} S={sat}"
        );
        assert!(
            tight_bezel_y < 115.0 && hd_bezel_y < 115.0 && tight_bezel_y + 60.0 < loop8_bezel_y,
            "outer eye lens bezel must stay dark (Y < 115) vs Loop 8 uniform bright disc: tight={tight_bezel_y} hd={hd_bezel_y} loop8={loop8_bezel_y}"
        );
        assert!(
            tight_sat >= 0.55
                && hd_sat >= 0.55
                && tight_center[2] > tight_center[0] + 80
                && tight_center_y >= 180.0,
            "centered Claptrap iris core must glow crisp saturated cyan (S >= 0.55, Y >= 180), got 120uu RGB={tight_center:?} Y={tight_center_y} S={tight_sat}, 75uu RGB={hd_center:?} S={hd_sat}"
        );
        assert!(
            tight_y180_px > 0 && tight_y180_px * 4 <= loop8_y180_px && tight_y220_px <= 4,
            "pinpoint iris must occupy a tiny central fraction of Loop 8's uniform bright disc without Y>220 blowout: tight(180/200/220)=({tight_y180_px}/{tight_y200_px}/{tight_y220_px}) vs loop8_180={loop8_y180_px}"
        );
        assert!(
            (12..=45).contains(&hd_y200_px) && hd_y220_px <= 4,
            "at 1280x720-equivalent scale, pinpoint iris Y>200 must stay ~12-45 px with Y>220 near 0: got 180/200/220=({hd_y180_px}/{hd_y200_px}/{hd_y220_px})"
        );
        assert!(
            beacon_y >= 200.0 && beacon_hot_px >= 60,
            "Claptrap antenna beacon must stay bright and untouched: RGB={beacon_px:?} Y={beacon_y} hot200={beacon_hot_px}"
        );
        assert!(errors.lock().unwrap().is_empty());
    }

    /// Builds a pure synthetic 1-bone UE3 package containing one `SkeletalMesh` export
    /// (`Skel_ClapTrap`), one inline 2x2 `PF_A8R8G8B8` `Texture2D`, and one
    /// `MaterialInstanceConstant`, then decodes it via `load_story_actor_from_package`
    /// (AGENTS.md rule 9: 100% invented values, zero game files).
    fn synthetic_story_actor_asset(
        archetype: StoryActorArchetype,
        mesh_leaf_name: &str,
        mat_leaf_name: &str,
        min_z: f32,
        max_z: f32,
    ) -> LoadedStoryActorAsset {
        let mut pb = PackageBuilder::new_empty();
        pb.names(["None"]);
        let skel_cls = pb.add_import("Engine", "Class", 0, "SkeletalMesh");
        let tex_cls = pb.add_import("Engine", "Class", 0, "Texture2D");
        let mic_cls = pb.add_import("Engine", "Class", 0, "MaterialInstanceConstant");

        // 1. Inline 2x2 PF_A8R8G8B8 texture (bright synthetic yellow: R=240, G=190, B=30, A=255 -> BGRA).
        let mut tex_payload = vec![0u8; 4];
        tex_payload.extend(pb.enum_tag("Format", "EPixelFormat", "PF_A8R8G8B8"));
        tex_payload.extend(pb.none());
        tex_payload.extend([0u8; 16]);
        tex_payload.extend(1i32.to_le_bytes());
        tex_payload.extend(words(&[0, 16, 16, 0]));
        for _ in 0..4 {
            tex_payload.extend([30u8, 190, 240, 255]);
        }
        tex_payload.extend(words(&[2, 2]));
        let tex_exp = pb.add_export(tex_cls, "SynthActor_Dif", tex_payload);

        // 2. MaterialInstanceConstant referencing `tex_exp` via `p_Diffuse`.
        let mut param_struct = Vec::new();
        param_struct.extend(pb.name_tag("ParameterName", "p_Diffuse"));
        param_struct.extend(pb.object_tag("ParameterValue", tex_exp));
        param_struct.extend(pb.none());
        let mut mic_payload = vec![0u8; 4];
        mic_payload.extend(pb.array_tag("TextureParameterValues", 1, &param_struct));
        mic_payload.extend(pb.none());
        let mic_exp = pb.add_export(mic_cls, mat_leaf_name, mic_payload);

        // 3. Synthetic 1-bone SkeletalMesh with 1 LOD, 1 section, 1 triangle (3 vertices).
        let mut payload = words(&[0]);
        let none = pb.none();
        payload.extend(pb.array_tag("LODInfo", 1, &none));
        payload.extend(pb.none());
        // Bounds: origin, box extent, radius.
        for f in [0.0f32, 0.0, (min_z + max_z) * 0.5, 25.0, 25.0, (max_z - min_z) * 0.5, 60.0] {
            payload.extend(f.to_le_bytes());
        }
        // 1 material slot pointing to `mic_exp`.
        payload.extend(words(&[1]));
        payload.extend(mic_exp.to_le_bytes());
        payload.extend(vec![0u8; 24]);
        // 1 bone: Root (children=0, parent=0).
        payload.extend(words(&[1]));
        let root_name = pb.name("SynthRoot");
        payload.extend(root_name.to_le_bytes());
        payload.extend(0i32.to_le_bytes());
        payload.extend(words(&[0]));
        for v in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0] {
            payload.extend(v.to_le_bytes());
        }
        payload.extend(0i32.to_le_bytes()); // child count
        payload.extend(0i32.to_le_bytes()); // parent index
        payload.extend(words(&[u32::MAX]));
        payload.extend(1i32.to_le_bytes()); // skeletal depth
        payload.extend(1i32.to_le_bytes()); // 1 LOD

        // Probe payload offset so bulk block records its exact absolute position.
        let base = {
            let mut probe = pb.clone();
            probe.add_export(skel_cls, mesh_leaf_name, payload.clone());
            let probe_pkg =
                Package::from_decoded(Default::default(), "synth_probe".into(), probe.build())
                    .unwrap();
            probe_pkg.object(3).unwrap().offset as usize
        };

        let lod_at = base + payload.len();
        let mut lod = Vec::new();
        // 1 section: material=0, chunk=0, first_index=0, triangles=1, extra byte=0
        lod.extend(words(&[1]));
        lod.extend([0u8, 0, 0, 0]);
        lod.extend(words(&[0, 1]));
        lod.push(0);
        // Index buffer: 1 triangle (3 u16 indices: 0, 1, 2).
        lod.extend(words(&[1]));
        lod.push(2);
        lod.extend(words(&[2, 3]));
        for i in [0u16, 1, 2] {
            lod.extend(i.to_le_bytes());
        }
        // Active bones: 1 bone (index 0).
        lod.extend(words(&[1]));
        lod.extend(0u16.to_le_bytes());
        // 1 chunk: base_vert=0, rigid_count=0, soft_count=0, bone_map=[0], num_rigid=3, num_soft=0, max_inf=1
        lod.extend(words(&[1, 0, 0, 0, 1]));
        lod.extend(0u16.to_le_bytes());
        lod.extend(words(&[3, 0, 1]));
        // Unknown word, vertex_count=3, required_bones=[0].
        lod.extend(words(&[0, 3, 1]));
        lod.push(0);
        // Bulk block pointing to its own position.
        lod.extend(words(&[0, 0, 0]));
        let here = (lod_at + lod.len() + 4) as u32;
        lod.extend(words(&[here]));
        // Vertex buffer: 1 UV set, full precision, 3 vertices (stride 32 bytes each).
        lod.extend(words(&[1, 1, 0, 1]));
        for f in [1.0f32, 1.0, 1.0, 0.0, 0.0, 0.0] {
            lod.extend(f.to_le_bytes());
        }
        lod.extend(words(&[32, 3]));
        let verts: [([f32; 3], u16, u16); 3] = [
            ([-20.0, 0.0, min_z], 0x0000, 0x0000),
            ([20.0, 0.0, min_z], 0x3C00, 0x0000),
            ([0.0, 0.0, max_z], 0x3800, 0x3C00),
        ];
        for (pos, u_half, v_half) in verts {
            lod.extend([255u8, 128, 128, 128, 128, 128, 255, 255]);
            lod.extend([0u8, 0, 0, 0]);
            lod.extend([255u8, 0, 0, 0]);
            for c in pos {
                lod.extend(c.to_le_bytes());
            }
            lod.extend(u_half.to_le_bytes());
            lod.extend(v_half.to_le_bytes());
        }
        lod.extend(0i32.to_le_bytes()); // LOD 0 trailing count
        payload.extend(lod);

        // Bone name map + trailer.
        payload.extend(words(&[1]));
        payload.extend(root_name.to_le_bytes());
        payload.extend(0i32.to_le_bytes());
        payload.extend(0i32.to_le_bytes());
        payload.extend(words(&[0, 0, 0, 1, 0, 4]));
        for _ in 0..4 {
            payload.extend(1.0f32.to_le_bytes());
        }

        pb.add_export(skel_cls, mesh_leaf_name, payload);
        let pkg = Package::from_decoded(Default::default(), "SynthStory.upk".into(), pb.build())
            .expect("synthetic story package");
        load_story_actor_from_package(&pkg, None, archetype)
            .expect("synthetic story actor must decode")
    }

    fn headless_device() -> Option<(wgpu::Device, wgpu::Queue, Arc<Mutex<Vec<String>>>)> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = crate::executor::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            },
        ))
        .ok()
        .or_else(|| {
            crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        })?;
        let (device, queue) = crate::executor::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor::default(),
        ))
        .ok()?;
        let errors = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));
        Some((device, queue, errors))
    }

    #[test]
    fn story_archetypes_for_map_covers_campaign_maps_case_insensitively() {
        let glacial = story_archetypes_for_map("Glacial_P");
        assert_eq!(
            glacial,
            &[
                StoryActorArchetype::Claptrap,
                StoryActorArchetype::BullymongMonglet,
                StoryActorArchetype::BullymongAdult,
                StoryActorArchetype::BossKnuckleDragger,
            ]
        );
        assert_eq!(story_archetypes_for_map("GlacialIntro_P"), glacial);
        assert_eq!(story_archetypes_for_map("GLACIAL"), glacial);
        assert_eq!(story_archetypes_for_map("  glacial_p.upk "), glacial);

        let shelf = story_archetypes_for_map("SouthernShelf_P");
        assert_eq!(
            shelf,
            &[
                StoryActorArchetype::Claptrap,
                StoryActorArchetype::SirHammerlock,
                StoryActorArchetype::BullymongMonglet,
                StoryActorArchetype::BullymongAdult,
                StoryActorArchetype::BanditPsycho,
                StoryActorArchetype::BanditMarauder,
                StoryActorArchetype::BossBoom,
                StoryActorArchetype::BossBewm,
                StoryActorArchetype::BossCaptainFlynt,
            ]
        );
        assert_eq!(story_archetypes_for_map("southernshelf"), shelf);

        let ice = story_archetypes_for_map("Ice_P");
        assert_eq!(
            ice,
            &[
                StoryActorArchetype::SkagPup,
                StoryActorArchetype::BullymongAdult,
                StoryActorArchetype::BanditPsycho,
                StoryActorArchetype::BanditMarauder,
            ]
        );
        assert_eq!(story_archetypes_for_map("ThreeHornsDivide"), ice);
        assert_eq!(story_archetypes_for_map("threehornsdivide"), ice);

        let sanctuary = story_archetypes_for_map("Sanctuary_P");
        assert_eq!(
            sanctuary,
            &[
                StoryActorArchetype::Claptrap,
                StoryActorArchetype::SirHammerlock,
                StoryActorArchetype::Marcus,
                StoryActorArchetype::Scooter,
                StoryActorArchetype::Moxxi,
                StoryActorArchetype::Roland,
                StoryActorArchetype::Lilith,
                StoryActorArchetype::DrZed,
                StoryActorArchetype::Tannis,
                StoryActorArchetype::CrazyEarl,
                StoryActorArchetype::TargetDummy,
                StoryActorArchetype::CitizenMale,
                StoryActorArchetype::CitizenFemale,
                StoryActorArchetype::ResistanceFighter,
            ]
        );
        assert_eq!(story_archetypes_for_map("SanctuaryAir_P"), sanctuary);
        assert_eq!(story_archetypes_for_map("SANCTUARY"), sanctuary);

        assert!(story_archetypes_for_map("Menumap").is_empty());
        assert!(story_archetypes_for_map("UnknownZone_P").is_empty());
        assert!(story_archetypes_for_map("").is_empty());
    }

    #[test]
    fn story_actor_world_matrix_grounds_feet_rotates_yaw_scales_and_rejects_bad_inputs() {
        // Exact ground-flush Z placement: local lowest vertex z = -12.0 with scale = 1.5
        // placed at feet_z = 250.0 -> mesh origin Z = 250.0 - (-12.0 * 1.5) = 268.0,
        // and applying the matrix to [0, 0, -12.0, 1] lands flush on z = 250.0.
        let m = story_actor_world_matrix([100.0, -50.0, 250.0], 0.0, 1.5, -12.0)
            .expect("valid world matrix");
        let foot = m.apply([0.0, 0.0, -12.0, 1.0]);
        assert!((foot[0] - 100.0).abs() < 1e-4);
        assert!((foot[1] - (-50.0)).abs() < 1e-4);
        assert!((foot[2] - 250.0).abs() < 1e-4);
        let head = m.apply([0.0, 0.0, 88.0, 1.0]);
        assert!((head[2] - (250.0 + 100.0 * 1.5)).abs() < 1e-3);

        // Positive ground_offset_z_uu (e.g. mesh feet at +10.0) shifts origin down to feet_z - 10*s.
        let m_pos = story_actor_world_matrix([0.0, 0.0, 100.0], 0.0, 0.5, 10.0).unwrap();
        assert!((m_pos.cols[3][2] - 95.0).abs() < 1e-4);
        let foot_pos = m_pos.apply([0.0, 0.0, 10.0, 1.0]);
        assert!((foot_pos[2] - 100.0).abs() < 1e-4);

        // Yaw = +pi/2 rotates local +X forward to world +Y, keeping +Z upright.
        let half_pi = std::f32::consts::FRAC_PI_2;
        let m_yaw = story_actor_world_matrix([10.0, 20.0, 30.0], half_pi, 2.0, 0.0).unwrap();
        let fwd = m_yaw.apply([1.0, 0.0, 0.0, 0.0]);
        assert!(fwd[0].abs() < 1e-4);
        assert!((fwd[1] - 2.0).abs() < 1e-4);
        assert!(fwd[2].abs() < 1e-4);
        let up = m_yaw.apply([0.0, 0.0, 1.0, 0.0]);
        assert!(up[0].abs() < 1e-4);
        assert!(up[1].abs() < 1e-4);
        assert!((up[2] - 2.0).abs() < 1e-4);

        // Non-finite inputs and non-positive scales are rejected cleanly.
        assert!(story_actor_world_matrix([f32::NAN, 0.0, 0.0], 0.0, 1.0, 0.0).is_none());
        assert!(story_actor_world_matrix([0.0, f32::INFINITY, 0.0], 0.0, 1.0, 0.0).is_none());
        assert!(story_actor_world_matrix([0.0, 0.0, 0.0], f32::NAN, 1.0, 0.0).is_none());
        assert!(story_actor_world_matrix([0.0, 0.0, 0.0], 0.0, 0.0, 0.0).is_none());
        assert!(story_actor_world_matrix([0.0, 0.0, 0.0], 0.0, -1.0, 0.0).is_none());
        assert!(story_actor_world_matrix([0.0, 0.0, 0.0], 0.0, f32::INFINITY, 0.0).is_none());
        assert!(story_actor_world_matrix([0.0, 0.0, 0.0], 0.0, 1.0, f32::NAN).is_none());
    }

    #[test]
    fn clip_fallback_selection_and_playback_wrap_sanitize_time() {
        let mk_clip = |name: &str| {
            BoundClip::new(
                name,
                30.0,
                2,
                vec![Some(vec![BoneTransform::IDENTITY, BoneTransform::IDENTITY])],
            )
        };

        // 1. Exact role match, then fallback to Idle.
        let mut clips = DetMap::new();
        clips.insert(StoryAnimRole::Idle, mk_clip("Idle"));
        clips.insert(StoryAnimRole::Attack, mk_clip("Attack_Melee"));
        assert_eq!(
            select_story_clip(&clips, StoryAnimRole::Attack).map(|c| c.name.as_str()),
            Some("Attack_Melee")
        );
        assert_eq!(
            select_story_clip(&clips, StoryAnimRole::Talk).map(|c| c.name.as_str()),
            Some("Idle")
        );

        // 2. When Idle is missing too, falls back to first available clip in canonical role order.
        let mut no_idle = DetMap::new();
        no_idle.insert(StoryAnimRole::Move, mk_clip("Run_F"));
        no_idle.insert(StoryAnimRole::Death, mk_clip("Death_Var1"));
        assert_eq!(
            select_story_clip(&no_idle, StoryAnimRole::Talk).map(|c| c.name.as_str()),
            Some("Run_F")
        );
        assert_eq!(
            select_story_clip(&no_idle, StoryAnimRole::Death).map(|c| c.name.as_str()),
            Some("Death_Var1")
        );

        // 3. Empty map returns None (caller uses bind pose).
        let empty: DetMap<StoryAnimRole, BoundClip> = DetMap::new();
        assert!(select_story_clip(&empty, StoryAnimRole::Idle).is_none());

        // 4. Death clamps; Idle/Move/Attack/Talk loop; non-finite and negative times sanitize to 0.0.
        assert_eq!(
            story_anim_playback(StoryAnimRole::Death, 2.25),
            (2.25, Wrap::Clamp)
        );
        for role in [
            StoryAnimRole::Idle,
            StoryAnimRole::Move,
            StoryAnimRole::Attack,
            StoryAnimRole::Talk,
        ] {
            assert_eq!(story_anim_playback(role, 1.5), (1.5, Wrap::Loop));
        }
        assert_eq!(
            story_anim_playback(StoryAnimRole::Idle, f32::NAN),
            (0.0, Wrap::Loop)
        );
        assert_eq!(
            story_anim_playback(StoryAnimRole::Death, f32::INFINITY),
            (0.0, Wrap::Clamp)
        );
        assert_eq!(
            story_anim_playback(StoryAnimRole::Move, -3.0),
            (0.0, Wrap::Loop)
        );
    }

    #[test]
    fn rgba_to_gpu_texture_downsamples_large_images_and_rejects_bad_lengths() {
        // 4x4 RGBA -> capped at 2x2 produces mip chain [2x2, 1x1].
        let mut rgba = Vec::with_capacity(4 * 4 * 4);
        for _ in 0..16 {
            rgba.extend_from_slice(&[200, 100, 50, 255]);
        }
        let gpu_tex = rgba_to_gpu_texture("SynthTest", 4, 4, &rgba, 2).expect("valid gpu tex");
        let asset = gpu_tex.to_rgba().expect("rgba asset");
        assert_eq!(asset.mips.len(), 2);
        assert_eq!((asset.mips[0].width, asset.mips[0].height), (2, 2));
        assert_eq!((asset.mips[1].width, asset.mips[1].height), (1, 1));
        assert_eq!(&asset.mips[0].rgba[0..4], &[200, 100, 50, 255]);
        assert_eq!(&asset.mips[1].rgba[0..4], &[200, 100, 50, 255]);

        // Bad dimensions or mismatched byte lengths return None cleanly.
        assert!(rgba_to_gpu_texture("Zero", 0, 4, &[], 512).is_none());
        assert!(rgba_to_gpu_texture("BadLen", 2, 2, &[0u8; 12], 512).is_none());
        assert!(rgba_to_gpu_texture("ZeroCap", 2, 2, &[0u8; 16], 0).is_none());
    }

    #[test]
    fn ingest_loaded_cast_and_background_loader_work_with_synthetic_assets() {
        let mut layer = StoryActorLayer::new();
        assert_eq!(layer.loaded_archetype_count(), 0);
        assert!(!layer.has_ready_draws());
        assert!(!layer.is_loading());

        let claptrap = synthetic_story_actor_asset(
            StoryActorArchetype::Claptrap,
            "Skel_ClapTrap",
            "Mati_ClapTrapBody",
            -10.0,
            90.0,
        );
        assert!(claptrap.diffuse_rgba.is_some());
        assert!((claptrap.ground_offset_z_uu - (-10.0)).abs() < 1e-4);

        let mut cast = DetMap::new();
        cast.insert(StoryActorArchetype::Claptrap, claptrap);
        layer.ingest_loaded_cast(cast);

        assert_eq!(layer.loaded_archetype_count(), 1);
        assert!(layer.has_archetype(StoryActorArchetype::Claptrap));
        assert!(!layer.has_archetype(StoryActorArchetype::Marcus));
        let tmpl = layer
            .templates
            .get(&StoryActorArchetype::Claptrap)
            .expect("ingested template");
        assert!(tmpl.diffuse.is_some(), "diffuse converted to GpuTexture");
        assert!((tmpl.ground_offset_z_uu - (-10.0)).abs() < 1e-4);
        assert_eq!(tmpl.shadow_bounds.half_xy, [20.0, 0.0]);
        assert_eq!(tmpl.shadow_bounds.height, 100.0);

        // Invalid/empty template (0 bones) is skipped cleanly without panicking.
        let empty_mesh = SkeletalMesh::new(Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        assert!(
            StoryActorTemplate::from_parts(
                StoryActorArchetype::Marcus,
                empty_mesh,
                None,
                Vec::new(),
                DetMap::new(),
                0.0,
            )
            .is_none()
        );

        // Background loader on a missing directory finishes cleanly with an empty map.
        let missing = std::env::temp_dir().join(format!(
            "ow-story-c2-missing-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&missing);
        let mut handle = spawn_story_cast_loader(
            missing,
            "Glacial_P".to_owned(),
            vec![StoryActorArchetype::Claptrap],
        );
        let mut received = None;
        for _ in 0..200 {
            if let Some(res) = handle.try_take() {
                received = Some(res);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(received.expect("background loader responded").is_empty());
        assert!(!handle.is_pending());
        assert!(handle.try_take().is_none());
    }

    #[test]
    fn multi_material_template_binds_distinct_slot_textures_and_falls_back_cleanly() {
        let bone = Bone::new("SynthRoot", None, BoneTransform::IDENTITY);
        let inf = vec![Influence::new(0, 1.0)];
        let mesh = SkeletalMesh::new(
            vec![bone],
            vec![
                SkinVertex::new([-10.0, 0.0, 0.0], [0.0, 0.0], 0, inf.clone()),
                SkinVertex::new([10.0, 0.0, 0.0], [1.0, 0.0], 1, inf.clone()),
                SkinVertex::new([0.0, 0.0, 40.0], [0.5, 1.0], 2, inf.clone()),
                SkinVertex::new([-6.0, 0.0, 40.0], [0.0, 0.0], 3, inf.clone()),
                SkinVertex::new([6.0, 0.0, 40.0], [1.0, 0.0], 4, inf.clone()),
                SkinVertex::new([0.0, 0.0, 60.0], [0.5, 1.0], 5, inf),
            ],
            vec![0, 1, 2, 3, 4, 5],
            vec![
                SkinSection::new(0, 0, 1),
                SkinSection::new(1, 3, 1),
                SkinSection::new(2, 3, 1),
            ],
            vec![
                "Synth.Body".to_string(),
                "Synth.Head".to_string(),
                "Synth.MissingAcc".to_string(),
            ],
        );

        let solid_2x2 = |rgba: [u8; 4]| -> (u32, u32, Vec<u8>) {
            let mut buf = Vec::with_capacity(16);
            for _ in 0..4 {
                buf.extend_from_slice(&rgba);
            }
            (2, 2, buf)
        };
        let body_rgba = solid_2x2([40, 110, 210, 255]);
        let head_rgba = solid_2x2([235, 185, 145, 255]);

        let tmpl = StoryActorTemplate::from_parts(
            StoryActorArchetype::Scooter,
            mesh,
            Some(body_rgba.clone()),
            vec![Some(body_rgba), Some(head_rgba), None],
            DetMap::new(),
            0.0,
        )
        .expect("valid 3-slot multi-material template");

        assert_eq!(tmpl.material_diffuses.len(), 3);
        assert!(tmpl.material_diffuses[0].is_some());
        assert!(tmpl.material_diffuses[1].is_some());
        assert!(tmpl.material_diffuses[2].is_none());

        let specs = tmpl.material_specs();
        assert_eq!(specs.len(), 3);

        let px0 = specs[0]
            .gpu_diffuse
            .clone()
            .expect("slot 0 diffuse")
            .to_rgba()
            .expect("slot 0 rgba")
            .mips[0]
            .rgba[0..4]
            .to_vec();
        let px1 = specs[1]
            .gpu_diffuse
            .clone()
            .expect("slot 1 diffuse")
            .to_rgba()
            .expect("slot 1 rgba")
            .mips[0]
            .rgba[0..4]
            .to_vec();
        let px2 = specs[2]
            .gpu_diffuse
            .clone()
            .expect("slot 2 falls back to primary diffuse")
            .to_rgba()
            .expect("slot 2 rgba")
            .mips[0]
            .rgba[0..4]
            .to_vec();

        assert_eq!(px0, vec![40, 110, 210, 255], "slot 0 gets body texture");
        assert_eq!(px1, vec![235, 185, 145, 255], "slot 1 gets distinct head texture");
        assert_eq!(px2, vec![40, 110, 210, 255], "None slot 2 falls back cleanly to primary diffuse");
        assert_ne!(px0, px1, "body and head material slots must carry distinct textures");
    }

    #[test]
    fn story_actor_draw_instance_defaults_and_emissive_lighting_tint() {
        let inst = StoryActorDrawInstance::new(
            "claptrap_glacial",
            StoryActorArchetype::Claptrap,
            [10.0, 20.0, 30.0],
            0.5,
        );
        assert_eq!(inst.id, "claptrap_glacial");
        assert_eq!(inst.scale_mul, 1.0);
        assert_eq!(inst.anim_role, StoryAnimRole::Idle);
        assert_eq!(inst.anim_time_sec, 0.0);
        assert!(inst.visible);
        assert_eq!(inst.emissive_tint, [0.0, 0.0, 0.0]);

        let base = Lighting::viewer();
        assert_eq!(apply_emissive_tint_to_lighting(&base, [0.0; 3]), base);
        let flashed = apply_emissive_tint_to_lighting(&base, [0.5, 0.0, f32::NAN]);
        assert!(flashed.sky_upper[0] > base.sky_upper[0]);
        assert_eq!(flashed.sky_upper[1], base.sky_upper[1]);
        assert_eq!(flashed.sky_upper[2], base.sky_upper[2]);
    }

    #[test]
    fn gpu_prepare_draw_and_instance_cap_smoke_test() {
        let Some((device, queue, errors)) = headless_device() else {
            return;
        };

        let mut layer = StoryActorLayer::new();
        let claptrap = synthetic_story_actor_asset(
            StoryActorArchetype::Claptrap,
            "Skel_ClapTrap",
            "Mati_ClapTrapBody",
            0.0,
            100.0,
        );
        let psycho = synthetic_story_actor_asset(
            StoryActorArchetype::BanditPsycho,
            "Skel_BanditPsycho",
            "Mati_PsychoStandard",
            0.0,
            160.0,
        );
        let marauder = synthetic_story_actor_asset(
            StoryActorArchetype::BanditMarauder,
            "Skel_BanditMarauder",
            "Mati_BanditMarauder",
            0.0,
            170.0,
        );
        let mut cast = DetMap::new();
        cast.insert(StoryActorArchetype::Claptrap, claptrap);
        cast.insert(StoryActorArchetype::BanditPsycho, psycho);
        cast.insert(StoryActorArchetype::BanditMarauder, marauder);
        layer.ingest_loaded_cast(cast);
        assert_eq!(layer.loaded_archetype_count(), 3);

        // Attach a synthetic looping Move clip to Claptrap to exercise animated sampling on GPU.
        if let Some(tmpl) = layer.templates.get_mut(&StoryActorArchetype::Claptrap) {
            tmpl.clips.insert(
                StoryAnimRole::Move,
                BoundClip::new(
                    "Run_F",
                    30.0,
                    2,
                    vec![Some(vec![
                        BoneTransform::IDENTITY,
                        BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 5.0]),
                    ])],
                ),
            );
        }

        // Build 90 instances across 3 archetypes (30 each) plus 1 hidden + 1 bad NaN position:
        // total drawn must clamp cleanly to MAX_STORY_ACTOR_INSTANCES (64), and per-archetype
        // slots must stay <= MAX_SLOTS_PER_ARCHETYPE (36).
        let mut instances = Vec::new();
        let mut hidden = StoryActorDrawInstance::new(
            "hidden_0",
            StoryActorArchetype::Claptrap,
            [200.0, 0.0, 0.0],
            0.0,
        );
        hidden.visible = false;
        instances.push(hidden);

        instances.push(StoryActorDrawInstance::new(
            "nan_0",
            StoryActorArchetype::Claptrap,
            [f32::NAN, 0.0, 0.0],
            0.0,
        ));

        for i in 0..30 {
            let mut c = StoryActorDrawInstance::new(
                format!("clap_{i}"),
                StoryActorArchetype::Claptrap,
                [250.0, (i as f32 - 15.0) * 40.0, 0.0],
                0.25,
            );
            c.anim_role = StoryAnimRole::Move;
            c.anim_time_sec = i as f32 * 0.1;
            if i == 0 {
                c.emissive_tint = [0.6, 0.15, 0.15];
            }
            instances.push(c);
        }
        for i in 0..30 {
            instances.push(StoryActorDrawInstance::new(
                format!("psycho_{i}"),
                StoryActorArchetype::BanditPsycho,
                [320.0, (i as f32 - 15.0) * 40.0, 0.0],
                -0.25,
            ));
        }
        for i in 0..30 {
            instances.push(StoryActorDrawInstance::new(
                format!("marauder_{i}"),
                StoryActorArchetype::BanditMarauder,
                [380.0, (i as f32 - 15.0) * 40.0, 0.0],
                0.0,
            ));
        }

        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let color_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("story_c2_smoke_color"),
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let color_view = color_tex.create_view(&Default::default());
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("story_c2_smoke_depth"),
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&Default::default());

        let view = view_matrix([0.0, 0.0, 80.0], Rotator::default()).unwrap();
        let proj = perspective_reverse_z(70.0, 1.0, 5.0, 5000.0).unwrap();
        let vp = proj.mul(&view);
        let lighting = Lighting::viewer();

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("story_c2_smoke_enc"),
        });
        let prepared = layer.prepare(
            &device,
            &queue,
            &mut encoder,
            format,
            &vp,
            &lighting,
            &instances,
        );
        assert_eq!(prepared, MAX_STORY_ACTOR_INSTANCES);
        assert!(layer.has_ready_draws());
        for pool in layer.pools.values() {
            assert!(pool.len() <= MAX_SLOTS_PER_ARCHETYPE);
        }

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("story_c2_smoke_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            layer.draw(&mut pass);
        }
        queue.submit([encoder.finish()]);
        let _ = device.poll(wgpu::PollType::wait_indefinitely());

        // Per-archetype cap test: 44 visible instances of ONE archetype clamps to MAX_SLOTS_PER_ARCHETYPE (36).
        let single_arch_instances: Vec<StoryActorDrawInstance> = (0..44)
            .map(|i| {
                StoryActorDrawInstance::new(
                    format!("only_clap_{i}"),
                    StoryActorArchetype::Claptrap,
                    [200.0 + i as f32 * 20.0, 0.0, 0.0],
                    0.0,
                )
            })
            .collect();
        let mut encoder2 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("story_c2_per_arch_cap"),
        });
        let per_arch_prepared = layer.prepare(
            &device,
            &queue,
            &mut encoder2,
            format,
            &vp,
            &lighting,
            &single_arch_instances,
        );
        assert_eq!(per_arch_prepared, MAX_SLOTS_PER_ARCHETYPE);
        assert_eq!(
            layer.pools.get(&StoryActorArchetype::Claptrap).map(Vec::len),
            Some(MAX_SLOTS_PER_ARCHETYPE)
        );
        queue.submit([encoder2.finish()]);
        let _ = device.poll(wgpu::PollType::wait_indefinitely());

        // Verify zero uncaptured wgpu validation errors.
        let errs = errors.lock().unwrap();
        assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);

        // Sanity check that bone/skin helper imports remain clean on synthetic mesh.
        let _bone_check = Bone::new("Check", None, BoneTransform::IDENTITY);
        let _vert_check = SkinVertex::new([0.0; 3], [0.0; 2], 0, vec![Influence::new(0, 1.0)]);
        let _sec_check = SkinSection::new(0, 0, 1);
    }

    #[test]
    fn story_actor_template_aligns_inverted_non_identity_root_clip_upright() {
        // Synthetic 2-bone character with non-identity axis-conversion root `[0.5, -0.5, 0.5, -0.5]`
        // (mapping child local `-Y` to model `+Z` upright) and a clip whose track-0 rotation is
        // conjugated (`[0.5, -0.5, 0.5, +0.5]`), matching the UE3 `Skel_ClapTrap` root convention
        // mismatch (AGENTS.md rule 9: synthetic values only).
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new(
                    "SynthAxisRoot",
                    None,
                    BoneTransform::new([0.5, -0.5, 0.5, -0.5], [0.0, 0.0, 0.0]),
                ),
                Bone::new(
                    "SynthBody",
                    Some(0),
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, -60.0, 0.0]),
                ),
            ],
            vec![
                SkinVertex::new([-20.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([20.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([0.0, 0.0, 140.0], [0.5, 1.0], 2, vec![Influence::new(1, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["SynthBodyMat".to_string()],
        );
        let mut clips = DetMap::new();
        clips.insert(
            StoryAnimRole::Idle,
            BoundClip::new(
                "SynthIdle",
                30.0,
                2,
                vec![
                    // Inverted root quaternion: without alignment, `SynthBody` tips onto `+X` (Z ~ 0).
                    Some(vec![
                        BoneTransform::new([0.5, -0.5, 0.5, 0.5], [0.0, 0.0, 0.0]),
                        BoneTransform::new([0.5, -0.5, 0.5, 0.5], [0.0, 0.0, 0.0]),
                    ]),
                    Some(vec![
                        BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, -60.0, 0.0]),
                        BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, -65.0, 0.0]),
                    ]),
                ],
            ),
        );

        let tmpl = StoryActorTemplate::from_parts(
            StoryActorArchetype::Claptrap,
            mesh,
            None,
            Vec::new(),
            clips,
            0.0,
        )
        .expect("template builds cleanly");

        let palette = tmpl
            .sample_palette(StoryAnimRole::Idle, 0.0)
            .expect("idle palette samples cleanly");
        // Apply body bone's skin matrix to the top vertex `[0, 0, 140]` in engine coordinates:
        // upright alignment keeps Z at ~140 uu (instead of tipping onto X ~ 140, Z ~ 0).
        let top = palette[1].apply([0.0, 0.0, 140.0, 1.0]);
        assert!(
            (top[2] - 140.0).abs() < 1e-3,
            "aligned root must keep top vertex upright at Z=140, got {top:?}"
        );
        assert!(
            top[0].abs() < 1e-3 && top[1].abs() < 1e-3,
            "aligned root must not tip vertex onto X/Y, got {top:?}"
        );
    }

    #[test]
    #[ignore]
    fn real_install_glacial_story_actors_gpu_render_diagnostic() {
        let root = std::env::var_os("OPENWILLOW_BL2")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let cooked = ow_core::install::cooked_folder(&root)
            .ok()
            .flatten()
            .expect("BL2 CookedPCConsole must be installed for ignored real-install test");
        let cast = load_story_cast_for_map(&cooked, "Glacial_P", GLACIAL_ARCHETYPES);
        assert_eq!(
            cast.len(),
            GLACIAL_ARCHETYPES.len(),
            "all 4 Glacial_P archetypes must load"
        );

        let aabb = |pts: &[[f32; 3]]| -> ([f32; 3], [f32; 3]) {
            let mut mn = [f32::INFINITY; 3];
            let mut mx = [f32::NEG_INFINITY; 3];
            for p in pts {
                for k in 0..3 {
                    if p[k] < mn[k] {
                        mn[k] = p[k];
                    }
                    if p[k] > mx[k] {
                        mx[k] = p[k];
                    }
                }
            }
            (mn, mx)
        };

        let (device, queue, errors) = headless_device().expect("headless wgpu device");
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let shared = Arc::new(SkinnedSharedPipelines::new(&device, format));

        for &arch in GLACIAL_ARCHETYPES {
            let asset = cast
                .get(&arch)
                .unwrap_or_else(|| panic!("missing {arch:?} from Glacial_P cast"));
            let mesh = &asset.mesh.mesh;
            let skel = Skeleton::new(mesh)
                .unwrap_or_else(|e| panic!("[{arch:?}] Skeleton::new failed: {e}"));
            let clips: DetMap<StoryAnimRole, BoundClip> = asset
                .clips
                .iter()
                .map(|(r, c)| (*r, c.bound.clone()))
                .collect();
            let tmpl = StoryActorTemplate::from_full_parts(
                arch,
                mesh.clone(),
                asset.diffuse_rgba.clone(),
                asset.material_diffuses.clone(),
                asset.material_normals.clone(),
                asset.material_masks.clone(),
                asset.material_creature_colors.clone(),
                clips,
                asset.ground_offset_z_uu,
            )
            .unwrap_or_else(|| panic!("[{arch:?}] StoryActorTemplate::from_full_parts returned None"));
            tmpl.build_skinned_slot(&device, &queue, Arc::clone(&shared))
                .unwrap_or_else(|e| panic!("[{arch:?}] build_skinned_slot failed: {e}"));

            if arch == StoryActorArchetype::Claptrap {
                for (bi, bone) in mesh.bones.iter().take(6).enumerate() {
                    eprintln!(
                        "[Claptrap bone {bi}] name={} parent={:?} bind_t={:?} bind_r={:?}",
                        bone.name, bone.parent, bone.bind.translation, bone.bind.rotation
                    );
                }
                for role in [
                    StoryAnimRole::Idle,
                    StoryAnimRole::Move,
                    StoryAnimRole::Talk,
                    StoryAnimRole::Work,
                    StoryAnimRole::Wave,
                    StoryAnimRole::IntroDig,
                    StoryAnimRole::IntroSpeech,
                ] {
                    let clip = select_story_clip(&tmpl.clips, role)
                        .unwrap_or_else(|| panic!("Claptrap missing {role:?} clip"));
                    for t in [0.0f32, 1.0f32, 4.0f32, 14.0f32] {
                        let (ts, wrap) = story_anim_playback(role, t);
                        let pose = skel.sample(clip, ts, wrap).expect("sample Claptrap clip");
                        let pts = crate::anim::skin::skin(mesh, &skin_matrices(&skel, &pose))
                            .expect("skin Claptrap");
                        let (mn, mx) = aabb(&pts);
                        eprintln!(
                            "[Claptrap] {role:?} ({}) t={t}: AABB min={mn:?} max={mx:?}",
                            clip.name
                        );
                        let cx = 0.5 * (mn[0] + mx[0]);
                        let cy = 0.5 * (mn[1] + mx[1]);
                        assert!(
                            mn[2] >= -5.0 && mx[2] >= 140.0,
                            "Claptrap {role:?} t={t} must stand upright on ground (Z in ~0..156), got Z={}..{}",
                            mn[2],
                            mx[2]
                        );
                        assert!(
                            cx.abs() <= 60.0 && cy.abs() <= 60.0,
                            "Claptrap {role:?} t={t} must stay centered near anchor, got center=({cx}, {cy})"
                        );
                    }
                }
            }
        }

        // Verify all 4 Glacial_P archetypes prepare cleanly in one StoryActorLayer pass.
        let mut layer = StoryActorLayer::new();
        layer.ingest_loaded_cast(cast);
        assert_eq!(layer.loaded_archetype_count(), GLACIAL_ARCHETYPES.len());

        let w = 128u32;
        let h = 128u32;
        let color_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("claptrap_gpu_verify_color"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let color_view = color_tex.create_view(&Default::default());
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("claptrap_gpu_verify_depth"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&Default::default());

        let view = view_matrix([0.0, 0.0, 75.0], Rotator::default()).unwrap();
        let proj = perspective_reverse_z(70.0, 1.0, 5.0, 5000.0).unwrap();
        let vp = proj.mul(&view);
        let lighting = Lighting::viewer();

        // 1. Prepare all 4 Glacial_P archetypes together.
        let all_four = [
            StoryActorDrawInstance::new(
                "claptrap",
                StoryActorArchetype::Claptrap,
                [260.0, -55.0, 0.0],
                std::f32::consts::PI,
            ),
            StoryActorDrawInstance::new(
                "monglet",
                StoryActorArchetype::BullymongMonglet,
                [500.0, -160.0, 0.0],
                std::f32::consts::PI,
            ),
            StoryActorDrawInstance::new(
                "adult",
                StoryActorArchetype::BullymongAdult,
                [650.0, 160.0, 0.0],
                std::f32::consts::PI,
            ),
            StoryActorDrawInstance::new(
                "knuckle_dragger",
                StoryActorArchetype::BossKnuckleDragger,
                [900.0, 0.0, 0.0],
                std::f32::consts::PI,
            ),
        ];
        let mut enc_all = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("glacial_all4_enc"),
        });
        let prepared_all = layer.prepare(
            &device,
            &queue,
            &mut enc_all,
            format,
            &vp,
            &lighting,
            &all_four,
        );
        assert_eq!(prepared_all, 4, "all 4 Glacial_P archetypes must prepare");
        queue.submit([enc_all.finish()]);

        // 2. Render Claptrap alone centered at 260 uu ahead facing the camera and verify bright
        // visible pixels (yellow chassis / grey wheel) in front of the camera.
        let claptrap_only = [StoryActorDrawInstance {
            id: "claptrap_front".to_string(),
            archetype: StoryActorArchetype::Claptrap,
            feet_pos_uu: [260.0, 0.0, 0.0],
            yaw_rad: std::f32::consts::PI,
            scale_mul: 1.0,
            anim_role: StoryAnimRole::Idle,
            anim_time_sec: 0.0,
            visible: true,
            emissive_tint: [0.0, 0.0, 0.0],
            matinee_driven: false,
        }];
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("claptrap_gpu_verify_enc"),
        });
        let prepared = layer.prepare(
            &device,
            &queue,
            &mut encoder,
            format,
            &vp,
            &lighting,
            &claptrap_only,
        );
        assert_eq!(prepared, 1, "Claptrap must prepare 1 drawable");
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("claptrap_gpu_verify_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            layer.draw(&mut pass);
        }

        let bytes_per_row = w * 4;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("claptrap_gpu_verify_rb"),
            size: u64::from(bytes_per_row * h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &color_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        let (tx, rx) = mpsc::channel();
        readback.slice(..).map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = readback.slice(..).get_mapped_range().unwrap();
        let mut non_bg = 0usize;
        let mut min_x = w;
        let mut max_x = 0u32;
        let mut min_y = h;
        let mut max_y = 0u32;
        let mut r_sum = 0u64;
        let mut g_sum = 0u64;
        let mut b_sum = 0u64;
        for (idx, px) in data.chunks_exact(4).enumerate() {
            if px[0] > 4 || px[1] > 4 || px[2] > 4 {
                let x = (idx as u32) % w;
                let y = (idx as u32) / w;
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
                non_bg += 1;
                r_sum += u64::from(px[0]);
                g_sum += u64::from(px[1]);
                b_sum += u64::from(px[2]);
            }
        }
        let span_x = max_x.saturating_sub(min_x);
        let span_y = max_y.saturating_sub(min_y);
        eprintln!(
            "[Claptrap] upright GPU render: non_bg = {non_bg} / {} bbox=({min_x}..{max_x}, {min_y}..{max_y}) span=({span_x}x{span_y}) avg RGB = {:?}",
            w * h,
            if non_bg > 0 {
                (
                    r_sum / non_bg as u64,
                    g_sum / non_bg as u64,
                    b_sum / non_bg as u64,
                )
            } else {
                (0, 0, 0)
            }
        );
        drop(data);
        readback.unmap();
        let errs = errors.lock().unwrap();
        assert!(errs.is_empty(), "wgpu validation errors: {:?}", *errs);
        assert!(
            non_bg > 500,
            "upright Claptrap at 260 uu must cover substantial screen pixels, got {non_bg}"
        );
        assert!(
            span_y > span_x,
            "upright Claptrap silhouette must be taller than wide, got {span_x}x{span_y}"
        );
    }

    #[test]
    fn claptrap_eye_lens_and_antenna_beacon_get_hdr_cyan_emissive() {
        assert_eq!(
            claptrap_material_emissive("Char_ClapTrap.Materials.Mati_ClapTrapLensScripted"),
            Some(CLAPTRAP_EYE_EMISSIVE)
        );
        assert_eq!(
            claptrap_material_emissive("Char_ClapTrap.Materials.Mati_ClapTrapLensTeal"),
            Some(CLAPTRAP_EYE_EMISSIVE)
        );
        assert_eq!(
            claptrap_material_emissive("Claptrap_AntennaBeacon_Emissive"),
            Some(CLAPTRAP_ANTENNA_EMISSIVE)
        );
        assert_eq!(
            claptrap_material_emissive("Char_ClapTrap.Materials.Mati_ClapTrapBody"),
            None
        );

        // Synthetic 2-bone Claptrap mesh with Body + LensScripted slots and an Antenna_Tip bone.
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Bone_Root", None, BoneTransform::IDENTITY),
                Bone::new(
                    "Bone_Antenna_Tip",
                    Some(0),
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 95.0]),
                ),
            ],
            vec![
                SkinVertex::new([-15.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([15.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([0.0, 0.0, 60.0], [0.5, 1.0], 2, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([-4.0, 10.0, 40.0], [0.0, 0.0], 3, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([4.0, 10.0, 40.0], [1.0, 0.0], 4, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([0.0, 10.0, 48.0], [0.5, 1.0], 5, vec![Influence::new(0, 1.0)]),
            ],
            vec![0, 1, 2, 3, 4, 5],
            vec![SkinSection::new(0, 0, 1), SkinSection::new(1, 3, 1)],
            vec![
                "Char_ClapTrap.Materials.Mati_ClapTrapBody".into(),
                "Char_ClapTrap.Materials.Mati_ClapTrapLensScripted".into(),
            ],
        );
        assert_eq!(mesh.sections.len(), 2);

        let body_rgba = vec![240u8, 190, 30, 255, 240, 190, 30, 255, 240, 190, 30, 255, 240, 190, 30, 255];
        let tpl = StoryActorTemplate::from_parts(
            StoryActorArchetype::Claptrap,
            mesh,
            Some((2, 2, body_rgba.clone())),
            vec![Some((2, 2, body_rgba)), None],
            DetMap::new(),
            0.0,
        )
        .expect("Claptrap template builds cleanly");

        // Antenna beacon section was appended automatically onto slot 2.
        assert_eq!(tpl.mesh.materials.len(), 3);
        assert_eq!(tpl.mesh.sections.len(), 3);
        assert_eq!(tpl.mesh.materials[2], CLAPTRAP_ANTENNA_BEACON_MAT);

        let specs = tpl.material_specs();
        assert_eq!(specs.len(), 3);
        // Slot 0: body (no emissive, keeps yellow body diffuse).
        assert_eq!(specs[0].base.emissive_color, [0.0, 0.0, 0.0]);
        assert!(specs[0].gpu_diffuse.is_some());
        // Slot 1: eye lens (dark recessed sapphire-charcoal glass bezel; well below bloom so the
        // outer lens stays dark while the centered optical flare provides the pinpoint cyan iris,
        // never inheriting body yellow).
        assert_eq!(specs[1].base.emissive_color, CLAPTRAP_EYE_EMISSIVE);
        assert_eq!(CLAPTRAP_EYE_EMISSIVE, [0.008, 0.095, 0.155]);
        assert_eq!(specs[1].base.color_fallback, CLAPTRAP_EYE_FALLBACK_DIFFUSE);
        assert_eq!(CLAPTRAP_EYE_FALLBACK_DIFFUSE, [0.015, 0.14, 0.22]);
        assert!(
            CLAPTRAP_EYE_EMISSIVE[2] < 0.25
                && CLAPTRAP_EYE_EMISSIVE[2] > CLAPTRAP_EYE_EMISSIVE[1]
                && CLAPTRAP_EYE_EMISSIVE[1] > CLAPTRAP_EYE_EMISSIVE[0]
                && CLAPTRAP_EYE_EMISSIVE[0] <= 0.02
        );
        assert!(specs[1].gpu_diffuse.is_none());
        // Slot 2: antenna beacon (radiant HDR cyan-mint emissive well above bloom threshold, zero comic ink).
        assert_eq!(specs[2].base.emissive_color, CLAPTRAP_ANTENNA_EMISSIVE);
        assert_eq!(CLAPTRAP_ANTENNA_BEACON_EMISSIVE, [0.55, 5.4, 5.0]);
        assert_eq!(CLAPTRAP_ANTENNA_EMISSIVE, CLAPTRAP_ANTENNA_BEACON_EMISSIVE);
        assert!(CLAPTRAP_ANTENNA_BEACON_EMISSIVE[1] > 4.0 && CLAPTRAP_ANTENNA_BEACON_EMISSIVE[2] > 4.0);
        assert_eq!(specs[2].ink_strength, 0.0);

        // Verify boosted 4.4 uu octahedron radius around bone tip (`pose.bone_position(tip_bone)` fallback:
        // no vertices in the synthetic mesh were weighted to Bone_Antenna_Tip, so it used bind-pose Z=95.0).
        let beacon_verts = &tpl.mesh.vertices[tpl.mesh.vertices.len() - 6..];
        let max_z = beacon_verts
            .iter()
            .map(|v| v.position[2])
            .fold(f32::NEG_INFINITY, f32::max);
        let min_z = beacon_verts
            .iter()
            .map(|v| v.position[2])
            .fold(f32::INFINITY, f32::min);
        assert!(
            ((max_z - min_z) * 0.5 - CLAPTRAP_ANTENNA_BEACON_RADIUS_UU).abs() < 1e-4,
            "antenna beacon octahedron radius must be {}, got {}",
            CLAPTRAP_ANTENNA_BEACON_RADIUS_UU,
            (max_z - min_z) * 0.5
        );
        assert!(
            ((max_z + min_z) * 0.5 - 96.5).abs() < 1e-4,
            "fallback tip center must be at bone_position(tip_bone).z + 1.5 = 96.5, got {}",
            (max_z + min_z) * 0.5
        );

        // Verify eye anchor clears a synthetic convex dome lens apex along its outward -X normal
        // so reverse-Z Greater depth testing never occludes the pinpoint iris flare.
        let inf0 = vec![Influence::new(0, 1.0)];
        let dome_lens = SkeletalMesh::new(
            vec![Bone::new("Bone_Root", None, BoneTransform::IDENTITY)],
            vec![
                SkinVertex::new([0.0, -4.0, -4.0], [0.0, 1.0], 0, inf0.clone()),
                SkinVertex::new([0.0, 4.0, -4.0], [1.0, 1.0], 1, inf0.clone()),
                SkinVertex::new([0.0, 4.0, 4.0], [1.0, 0.0], 2, inf0.clone()),
                SkinVertex::new([0.0, -4.0, 4.0], [0.0, 0.0], 3, inf0.clone()),
                // Convex apex protruding 1.5 uu toward -X in front of the perimeter ring.
                SkinVertex::new([-1.5, 0.0, 0.0], [0.5, 0.5], 4, inf0),
            ],
            vec![0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 4],
            vec![SkinSection::new(0, 0, 4)],
            vec!["Mati_ClapTrapLensScripted".into()],
        );
        let (dome_bone, dome_anchor) =
            locate_claptrap_eye_anchor(&dome_lens).expect("convex dome eye anchor");
        assert_eq!(dome_bone, 0);
        assert!(
            dome_anchor[0] < -2.0 && dome_anchor[1].abs() < 1e-4 && dome_anchor[2].abs() < 1e-4,
            "convex dome eye anchor must clear the -1.5 uu apex along outward -X normal, got {dome_anchor:?}"
        );

        // Sectionless mesh guard must stay intact and return false cleanly.
        let mut sectionless = SkeletalMesh::new(
            vec![
                Bone::new("Bone_Root", None, BoneTransform::IDENTITY),
                Bone::new("Bone_Antenna_Tip", Some(0), BoneTransform::IDENTITY),
            ],
            vec![SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(1, 1.0)])],
            vec![],
            vec![],
            vec!["Char_ClapTrap.Materials.Mati_ClapTrapBody".into()],
        );
        assert!(!append_claptrap_antenna_beacon(&mut sectionless));
        assert_eq!(sectionless.sections.len(), 0);
    }

    #[test]
    fn select_story_clip_supports_work_and_wave_with_clean_fallbacks() {
        let make_clip = |name: &str| {
            BoundClip::new(
                name,
                30.0,
                10,
                vec![Some(vec![BoneTransform::IDENTITY, BoneTransform::IDENTITY])],
            )
        };
        let mut clips = DetMap::new();
        clips.insert(StoryAnimRole::Idle, make_clip("Idle"));
        clips.insert(StoryAnimRole::Talk, make_clip("Talk_Loop"));
        clips.insert(StoryAnimRole::Work, make_clip("perch_rummagebody_loop"));
        clips.insert(StoryAnimRole::Wave, make_clip("Wave_var1"));

        assert_eq!(
            select_story_clip(&clips, StoryAnimRole::Work).unwrap().name,
            "perch_rummagebody_loop"
        );
        assert_eq!(
            select_story_clip(&clips, StoryAnimRole::Wave).unwrap().name,
            "Wave_var1"
        );
        assert_eq!(story_anim_playback(StoryAnimRole::Work, 1.5), (1.5, Wrap::Loop));
        assert_eq!(story_anim_playback(StoryAnimRole::Wave, 0.75), (0.75, Wrap::Loop));

        // When Work/Wave are absent on another NPC, fall back cleanly to Talk -> Idle.
        let mut fallback_only = DetMap::new();
        fallback_only.insert(StoryAnimRole::Idle, make_clip("Idle"));
        fallback_only.insert(StoryAnimRole::Talk, make_clip("Talk_Loop"));
        assert_eq!(
            select_story_clip(&fallback_only, StoryAnimRole::Work).unwrap().name,
            "Talk_Loop"
        );
        assert_eq!(
            select_story_clip(&fallback_only, StoryAnimRole::Wave).unwrap().name,
            "Talk_Loop"
        );
        // Blind roles fall back explicitly to Idle / Move before canonical ALL order.
        let mut blind_fallback = DetMap::new();
        blind_fallback.insert(StoryAnimRole::Idle, make_clip("Idle"));
        blind_fallback.insert(StoryAnimRole::Move, make_clip("Move_F"));
        blind_fallback.insert(StoryAnimRole::Talk, make_clip("Talk_Loop"));
        assert_eq!(
            select_story_clip(&blind_fallback, StoryAnimRole::BlindIdle).unwrap().name,
            "Idle"
        );
        assert_eq!(
            select_story_clip(&blind_fallback, StoryAnimRole::BlindMove).unwrap().name,
            "Move_F"
        );
    }

    #[test]
    fn creature_material_specs_bind_normal_masks_three_zone_palette_and_opaque_calibration() {
        assert!((STORY_ACTOR_INK_STRENGTH - 0.04).abs() < 1e-6);
        assert!((STORY_ACTOR_RIM_STRENGTH - 0.40).abs() < 1e-6);

        let mesh = SkeletalMesh::new(
            vec![Bone::new("SynthRoot", None, BoneTransform::IDENTITY)],
            vec![
                SkinVertex::new([-10.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([10.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([0.0, 0.0, 40.0], [0.5, 1.0], 2, vec![Influence::new(0, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["SynthBeast.Materials.Mati_SynthBoss".into()],
        );
        let px4 = vec![200u8, 200, 200, 255, 200, 200, 200, 255, 200, 200, 200, 255, 200, 200, 200, 255];
        let nrm4 = vec![128u8, 128, 255, 255, 128, 128, 255, 255, 128, 128, 255, 255, 128, 128, 255, 255];
        let msk4 = vec![0u8, 0, 0, 255, 0, 0, 0, 255, 255, 0, 0, 255, 0, 255, 0, 255];

        // Build synthetic StoryCreatureMaterialColors via the package decoder path so #[non_exhaustive] stays clean.
        let mut pb = PackageBuilder::new_empty();
        pb.names(["None"]);
        let mic_cls = pb.add_import("Engine", "Class", 0, "MaterialInstanceConstant");
        let lin = |r: f32, g: f32, b: f32| -> Vec<u8> {
            [r, g, b, 1.0f32].into_iter().flat_map(f32::to_le_bytes).collect()
        };
        let mut vecs = Vec::new();
        for (name, rgb) in [
            ("p_ColorD", [0.95, 0.88, 0.78]),
            ("p_AColorMidtone", [0.30, 0.35, 0.70]),
            ("p_BColorMidtone", [0.80, 0.58, 0.22]),
            ("p_CColorMidtone", [0.45, 0.30, 0.08]),
        ] {
            vecs.extend(pb.name_tag("ParameterName", name));
            vecs.extend(pb.struct_tag("ParameterValue", "LinearColor", &lin(rgb[0], rgb[1], rgb[2])));
            vecs.extend(pb.none());
        }
        let mut payload = vec![0u8; 4];
        payload.extend(pb.array_tag("VectorParameterValues", 4, &vecs));
        payload.extend(pb.none());
        pb.add_export(mic_cls, "Mati_SynthBoss", payload);
        let pkg = Package::from_decoded(Default::default(), "SynthBoss.upk".into(), pb.build()).unwrap();
        let colors = ow_assets::story_cast::resolve_creature_material_colors_from_material(
            &[&pkg],
            "Mati_SynthBoss",
        )
        .expect("resolved creature colors");

        let tmpl = StoryActorTemplate::from_full_parts(
            StoryActorArchetype::BossKnuckleDragger,
            mesh,
            Some((2, 2, px4.clone())),
            vec![Some((2, 2, px4))],
            vec![Some((2, 2, nrm4))],
            vec![Some((2, 2, msk4))],
            vec![Some(colors)],
            DetMap::new(),
            0.0,
        )
        .expect("template builds");

        let specs = tmpl.material_specs();
        assert_eq!(specs.len(), 1);
        let s = &specs[0];
        assert!(s.gpu_diffuse.is_some());
        assert!(s.gpu_normal.is_some());
        assert!(s.gpu_masks.is_some());
        assert!(
            s.masks_horizontal_split,
            "Master_Creature p_Masks must sample horizontally (u * 0.5 / u * 0.5 + 0.5)"
        );
        assert!(
            s.masks_srgb,
            "Master_Creature p_Masks must upload as sRGB (UE3 SRGB = true)"
        );
        assert_eq!(s.base.alpha_clip, None, "opaque creature body must not alpha-clip");
        assert!((s.ink_strength - 0.04).abs() < 1e-6);
        assert!((s.rim_strength - 0.40).abs() < 1e-6);
        assert!((s.metallic - 0.0).abs() < 1e-6);
        assert!((s.specular_power - 16.0).abs() < 1e-6);
        let mg = s.master_gun.expect("Master_Creature 3-zone palette wired");
        assert!(mg.enabled);
        assert_eq!(mg.detail_channel, 3);
        assert!((mg.diffuse_scale - 1.0).abs() < 1e-6);
        assert!((mg.spec_power - 16.0).abs() < 1e-6);
        assert!((mg.midtone_a[2] - 0.70).abs() < 1e-5);
        assert!((mg.midtone_b[0] - 0.80).abs() < 1e-5);
        assert!((mg.d_color[0] - 0.95).abs() < 1e-5);
    }

    #[test]
    fn camera_eye_from_vp_recovers_perspective_eye_and_rejects_orthographic() {
        let eye = [125.0f32, -340.0, 92.5];
        let rot = Rotator {
            pitch: -2048,
            yaw: 12288,
            roll: 512,
        };
        let view = view_matrix(eye, rot).expect("view");
        let finite_vp = perspective_reverse_z(70.0, 16.0 / 9.0, 5.0, 10000.0)
            .expect("finite proj")
            .mul(&view);
        let inf_vp = crate::frame::perspective_reverse_z_infinite(85.0, 1.5, 4.0)
            .expect("infinite proj")
            .mul(&view);
        for recovered in [
            camera_eye_from_vp(&finite_vp).expect("finite eye"),
            camera_eye_from_vp(&inf_vp).expect("infinite eye"),
        ] {
            for k in 0..3 {
                assert!(
                    (recovered[k] - eye[k]).abs() < 1e-2,
                    "axis {k} mismatch: got {} expected {}",
                    recovered[k],
                    eye[k]
                );
            }
        }
        // Identity / orthographic and non-finite matrices return None cleanly.
        assert!(camera_eye_from_vp(&Mat4::IDENTITY).is_none());
        let mut nan_vp = finite_vp;
        nan_vp.cols[0][0] = f32::NAN;
        assert!(camera_eye_from_vp(&nan_vp).is_none());
    }

    #[test]
    fn distance_prioritized_culling_prioritizes_named_npcs_and_target_dummy_before_ambient_citizens()
    {
        assert_eq!(MAX_STORY_ACTOR_INSTANCES, 64);
        assert_eq!(MAX_SLOTS_PER_ARCHETYPE, 36);

        let eye = [0.0f32, 0.0, 80.0];
        let mut instances = Vec::new();

        // 80 close ambient citizens & Resistance patrols (50..850 uu from camera) added FIRST.
        for i in 0..45 {
            instances.push(StoryActorDrawInstance::new(
                format!("cit_m_{i}"),
                StoryActorArchetype::CitizenMale,
                [50.0 + (i as f32) * 15.0, 0.0, 0.0],
                0.0,
            ));
        }
        for i in 0..25 {
            instances.push(StoryActorDrawInstance::new(
                format!("cit_f_{i}"),
                StoryActorArchetype::CitizenFemale,
                [60.0 + (i as f32) * 20.0, 10.0, 0.0],
                0.0,
            ));
        }
        for i in 0..10 {
            instances.push(StoryActorDrawInstance::new(
                format!("res_{i}"),
                StoryActorArchetype::ResistanceFighter,
                [70.0 + (i as f32) * 25.0, -10.0, 0.0],
                0.0,
            ));
        }

        // 10 named Sanctuary NPCs + Firing Range TargetDummy placed FAR away (2500..3600 uu)
        // and appended LAST in input order.
        let priority_cast = [
            StoryActorArchetype::Claptrap,
            StoryActorArchetype::SirHammerlock,
            StoryActorArchetype::Marcus,
            StoryActorArchetype::Scooter,
            StoryActorArchetype::Moxxi,
            StoryActorArchetype::Roland,
            StoryActorArchetype::Lilith,
            StoryActorArchetype::DrZed,
            StoryActorArchetype::Tannis,
            StoryActorArchetype::CrazyEarl,
            StoryActorArchetype::TargetDummy,
        ];
        for (k, &arch) in priority_cast.iter().enumerate() {
            assert_eq!(story_actor_cull_priority(arch), 0);
            instances.push(StoryActorDrawInstance::new(
                format!("named_{k}"),
                arch,
                [2500.0 + (k as f32) * 100.0, 0.0, 0.0],
                0.0,
            ));
        }

        let selected = select_prioritized_story_actor_indices(
            &instances,
            Some(eye),
            MAX_STORY_ACTOR_INSTANCES,
            MAX_SLOTS_PER_ARCHETYPE,
        );
        assert_eq!(selected.len(), MAX_STORY_ACTOR_INSTANCES);

        // First 11 selected slots MUST be all 10 named NPCs + TargetDummy (in nearest-first order).
        for (rank, &idx) in selected[..priority_cast.len()].iter().enumerate() {
            let inst = &instances[idx];
            assert_eq!(
                inst.archetype, priority_cast[rank],
                "priority rank {rank} must be {:?}, got {:?}",
                priority_cast[rank], inst.archetype
            );
        }

        // Verify per-archetype cap (<= 36) and distance ordering across remaining ambient slots.
        let mut counts: DetMap<StoryActorArchetype, usize> = DetMap::new();
        let mut prev_amb_dist = -1.0f64;
        for &idx in &selected[priority_cast.len()..] {
            let inst = &instances[idx];
            assert_eq!(story_actor_cull_priority(inst.archetype), 1);
            *counts.entry(inst.archetype).or_insert(0) += 1;
            let dx = f64::from(inst.feet_pos_uu[0]) - f64::from(eye[0]);
            let dy = f64::from(inst.feet_pos_uu[1]) - f64::from(eye[1]);
            let dz = f64::from(inst.feet_pos_uu[2]) - f64::from(eye[2]);
            let d2 = dx * dx + dy * dy + dz * dz;
            // Ambient citizens selected at the same priority must be non-decreasing in distance
            // (except when CitizenMale hits its 36-slot cap and a farther Female/Resistance fills).
            if inst.archetype == StoryActorArchetype::CitizenMale {
                assert!(d2 >= prev_amb_dist - 1e-6);
                prev_amb_dist = d2;
            }
        }
        for (&arch, &cnt) in &counts {
            assert!(
                cnt <= MAX_SLOTS_PER_ARCHETYPE,
                "{arch:?} exceeded per-archetype cap: {cnt}"
            );
        }

        // Single-archetype crowd (50 CitizenMale in reverse distance order) keeps only the 36 closest.
        let mut crowd = Vec::new();
        for i in (0..50).rev() {
            crowd.push(StoryActorDrawInstance::new(
                format!("m_{i}"),
                StoryActorArchetype::CitizenMale,
                [100.0 + (i as f32) * 10.0, 0.0, 0.0],
                0.0,
            ));
        }
        let kept = select_prioritized_story_actor_indices(
            &crowd,
            Some(eye),
            MAX_STORY_ACTOR_INSTANCES,
            MAX_SLOTS_PER_ARCHETYPE,
        );
        assert_eq!(kept.len(), MAX_SLOTS_PER_ARCHETYPE);
        assert_eq!(crowd[kept[0]].id, "m_0");
        assert_eq!(crowd[kept[35]].id, "m_35");
    }
}
